use crate::{VERSION, attention, auth, auth::Auth, backup, dashboard, discovery};
use axum::{
    Json, Router,
    body::{Body, Bytes, HttpBody, to_bytes},
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header::*},
    response::{IntoResponse, Response},
};
use flate2::{Compression, write::GzEncoder};
use include_dir::{Dir, include_dir};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::HashMap,
    fs,
    io::{self, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{OnceCell, Semaphore};

static DIST: Dir = include_dir!("$LUMO_DIST");
const JSON: &str = "application/json; charset=utf-8";
const BODY_LIMIT: usize = 256 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const RATE_WINDOW: Duration = Duration::from_secs(60);
const RATE_CACHE: usize = 5_000;
const RATE_LIMITED: Failure = Failure(
    StatusCode::TOO_MANY_REQUESTS,
    "Too many attempts. Try again later.",
);
pub const INTERNAL: Failure = Failure(StatusCode::INTERNAL_SERVER_ERROR, "Internal error.");
const INVALID: Failure = Failure(StatusCode::BAD_REQUEST, "Invalid request.");

#[derive(Clone, Copy)]
pub struct Failure(pub StatusCode, pub &'static str);

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        json_reply(self.0, json!({ "error": self.1 }))
    }
}

impl From<rusqlite::Error> for Failure {
    fn from(_: rusqlite::Error) -> Self {
        INTERNAL
    }
}

fn from_module((status, message): (u16, &'static str)) -> Failure {
    Failure(
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        message,
    )
}

struct App {
    auth: Auth,
    dir: PathBuf,
    revision: String,
    html: Bytes,
    assets: HashMap<String, Asset>,
    setup_limit: Mutex<RateLimit>,
    login_limit: Mutex<RateLimit>,
    password_slots: Arc<Semaphore>,
    attention_secret: [u8; 32],
}

#[derive(Default)]
struct RateLimit(HashMap<IpAddr, RateEntry>);

struct RateEntry {
    expires: Instant,
    last_used: Instant,
    count: u32,
}

struct Rate {
    max: u32,
    remaining: u32,
    reset: u64,
    exceeded: bool,
}

impl RateLimit {
    fn check(&mut self, peer: IpAddr, max: u32) -> Rate {
        let now = Instant::now();
        // Fastify uses a separate 5,000-entry LRU per route and groups IPv6 by /64.
        let key = match peer {
            IpAddr::V6(peer) => peer
                .to_ipv4_mapped()
                .map(IpAddr::V4)
                .unwrap_or_else(|| IpAddr::V6(Ipv6Addr::from(peer.to_bits() & (u128::MAX << 64)))),
            peer => peer,
        };
        if self.0.len() == RATE_CACHE
            && !self.0.contains_key(&key)
            && let Some(oldest) = self
                .0
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| *key)
        {
            self.0.remove(&oldest);
        }
        let fresh = || RateEntry {
            expires: now + RATE_WINDOW,
            last_used: now,
            count: 0,
        };
        let entry = self.0.entry(key).or_insert_with(fresh);
        if entry.expires <= now {
            *entry = fresh();
        }
        entry.last_used = now;
        entry.count = entry.count.saturating_add(1);
        let reset = entry
            .expires
            .duration_since(now)
            .as_nanos()
            .div_ceil(1_000_000_000) as u64;
        Rate {
            max,
            remaining: max.saturating_sub(entry.count),
            reset,
            exceeded: entry.count > max,
        }
    }
}

impl Rate {
    fn add_headers(&self, headers: &mut HeaderMap) {
        headers.insert("x-ratelimit-limit", self.max.into());
        headers.insert("x-ratelimit-remaining", self.remaining.into());
        headers.insert("x-ratelimit-reset", self.reset.into());
        if self.exceeded {
            headers.insert(RETRY_AFTER, self.reset.into());
        }
    }
}

