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

include!("http.rs");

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
