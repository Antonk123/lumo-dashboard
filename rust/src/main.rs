mod dashboard;

use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Query, Request, State},
    http::{HeaderMap, StatusCode, Uri, header::*},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use dashboard::Dashboard;
use include_dir::{Dir, include_dir};
use rand::{Rng, distributions::Alphanumeric};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;
use tower_http::compression::CompressionLayer;

static DIST: Dir = include_dir!("$LUMO_DIST");
const EMPTY: &str = r#"{"apps":[],"favorites":[],"widgets":["apps","favorites","system"],"theme":"dark","cards":[{"id":"apps","type":"apps","size":"medium"},{"id":"favorites","type":"favorites","size":"medium"},{"id":"system","type":"system","size":"medium"}],"groups":[]}"#;
const SESSION: &str = "lumo_lab";
const LIFETIME: u64 = 43200;

struct Lab {
    db: Connection,
    window: Instant,
    attempts: u8,
}
type Shared = Arc<Mutex<Lab>>;
type Reply = Result<Response, Failure>;
struct Failure(StatusCode, &'static str);
const INTERNAL: Failure = Failure(StatusCode::INTERNAL_SERVER_ERROR, "Internal error.");
const DENIED: Failure = Failure(StatusCode::FORBIDDEN, "Request forbidden.");
const INVALID: Failure = Failure(StatusCode::BAD_REQUEST, "Invalid request.");
impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}
impl From<rusqlite::Error> for Failure {
    fn from(_: rusqlite::Error) -> Self {
        INTERNAL
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn random() -> String {
    rand::thread_rng()
        .sample_iter(Alphanumeric)
        .take(43)
        .map(char::from)
        .collect()
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
}

fn token(headers: &HeaderMap) -> Vec<u8> {
    let value = header(headers, "cookie")
        .split(';')
        .filter_map(|s| s.trim().split_once('='))
        .find(|(k, _)| *k == SESSION)
        .map_or("", |(_, v)| v);
    Sha256::digest(value).to_vec()
}

// SQLite and scrypt are synchronous. Keep both off Tokio's I/O threads.
async fn work(state: Shared, f: impl FnOnce(&mut Lab) -> Reply + Send + 'static) -> Reply {
    tokio::task::spawn_blocking(move || {
        let mut lab = state.lock().map_err(|_| INTERNAL)?;
        f(&mut lab)
    })
    .await
    .map_err(|_| INTERNAL)?
}

fn current(db: &Connection, headers: &HeaderMap) -> Result<Option<String>, Failure> {
    Ok(db
        .query_row(
            "SELECT username FROM member JOIN sessions ON member.id=sessions.member
        WHERE digest=? AND expires>?",
            params![token(headers), now()],
            |r| r.get(0),
        )
        .optional()?)
}

fn signed_in(db: &Connection, headers: &HeaderMap) -> Result<(), Failure> {
    current(db, headers)?
        .map(|_| ())
        .ok_or(Failure(StatusCode::UNAUTHORIZED, "Sign in required."))
}

fn session(username: Option<String>, setup: bool) -> Response {
    Json(json!({"user": username.map(|name| json!({"username":name,"role":"user"})), "needsSetup":setup})).into_response()
}

async fn get_session(State(state): State<Shared>, headers: HeaderMap) -> Reply {
    work(state, move |lab| {
        let empty = !lab.db.prepare("SELECT 1 FROM member")?.exists([])?;
        Ok(session(current(&lab.db, &headers)?, empty))
    })
    .await
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
    code: Option<String>,
}

async fn authenticate(
    State(state): State<Shared>,
    uri: Uri,
    Json(input): Json<Credentials>,
) -> Reply {
    work(state, move |lab| {
        let setup = uri.path() == "/api/setup";
        if lab.window.elapsed() >= Duration::from_secs(60) {
            lab.window = Instant::now();
            lab.attempts = 0;
        }
        if lab.attempts >= 8 {
            return Err(Failure(StatusCode::TOO_MANY_REQUESTS, "Try again later."));
        }
        lab.attempts += 1;
        if !(3..=32).contains(&input.username.len())
            || !input
                .username
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            || !(12..=128).contains(&input.password.chars().count())
        {
            return Err(INVALID);
        }
        let db = &mut lab.db;
        let existing = db
            .query_row(
                "SELECT username,salt,hash FROM member WHERE username=?",
                [&input.username],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Vec<u8>>(1)?,
                        row.get::<_, Vec<u8>>(2)?,
                    ))
                },
            )
            .optional()?;
        if setup {
            if db.prepare("SELECT 1 FROM member")?.exists([])? {
                return Err(Failure(StatusCode::CONFLICT, "Setup already complete."));
            }
            let code = fs::read_to_string("setup-code").map_err(|_| INTERNAL)?;
            if !bool::from(
                code.trim()
                    .as_bytes()
                    .ct_eq(input.code.as_deref().unwrap_or("").as_bytes()),
            ) {
                return Err(DENIED);
            }
        }
        let salt = existing
            .as_ref()
            .map(|(_, salt, _)| salt.clone())
            .unwrap_or_else(|| rand::random::<[u8; 16]>().to_vec());
        let mut hash = [0u8; 64];
        let params = scrypt::Params::new(15, 8, 3, 64).map_err(|_| INTERNAL)?;
        scrypt::scrypt(input.password.as_bytes(), &salt, &params, &mut hash)
            .map_err(|_| INTERNAL)?;
        let tx = db.transaction()?;
        let name = if setup {
            tx.execute(
                "INSERT INTO member VALUES(1,?,?,?)",
                params![input.username, salt, hash.as_slice()],
            )?;
            tx.execute("INSERT INTO board VALUES(1,?)", [EMPTY])?;
            input.username
        } else {
            let Some((name, _, _)) = existing.filter(|(_, _, h)| bool::from(h.ct_eq(&hash))) else {
                return Err(Failure(
                    StatusCode::UNAUTHORIZED,
                    "Invalid username or password.",
                ));
            };
            name
        };
        let cookie = random();
        tx.execute("DELETE FROM sessions WHERE expires<=?", [now()])?;
        tx.execute(
            "INSERT INTO sessions VALUES(?,1,?)",
            params![Sha256::digest(&cookie).as_slice(), now() + LIFETIME],
        )?;
        tx.commit()?;
        if setup {
            fs::remove_file("setup-code").map_err(|_| INTERNAL)?;
        }
        let mut reply = session(Some(name), false);
        reply.headers_mut().insert(
            SET_COOKIE,
            format!("{SESSION}={cookie}; HttpOnly; SameSite=Strict; Path=/; Max-Age={LIFETIME}")
                .parse()
                .unwrap(),
        );
        Ok(reply)
    })
    .await
}