pub fn build(
    dir: PathBuf,
    revision: String,
    initial_label: String,
) -> Result<Router, Box<dyn std::error::Error>> {
    backup::apply_restore(&dir)?;
    fs::create_dir_all(&dir)?;
    let label = load_label(&dir, initial_label)?;
    let index = DIST
        .get_file("index.html")
        .and_then(|file| file.contents_utf8())
        .ok_or("Missing embedded index.html")?;
    let html = index.replacen(
        "</head>",
        &format!(
            "<meta name=\"application-name\" content=\"{}\"><meta name=\"version\" content=\"{}\"></head>",
            html_escape(&label),
            html_escape(VERSION)
        ),
        1,
    );
    let auth = Auth::open(&dir)?;
    let app = App {
        auth,
        dir,
        revision,
        html: Bytes::from(html),
        assets: assets(),
        setup_limit: Mutex::default(),
        login_limit: Mutex::default(),
        password_slots: Arc::new(Semaphore::new(2)),
        attention_secret: auth::random(),
    };
    Ok(Router::new().fallback(serve).with_state(Arc::new(app)))
}

fn load_label(dir: &Path, label: String) -> Result<String, Box<dyn std::error::Error>> {
    let path = dir.join("settings.json");
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
    {
        Ok(mut file) => writeln!(file, "{}", json!({ "label": label }))?,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }

    let bytes = fs::read(path)?;
    let invalid = "Invalid display label; existing data left untouched";
    let data: Value = serde_json::from_slice(&bytes).map_err(|_| invalid)?;
    if !backup::valid_settings(&data) {
        return Err(invalid.into());
    }
    data["label"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| invalid.into())
}

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn json_reply(status: StatusCode, value: Value) -> Response {
    (status, [(CONTENT_TYPE, JSON)], Json(value)).into_response()
}

fn json_ok(value: Value) -> Response {
    json_reply(StatusCode::OK, value)
}

fn tagged(status: StatusCode, value: Value, etag: Option<String>) -> Result<Response, Failure> {
    let mut reply = json_reply(status, value);
    if let Some(tag) = etag {
        reply
            .headers_mut()
            .insert(ETAG, HeaderValue::from_str(&tag).map_err(|_| INTERNAL)?);
    }
    Ok(reply)
}

fn cookie_reply(value: Value, token: Option<&str>, local_http: bool) -> Result<Response, Failure> {
    let mut reply = json_ok(value);
    let cookie = auth::cookie_value(token, local_http);
    reply.headers_mut().insert(
        SET_COOKIE,
        HeaderValue::from_str(&cookie).map_err(|_| INTERNAL)?,
    );
    Ok(reply)
}

pub(crate) fn decode_percent<'a>(value: &'a str, reserved: &[u8]) -> Option<Cow<'a, str>> {
    if !value.contains('%') {
        return Some(Cow::Borrowed(value));
    }
    let bytes = value.as_bytes();
    let mut iter = bytes.iter().copied();
    let mut decoded = Vec::with_capacity(bytes.len());
    while let Some(byte) = iter.next() {
        if byte == b'%' {
            let high = iter.next()?;
            let low = iter.next()?;
            let byte = ((high as char).to_digit(16)? * 16 + (low as char).to_digit(16)?) as u8;
            if reserved.contains(&byte) {
                decoded.extend_from_slice(&[b'%', high, low]);
            } else {
                decoded.push(byte);
            }
        } else {
            decoded.push(byte);
        }
    }
    String::from_utf8(decoded).ok().map(Cow::Owned)
}

fn header<'a>(headers: &'a HeaderMap, name: &axum::http::HeaderName) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

fn single_header(headers: &HeaderMap, name: impl AsHeaderName) -> Option<&str> {
    let mut values = headers.get_all(name).iter();
    let first = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(first)
}

fn local_http(headers: &HeaderMap, peer: IpAddr) -> bool {
    let Some(host) = header(headers, &HOST) else {
        return false;
    };
    let local_host = ["localhost", "127.0.0.1", "[::1]"].iter().any(|name| {
        host.get(..name.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(name))
            && (host.len() == name.len()
                || host[name.len()..].strip_prefix(':').is_some_and(|port| {
                    !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit())
                }))
    });
    let local_peer = match peer {
        IpAddr::V4(peer) => peer == Ipv4Addr::LOCALHOST,
        IpAddr::V6(peer) => {
            peer == Ipv6Addr::LOCALHOST || peer.to_ipv4_mapped() == Some(Ipv4Addr::LOCALHOST)
        }
    };
    local_host
        && (single_header(headers, ORIGIN).is_some_and(|origin| origin == format!("http://{host}"))
            || (local_peer && !headers.contains_key(ORIGIN)))
}

