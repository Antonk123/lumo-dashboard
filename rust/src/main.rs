mod attention;
mod auth;
mod backup;
mod dashboard;
mod discovery;
mod server;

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
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let dir = env::var_os("DATA_DIR")
        .filter(|value| !value.is_empty())
        .map_or_else(|| PathBuf::from("./data"), PathBuf::from);
    let args: Vec<_> = env::args_os().skip(1).collect();
    if !args.is_empty() {
        let [group, command] = args.as_slice() else {
            return Err("Usage: lumo backup create|verify|restore".into());
        };
        match (group.to_str(), command.to_str()) {
            (Some("backup"), Some(command @ ("create" | "verify" | "restore"))) => {
                return Ok(backup::cli(&dir, command, VERSION)?);
            }
            _ => return Err("Usage: lumo backup create|verify|restore".into()),
        }
    }

    let host = env_or("HOST", "127.0.0.1");
    let host = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(&host);
    let port: u16 = env_or("PORT", "8080").parse().map_err(|_| "Invalid PORT")?;
    let app = server::build(
        dir,
        env_or("REVISION", "local"),
        env::var("LUMO_LABEL").unwrap_or_else(|_| "My dashboard".to_owned()),
    )?;
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let listener = tokio::net::TcpListener::bind((host, port)).await?;
    eprintln!("Listening on {}", listener.local_addr()?);
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        tokio::select! {
            _ = terminate.recv() => {},
            _ = tokio::signal::ctrl_c() => {},
        }
    })
    .await?;
    Ok(())
}

#[tokio::main(worker_threads = 2)]
async fn main() -> std::process::ExitCode {
    if let Err(error) = run().await {
        // Startup errors must not print configuration or request contents.
        if error.downcast_ref::<io::Error>().is_some() {
            eprintln!("Unable to open the server or its data directory: {error}");
        } else {
            eprintln!("{error}");
        }
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