async fn logout(State(state): State<Shared>, headers: HeaderMap) -> Reply {
    work(state, move |lab| {
        lab.db
            .execute("DELETE FROM sessions WHERE digest=?", [token(&headers)])?;
        Ok((
            [(
                SET_COOKIE,
                "lumo_lab=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0",
            )],
            session(None, !lab.db.prepare("SELECT 1 FROM member")?.exists([])?),
        )
            .into_response())
    })
    .await
}

#[derive(Deserialize)]
struct Layout {
    layout: u8,
}

fn board(db: &Connection) -> Result<String, Failure> {
    Ok(db.query_row("SELECT data FROM board WHERE id=1", [], |row| row.get(0))?)
}

fn tag(data: &str) -> String {
    format!("\"{:x}\"", Sha256::digest(data))
}

fn dashboard_response(data: String) -> Reply {
    let etag = tag(&data);
    Ok((
        [(CONTENT_TYPE, "application/json"), (ETAG, etag.as_str())],
        data,
    )
        .into_response())
}

async fn read_dashboard(
    State(state): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<Layout>,
) -> Reply {
    work(state, move |lab| {
        signed_in(&lab.db, &headers)?;
        if q.layout != 3 {
            return Err(INVALID);
        }
        dashboard_response(board(&lab.db)?)
    })
    .await
}