fn media_type(headers: &HeaderMap) -> &str {
    header(headers, &CONTENT_TYPE)
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
}

fn has_json(headers: &HeaderMap) -> bool {
    media_type(headers).eq_ignore_ascii_case("application/json")
}

fn api_guard(headers: &HeaderMap, is_local: bool) -> Result<(), Failure> {
    let host = header(headers, &HOST);
    let same_origin = !headers.contains_key(ORIGIN)
        || is_local
        || host
            .zip(single_header(headers, ORIGIN))
            .is_some_and(|(host, origin)| origin == format!("https://{host}"));
    if !same_origin || single_header(headers, "x-lumo") != Some("1") {
        return Err(Failure(StatusCode::FORBIDDEN, "Request forbidden."));
    }
    if !has_json(headers) {
        return Err(Failure(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Expected application/json.",
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Route {
    Session,
    Setup,
    Login,
    Logout,
    Users,
    Metrics,
    Discovery,
    Dashboard,
    SaveDashboard,
    Attention,
    SaveAttention,
    Hermes,
    Missing,
}

impl Route {
    fn find(method: &Method, path: &str) -> Self {
        match (method, path) {
            (&Method::GET, "/api/session") => Self::Session,
            (&Method::POST, "/api/setup") => Self::Setup,
            (&Method::POST, "/api/login") => Self::Login,
            (&Method::POST, "/api/logout") => Self::Logout,
            (&Method::POST, "/api/users") => Self::Users,
            (&Method::GET, "/api/metrics") => Self::Metrics,
            (&Method::GET, "/api/discovery") => Self::Discovery,
            (&Method::GET, "/api/dashboard") => Self::Dashboard,
            (&Method::PUT, "/api/dashboard") => Self::SaveDashboard,
            (&Method::GET, "/api/attention") => Self::Attention,
            (&Method::PUT, "/api/attention") => Self::SaveAttention,
            (&Method::POST, "/api/attention/hermes") => Self::Hermes,
            _ => Self::Missing,
        }
    }

    fn body_limit(self) -> usize {
        match self {
            Self::SaveDashboard => 1024 * 1024,
            Self::SaveAttention => 3072,
            Self::Hermes => 4096,
            _ => BODY_LIMIT,
        }
    }
}

fn layout(uri: &Uri) -> &'static str {
    let query = uri.query().unwrap_or_default();
    let mut values = url::form_urlencoded::parse(query.as_bytes())
        .filter_map(|(key, value)| (key == "layout").then_some(value));
    match (values.next().as_deref(), values.next()) {
        (Some("2"), None) => "2",
        (Some("3"), None) => "3",
        _ => "1",
    }
}

fn accepts_body(method: &Method) -> bool {
    matches!(
        *method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE | Method::OPTIONS
    ) || method.as_str() == "QUERY"
}

#[derive(Clone, Copy)]
struct PayloadError(StatusCode, &'static str, &'static str);

impl PayloadError {
    fn public_reply(self) -> Response {
        json_reply(
            self.0,
            json!({
                "statusCode": self.0.as_u16(),
                "code": self.1,
                "error": self.0.canonical_reason(),
                "message": self.2,
            }),
        )
    }
}

const INVALID_JSON: PayloadError = PayloadError(
    StatusCode::BAD_REQUEST,
    "FST_ERR_CTP_INVALID_JSON_BODY",
    "Body is not valid JSON but content-type is set to 'application/json'",
);

fn valid_json_keys(value: &Value) -> bool {
    // Match Fastify's default secure JSON parser for incoming objects.
    match value {
        Value::Array(values) => values.iter().all(valid_json_keys),
        Value::Object(object) => {
            !object.contains_key("__proto__")
                && !object
                    .get("constructor")
                    .and_then(Value::as_object)
                    .is_some_and(|constructor| constructor.contains_key("prototype"))
                && object.values().all(valid_json_keys)
        }
        _ => true,
    }
}

async fn payload(
    method: &Method,
    headers: &HeaderMap,
    body: Body,
    limit: usize,
) -> Result<Value, PayloadError> {
    if !accepts_body(method) {
        return Ok(Value::Null);
    }

    let content_type = media_type(headers);
    let is_json = has_json(headers);
    if !headers.contains_key(CONTENT_TYPE) && body.size_hint().exact() == Some(0) {
        return Ok(Value::Null);
    }
    if !(is_json || content_type.eq_ignore_ascii_case("text/plain")) {
        return Err(PayloadError(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "FST_ERR_CTP_INVALID_MEDIA_TYPE",
            "Unsupported Media Type",
        ));
    }
    let too_large = PayloadError(
        StatusCode::PAYLOAD_TOO_LARGE,
        "FST_ERR_CTP_BODY_TOO_LARGE",
        "Request body is too large",
    );
    if body.size_hint().lower() > limit as u64 {
        return Err(too_large);
    }
    let bytes = tokio::time::timeout(REQUEST_TIMEOUT, to_bytes(body, limit))
        .await
        .map_err(|_| {
            PayloadError(
                StatusCode::REQUEST_TIMEOUT,
                "FST_ERR_REQUEST_TIMEOUT",
                "Request Timeout",
            )
        })?
        .map_err(|error| {
            use std::error::Error;
            if error
                .source()
                .is_some_and(|source| source.is::<http_body_util::LengthLimitError>())
            {
                too_large
            } else {
                PayloadError(
                    StatusCode::BAD_REQUEST,
                    "FST_ERR_CTP_INVALID_CONTENT_LENGTH",
                    "Request body size did not match Content-Length",
                )
            }
        })?;
    if !is_json {
        return Ok(Value::Null);
    }
    if bytes.is_empty() {
        return Err(PayloadError(
            StatusCode::BAD_REQUEST,
            "FST_ERR_CTP_EMPTY_JSON_BODY",
            "Body cannot be empty when content-type is set to 'application/json'",
        ));
    }
    let text = String::from_utf8_lossy(&bytes);
    let body = serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text))
        .map_err(|_| INVALID_JSON)?;
    if !valid_json_keys(&body) {
        return Err(INVALID_JSON);
    }
    Ok(body)
}

async fn serve(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let (meta, body) = req.into_parts();
    let head = meta.method == Method::HEAD;
    let method = if head { &Method::GET } else { &meta.method };
    let mut reply = match decode_percent(meta.uri.path(), b"#$%&+,/:;=?@") {
        Some(path) if path == "/api" || path.starts_with("/api/") => {
            api_reply(app, method, &path, &meta.uri, meta.headers, body, peer.ip()).await
        }
        Some(path) => public_reply(&app, method, &path, &meta.uri, &meta.headers, body).await,
        None => INVALID.into_response(),
    };

    if head {
        let size = reply.body().size_hint().exact();
        if let Some(size) = size {
            reply
                .headers_mut()
                .entry(CONTENT_LENGTH)
                .or_insert_with(|| size.into());
        }
        *reply.body_mut() = Body::empty();
    }
    let headers = reply.headers_mut();
    headers
        .entry(CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static(
        "default-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; object-src 'none'; form-action 'self'",
    ));
    reply
}

async fn api_reply(
    app: Arc<App>,
    method: &Method,
    path: &str,
    uri: &Uri,
    headers: HeaderMap,
    body: Body,
    peer: IpAddr,
) -> Response {
    let local = local_http(&headers, peer);
    if method != Method::GET
        && let Err(failure) = api_guard(&headers, local)
    {
        return failure.into_response();
    }
    let route = Route::find(method, path);
    let rate = match route {
        Route::Setup => app
            .setup_limit
            .lock()
            .ok()
            .map(|mut limiter| limiter.check(peer, 16)),
        Route::Login => app
            .login_limit
            .lock()
            .ok()
            .map(|mut limiter| limiter.check(peer, 8)),
        _ => None,
    };
    let mut reply = if rate.as_ref().is_some_and(|rate| rate.exceeded) {
        RATE_LIMITED.into_response()
    } else {
        match payload(method, &headers, body, route.body_limit()).await {
            Err(error) => Failure(error.0, INVALID.1).into_response(),
            Ok(_) if route == Route::Missing => {
                Failure(StatusCode::NOT_FOUND, "Not found.").into_response()
            }
            Ok(body) => {
                let tag = headers.contains_key(IF_MATCH).then(|| {
                    single_header(&headers, IF_MATCH)
                        .unwrap_or_default()
                        .to_owned()
                });
                execute(
                    app,
                    route,
                    body,
                    auth::cookie_token(&headers),
                    tag,
                    layout(uri),
                    local,
                )
                .await
                .unwrap_or_else(IntoResponse::into_response)
            }
        }
    };
    if let Some(rate) = rate {
        rate.add_headers(reply.headers_mut());
    }
    reply
}

async fn execute(
    app: Arc<App>,
    route: Route,
    body: Value,
    token: Option<String>,
    tag: Option<String>,
    layout: &'static str,
    local: bool,
) -> Result<Response, Failure> {
    let permit = if matches!(route, Route::Setup | Route::Login | Route::Users) {
        Some(
            app.password_slots
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| INTERNAL)?,
        )
    } else {
        None
    };
    tokio::task::spawn_blocking(move || {
        // Keep the slot until the blocking work ends, even if the request was cancelled.
        let _permit = permit;
        let token = token.as_deref();
        match route {
            Route::Session => Ok(json_ok(app.auth.read_session(token)?)),
            Route::Setup | Route::Login => {
                let (user, token) = if route == Route::Setup {
                    app.auth.setup(&app.dir, &body)?
                } else {
                    app.auth.login(&body)?
                };
                cookie_reply(auth::session(Some(&user), false), Some(&token), local)
            }
            Route::Logout => cookie_reply(app.auth.logout(token)?, None, local),
            Route::Users => {
                let user = app.auth.create_member(token, &body)?;
                Ok(json_reply(StatusCode::CREATED, json!({ "user": user })))
            }
            Route::Metrics => {
                Auth::require_user(&*app.auth.db()?, token)?;
                let disk = disk_space(&app.dir);
                Ok(json_ok(json!({
                    "version": VERSION,
                    "revision": app.revision,
                    "free": disk.map(|(free, _)| free),
                    "total": disk.map(|(_, total)| total),
                })))
            }
            Route::Discovery => {
                Auth::require_user(&*app.auth.db()?, token)?.require_admin()?;
                Ok(json_ok(discovery::read(&app.dir).feed))
            }
            Route::Dashboard | Route::SaveDashboard => {
                let mut db = app.auth.db()?;
                let user = Auth::require_user(&db, token)?;
                let (document, tag) = if route == Route::Dashboard {
                    dashboard::read(&db, user.id, user.admin(), layout)
                } else {
                    dashboard::save(&mut db, user.id, user.admin(), layout, body, tag.as_deref())
                }
                .map_err(from_module)?;
                tagged(StatusCode::OK, document, Some(tag))
            }
            Route::Attention | Route::SaveAttention | Route::Hermes => {
                let db = app.auth.db()?;
                let user = Auth::require_user(&db, token)?;
                user.require_admin()?;
                let (document, _) =
                    dashboard::read(&db, user.id, true, "3").map_err(from_module)?;
                let action = match route {
                    Route::Attention => "get",
                    Route::SaveAttention => "put",
                    _ => "hermes",
                };
                let (status, output, tag) = attention::handle(
                    &app.dir,
                    action,
                    &body,
                    tag.as_deref(),
                    &document["cards"],
                    &app.attention_secret,
                )
                .map_err(from_module)?;
                tagged(
                    StatusCode::from_u16(status).map_err(|_| INTERNAL)?,
                    output,
                    tag,
                )
            }
            Route::Missing => Err(Failure(StatusCode::NOT_FOUND, "Not found.")),
        }
    })
    .await
    .map_err(|_| INTERNAL)?
}

