use crate::{VERSION, attention, auth, auth::Auth, backup, dashboard, schema};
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
impl From<sqlx::Error> for Failure {
    fn from(_: sqlx::Error) -> Self {
        INTERNAL
    }
}
struct App {
    shutdown: tokio::sync::watch::Receiver<bool>,
    auth: Auth,
    boards: dashboard::Dashboards,
    updates: Arc<crate::updates::Updates>,
    attention_lock: Arc<tokio::sync::Mutex<()>>,
    dir: PathBuf,
    revision: String,
    html: Bytes,
    assets: HashMap<String, Asset>,
    setup_limit: Mutex<RateLimit>,
    login_limit: Mutex<RateLimit>,
    password_limit: Mutex<RateLimit>,
    password_slots: Arc<Semaphore>,
    attention_secret: [u8; 32],
}

pub async fn build(
    shutdown: tokio::sync::watch::Receiver<bool>,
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
    let auth = Auth::open(&dir).await?;
    let boards = dashboard::Dashboards::new(auth.pool.clone()).await?;
    let updates = crate::updates::Updates::start(dir.clone());
    let assets = assets();
    #[cfg(precompressed)]
    for module in assets
        .values()
        .filter(|asset| asset.mime == "application/wasm")
    {
        if let Some(encodings) = &module.compressed {
            let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/module.br"));
            encodings
                .brotli
                .set(Bytes::from_static(bytes))
                .expect("new asset cache");
        }
    }
    let app = App {
        shutdown,
        auth,
        boards,
        updates,
        attention_lock: Arc::default(),
        dir,
        revision,
        html: Bytes::from(html),
        assets,
        setup_limit: Mutex::default(),
        login_limit: Mutex::default(),
        password_limit: Mutex::default(),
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
        Some(path) if path == "/api/events" && method == Method::GET => events(app, &meta.headers)
            .await
            .unwrap_or_else(IntoResponse::into_response),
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
        "default-src 'self'; img-src 'self' data:; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; object-src 'none'; form-action 'self'",
    ));
    reply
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
            return index(app, headers)
                .await
                .unwrap_or_else(IntoResponse::into_response);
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
async fn execute(
    app: Arc<App>,
    route: Route,
    body: Value,
    token: Option<String>,
    tag: Option<String>,
    layout: &'static str,
    local: bool,
) -> Result<Response, Failure> {
    let permit = if matches!(
        route,
        Route::Setup | Route::Login | Route::Users | Route::ResetPassword | Route::ChangePassword
    ) {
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
    let token = token.as_deref();
    match route {
        Route::Session => {
            let session = app.auth.read_session(token).await?;
            if !session["user"].is_null() {
                // Best effort: a busy database must not fail the read.
                let _ = app.auth.renew(token).await;
            }
            return Ok(json_ok(session));
        }
        Route::Login | Route::Setup => {
            let (user, token) = if route == Route::Setup {
                app.auth.setup(&app.dir, &body).await?
            } else {
                app.auth.login(&body).await?
            };
            return cookie_reply(auth::session(Some(&user), false), Some(&token), local);
        }
        Route::Logout => return cookie_reply(app.auth.logout(token).await?, None, local),
        Route::Account => return Ok(json_ok(app.auth.account(token).await?)),
        Route::RevokeSessions => return Ok(json_ok(app.auth.revoke_others(token).await?)),
        Route::ChangePassword => {
            let (account, token) = app.auth.change_password(token, &body).await?;
            return cookie_reply(account, Some(&token), local);
        }
        Route::ResetPassword => return Ok(json_ok(app.auth.reset_member(token, &body).await?)),
        Route::DeleteUser => return Ok(json_ok(app.auth.delete_member(token, &body).await?)),
        Route::Users => {
            let user = app.auth.create_member(token, &body).await?;
            return Ok(json_reply(StatusCode::CREATED, json!({"user":user})));
        }
        _ => {}
    }
    drop(permit);
    let user = app.auth.require_user(token).await?;
    match route {
        Route::Metrics => Ok(json_ok(metrics(&app))),
        Route::Dashboard | Route::SaveDashboard => {
            let (bytes, etag) = if route == Route::Dashboard {
                let result = app.boards.read(user.id, user.admin(), layout).await;
                app.auth.recheck(token, &user).await?;
                result
            } else {
                app.boards.save(token, layout, body, tag.as_deref()).await
            }
            .map_err(from_module)?;
            Ok(([(CONTENT_TYPE, JSON), (ETAG, &etag)], bytes).into_response())
        }
        Route::Discovery => {
            user.require_admin()?;
            let feed = app.updates.feed().await;
            app.auth.recheck(token, &user).await?;
            Ok(json_ok(feed))
        }
        Route::Attention | Route::SaveAttention | Route::Hermes => {
            user.require_admin()?;
            let action = match route {
                Route::Attention => "get",
                Route::SaveAttention => "put",
                _ => "hermes",
            };
            let token = token.map(str::to_owned);
            tokio::spawn(async move {
                let _guard = app.attention_lock.clone().lock_owned().await;
                // Revocation and the spool/Watchlist operation have a single order.
                // Keep both locks in the worker until the file operation finishes,
                // even if the HTTP request is cancelled.
                let mut tx = app.auth.pool.begin_with("BEGIN IMMEDIATE").await?;
                let user = Auth::require_current(&mut tx, token.as_deref()).await?;
                user.require_admin()?;
                let (bytes, _) = app
                    .boards
                    .read(user.id, true, "3")
                    .await
                    .map_err(from_module)?;
                let reply = tokio::task::spawn_blocking(move || {
                    let doc: Value = serde_json::from_slice(&bytes).map_err(|_| INTERNAL)?;
                    let (status, result, etag) = attention::handle(
                        &app.dir,
                        action,
                        &body,
                        tag.as_deref(),
                        &doc["cards"],
                        &app.attention_secret,
                    )
                    .map_err(from_module)?;
                    tagged(
                        StatusCode::from_u16(status).map_err(|_| INTERNAL)?,
                        result,
                        etag,
                    )
                })
                .await
                .map_err(|_| INTERNAL)??;
                tx.commit().await?;
                Ok(reply)
            })
            .await
            .map_err(|_| INTERNAL)?
        }
        _ => Err(Failure(StatusCode::NOT_FOUND, "Not found.")),
    }
}
fn metrics(app: &App) -> Value {
    let disk = disk_space(&app.dir);
    json!({"version":VERSION,"revision":app.revision,"free":disk.map(|v|v.0),"total":disk.map(|v|v.1)})
}

async fn index(app: &App, headers: &HeaderMap) -> Result<Response, Failure> {
    let token = auth::cookie_token(headers);
    let session = app.auth.read_session(token.as_deref()).await?;
    let mut initial = lumo_core::Initial {
        session: serde_json::from_value(session).map_err(|_| INTERNAL)?,
        ..Default::default()
    };
    if initial.session.user.is_some() {
        let user = app.auth.require_user(token.as_deref()).await?;
        let (bytes, tag) = app
            .boards
            .read(user.id, user.admin(), "3")
            .await
            .map_err(from_module)?;
        initial.dashboard = serde_json::from_slice(&bytes).map_err(|_| INTERNAL)?;
        initial.etag = tag;
        initial.metrics = metrics(app);
        if user.admin() {
            initial.feed = app.updates.feed().await
        }
        app.auth.recheck(token.as_deref(), &user).await?;
        // Best effort: a busy database must not fail the page.
        let _ = app.auth.renew(token.as_deref()).await;
    }
    let seed = html_escape(&serde_json::to_string(&initial).map_err(|_| INTERNAL)?);
    let theme = match initial.dashboard["theme"].as_str() {
        Some("light") => "light",
        Some("system") => "system",
        _ => "dark",
    };
    let view = lumo_ui::render(initial);
    let page = std::str::from_utf8(&app.html)
        .map_err(|_| INTERNAL)?
        .replacen("data-theme=\"dark\"", &format!("data-theme=\"{theme}\""), 1)
        .replacen(
            "<!--app-->",
            &format!("{view}<div hidden id=\"initial\" data-state=\"{seed}\"></div>"),
            1,
        );
    Ok((
        [(CONTENT_TYPE, "text/html; charset=utf-8"), (VARY, "Cookie")],
        page,
    )
        .into_response())
}

async fn events(app: Arc<App>, headers: &HeaderMap) -> Result<Response, Failure> {
    use axum::response::{
        Sse,
        sse::{Event, KeepAlive},
    };
    let token = auth::cookie_token(headers);
    app.auth
        .require_user(token.as_deref())
        .await?
        .require_admin()?;
    let mut updates = app.updates.subscribe();
    let mut shutdown = app.shutdown.clone();
    let stream = async_stream::stream! {
        yield Ok::<_,std::convert::Infallible>(Event::default().comment("connected"));
        loop{
            let refresh = tokio::select!{
                _=shutdown.changed()=>break,
                changed=updates.changed()=>if changed.is_err(){break}else{true},
                _=tokio::time::sleep(Duration::from_secs(60))=>false,
            };
            if !app.auth.require_user(token.as_deref()).await.is_ok_and(|user|user.admin()){break}
            if refresh {
                yield Ok::<_,std::convert::Infallible>(Event::default().data("refresh"));
            }
        }
    };
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response())
}

pub fn doctor(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    if !dir.is_dir() || disk_space(dir).is_none() {
        return Err("Data directory is unavailable".into());
    }
    if DIST.get_file("index.html").is_none() || !assets().keys().any(|name| name.ends_with(".wasm"))
    {
        return Err("Missing client assets".into());
    }
    tempfile::tempfile_in(dir)?;
    let path = dir.join("lumo.sqlite");
    if path.exists() {
        let db = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let result: String = db.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        if result != "ok" {
            return Err("Database check failed".into());
        }
        let version = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if !schema::supported(version) {
            return Err(schema::TOO_NEW.into());
        }
    }
    Ok(())
}
