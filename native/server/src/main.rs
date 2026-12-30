//! Native web server and explicit, isolated operator commands.
#[path = "../../../rust/src/attention/mod.rs"]
mod attention;
mod auth;
#[path = "../../../rust/src/backup.rs"]
mod backup;
mod collector;
mod dashboard;
#[path = "../../../rust/src/discovery.rs"]
mod discovery;
mod hermes;
mod server;
mod updates;

use std::{
    env, io,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn env_or(key: &str, fallback: &str) -> String {
    env::var(key)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}
async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(env_or("DATA_DIR", "./data"));
    let args: Vec<_> = env::args().skip(1).collect();
    let command = args.first().map_or("serve", String::as_str);
    match command {
        "backup" if args.len()==1=>return Ok(backup::cli(&dir,"create",VERSION)?),
        "backup" if args.len()==2=>return Ok(backup::cli(&dir,&args[1],VERSION)?),
        "restore" if args.len()==2=>{
            let input=std::fs::File::open(&args[1])?;
            let mut child=std::process::Command::new(env::current_exe()?).args(["backup","restore"]).stdin(input).spawn()?;
            if !child.wait()?.success(){return Err("Unable to stage restore".into())}
            return Ok(())
        },
        "collect"=>return Ok(collector::cli(&args[1..]).await?),
        "hermes"=>return Ok(hermes::cli(&args[1..])?),
        "admin"=>return auth::admin_cli(&dir,&args[1..]).await,
        "doctor"=>{
            server::doctor(&dir)?;
            println!("Lumo {VERSION}: storage and embedded client checks passed");
            return Ok(())
        },
        "serve" if args.len()<=1=>{},
        _=>return Err("Usage: lumo serve | doctor | admin grant USER | admin revoke USER | backup [create|verify|restore] | restore FILE | collect CONFIG DIR | hermes ...".into()),
    }
    let host = env_or("HOST", "127.0.0.1");
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(&host);
    let port: u16 = env_or("PORT", "8080").parse().map_err(|_| "Invalid PORT")?;
    let (stop, shutdown) = tokio::sync::watch::channel(false);
    let app = server::build(
        shutdown,
        dir,
        env_or("REVISION", "local"),
        env::var("LUMO_LABEL").unwrap_or_else(|_| "My dashboard".to_owned()),
    )
    .await?;
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let listener = tokio::net::TcpListener::bind((host, port)).await?;
    eprintln!("Listening on {}", listener.local_addr()?);
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        tokio::select! {_=term.recv()=>{},_=tokio::signal::ctrl_c()=>{}}
        stop.send_replace(true);
    })
    .await?;
    Ok(())
}
#[tokio::main(worker_threads = 2)]
async fn main() -> std::process::ExitCode {
    match run().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            if e.downcast_ref::<io::Error>().is_some() {
                eprintln!("Unable to open data or listener: {e}");
            } else {
                eprintln!("{e}");
            }
            std::process::ExitCode::FAILURE
        }
    }
}