fn disk_space(dir: &Path) -> Option<(u64, u64)> {
    let stats = fs2::statvfs(dir).ok()?;
    Some((stats.available_space(), stats.total_space()))
}

struct Encodings {
    brotli: OnceCell<Bytes>,
    gzip: OnceCell<Bytes>,
}

struct Asset {
    bytes: &'static [u8],
    mime: &'static str,
    cache: &'static str,
    compressed: Option<Encodings>,
}

fn assets() -> HashMap<String, Asset> {
    let files = DIST
        .files()
        .chain(DIST.get_dir("assets").into_iter().flat_map(Dir::files));
    files
        .filter_map(|file| {
            let path = file.path().to_str()?;
            if path == "index.html" {
                return None;
            }
            let (mime, text) = match file.path().extension()?.to_str()? {
                "png" => ("image/png", false),
                "webp" => ("image/webp", false),
                "woff2" => ("font/woff2", false),
                "svg" => ("image/svg+xml", true),
                "css" => ("text/css", true),
                "webmanifest" => ("application/manifest+json", true),
                "js" => ("text/javascript", true),
                "txt" => ("text/plain", true),
                "html" => ("text/html", true),
                _ => return None,
            };
            let bytes = file.contents();
            let cache = if path.starts_with("assets/") {
                "public, max-age=31536000, immutable"
            } else {
                "no-cache"
            };
            let compressed = (text && bytes.len() > 1024).then(|| Encodings {
                brotli: OnceCell::new(),
                gzip: OnceCell::new(),
            });
            Some((
                format!("/{path}"),
                Asset {
                    bytes,
                    mime,
                    cache,
                    compressed,
                },
            ))
        })
        .collect()
}