async fn save_dashboard(
    State(state): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<Layout>,
    Json(mut doc): Json<Dashboard>,
) -> Reply {
    work(state, move |lab| {
        signed_in(&lab.db, &headers)?;
        if q.layout != 3 || !doc.normalize() {
            return Err(INVALID);
        }
        let tx = lab
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if header(&headers, "if-match") != tag(&board(&tx)?) {
            return Err(Failure(
                StatusCode::PRECONDITION_FAILED,
                "Your dashboard changed. Reload before saving.",
            ));
        }
        let data = serde_json::to_string(&doc).map_err(|_| INTERNAL)?;
        tx.execute("UPDATE board SET data=? WHERE id=1", [&data])?;
        tx.commit()?;
        dashboard_response(data)
    })
    .await
}

async fn metrics(State(state): State<Shared>, headers: HeaderMap) -> Reply {
    work(state,move |lab| {
        signed_in(&lab.db,&headers)?;
        let disk = fs2::statvfs(".").ok();
        Ok(Json(json!({"version":env!("CARGO_PKG_VERSION"),"revision":"rust-lab",
            "free":disk.as_ref().map(|s| s.available_space()),"total":disk.map(|s| s.total_space())})).into_response())
    }).await
}

async fn asset(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let Some(file) = DIST.get_file(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css",
        "js" => "text/javascript",
        "webmanifest" => "application/manifest+json",
        "txt" => "text/plain",
        "woff2" => "font/woff2",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    (
        [(CONTENT_TYPE, mime), (CACHE_CONTROL, cache)],
        Body::from(file.contents()),
    )
        .into_response()
}

async fn local(req: Request, next: Next) -> Reply {
    let headers = req.headers();
    let host = header(headers, "host");
    if !host
        .parse::<axum::http::uri::Authority>()
        .is_ok_and(|a| matches!(a.host(), "127.0.0.1" | "localhost" | "[::1]"))
    {
        return Err(DENIED);
    }
    if matches!(req.method().as_str(), "PUT" | "POST")
        && (header(headers, "x-lumo") != "1"
            || (headers.contains_key(ORIGIN)
                && header(headers, "origin") != format!("http://{host}")))
    {
        return Err(DENIED);
    }
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.entry(CACHE_CONTROL)
        .or_insert("no-store".parse().unwrap());
    h.insert(CONTENT_SECURITY_POLICY,"default-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; object-src 'none'; form-action 'self'".parse().unwrap());
    h.insert(X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    h.insert(REFERRER_POLICY, "no-referrer".parse().unwrap());
    Ok(res)
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Never open the production database, even if launched in the wrong directory.
    if fs::exists("lumo.sqlite")? {
        return Err("Use a separate lab directory".into());
    }
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open("prototype.sqlite")?;
    let db = Connection::open("prototype.sqlite")?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS member(id INTEGER PRIMARY KEY CHECK(id=1),username TEXT COLLATE NOCASE,salt BLOB,hash BLOB);
        CREATE TABLE IF NOT EXISTS sessions(digest BLOB PRIMARY KEY, member INTEGER,expires INTEGER);
        CREATE TABLE IF NOT EXISTS board(id INTEGER PRIMARY KEY CHECK(id=1),data TEXT);")?;
    if !db.prepare("SELECT 1 FROM member")?.exists([])? && !fs::exists("setup-code")? {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open("setup-code")?;
        writeln!(file, "{}", random())?;
    }
    let state = Arc::new(Mutex::new(Lab {
        db,
        window: Instant::now(),
        attempts: 0,
    }));
    let app = Router::new()
        .route("/healthz",get(async || Json(json!({"status":"ok","version":env!("CARGO_PKG_VERSION"),"revision":"rust-lab"}))))
        .route("/api/session",get(get_session))
        .route("/api/login",post(authenticate))
        .route("/api/setup",post(authenticate))
        .route("/api/logout",post(logout))
        .route("/api/metrics",get(metrics))
        .route("/api/dashboard",get(read_dashboard).put(save_dashboard).layer(DefaultBodyLimit::max(1024*1024)))
        .fallback_service(get(asset).layer(CompressionLayer::new()))
        .layer(DefaultBodyLimit::max(256*1024))
        .layer(middleware::from_fn(local))
        .with_state(state);
    let address = if std::env::var("LUMO_LAB_CONTAINER").as_deref() == Ok("1") {
        "0.0.0.0:8080"
    } else {
        "127.0.0.1:8080"
    };
    let listener = tokio::net::TcpListener::bind(address).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