async fn compress(bytes: &'static [u8], encoding: &'static str) -> Result<Bytes, Failure> {
    tokio::task::spawn_blocking(move || {
        let packed = if encoding == "br" {
            let mut writer = brotli::CompressorWriter::new(Vec::new(), 4096, 9, 22);
            writer.write_all(bytes).map_err(|_| INTERNAL)?;
            writer.into_inner()
        } else {
            let mut writer = GzEncoder::new(Vec::new(), Compression::best());
            writer.write_all(bytes).map_err(|_| INTERNAL)?;
            writer.finish().map_err(|_| INTERNAL)?
        };
        Ok(Bytes::from(packed))
    })
    .await
    .map_err(|_| INTERNAL)?
}

impl Asset {
    async fn respond(&self, headers: &HeaderMap) -> Result<Response, Failure> {
        let mut bytes = Bytes::from_static(self.bytes);
        let mut coding = None;
        if let Some(compressed) = &self.compressed {
            let accepted = headers
                .get_all(ACCEPT_ENCODING)
                .iter()
                .filter_map(|value| value.to_str().ok());
            let mut br = false;
            let mut gzip = false;
            for token in accepted
                .flat_map(|value| value.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_'))
            {
                br |= token == "br";
                gzip |= token == "gzip";
            }
            if br {
                coding = Some(("br", &compressed.brotli));
            } else if gzip {
                coding = Some(("gzip", &compressed.gzip));
            }
        }
        if let Some((encoding, cache)) = coding {
            bytes = cache
                .get_or_try_init(|| compress(self.bytes, encoding))
                .await?
                .clone();
        }

        let mut response = (
            [(CONTENT_TYPE, self.mime), (CACHE_CONTROL, self.cache)],
            Body::from(bytes),
        )
            .into_response();
        if self.compressed.is_some() {
            response
                .headers_mut()
                .insert(VARY, HeaderValue::from_static("Accept-Encoding"));
        }
        if let Some((encoding, _)) = coding {
            response
                .headers_mut()
                .insert(CONTENT_ENCODING, HeaderValue::from_static(encoding));
        }
        Ok(response)
    }
}

async fn public_reply(
    app: &App,
    method: &Method,
    path: &str,
    uri: &Uri,
    headers: &HeaderMap,
    body: Body,
) -> Response {
    if method == Method::GET {
        if path == "/" {
            return (
                [(CONTENT_TYPE, "text/html; charset=utf-8")],
                Body::from(app.html.clone()),
            )
                .into_response();
        }
        if path == "/healthz" {
            return json_ok(
                json!({ "status": "ok", "version": VERSION, "revision": app.revision }),
            );
        }
        if let Some(asset) = app.assets.get(path) {
            return asset
                .respond(headers)
                .await
                .unwrap_or_else(IntoResponse::into_response);
        }
    }
    if let Err(error) = payload(method, headers, body, BODY_LIMIT).await {
        return error.public_reply();
    }
    if method == Method::POST && path == "/" {
        return (StatusCode::METHOD_NOT_ALLOWED, [(ALLOW, "GET, HEAD")]).into_response();
    }
    json_reply(
        StatusCode::NOT_FOUND,
        json!({
            "message": format!("Route {method}:{uri} not found"),
            "error": "Not Found",
            "statusCode": 404,
        }),
    )
}
