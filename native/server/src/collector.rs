//! Standalone operator exporter. The web server only reads the published snapshot.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::task::JoinSet;
use url::Url;

mod providers;

#[cfg(test)]
mod tests;

type Result<T> = std::result::Result<T, &'static str>;

const MAX_FEED_BYTES: usize = 512 * 1024;
const MAX_LINKS: usize = 500;
const MAX_CHECKS: usize = 64;
const MAX_VOLUMES: usize = 64;
const CHECK_WORKERS: usize = 5;

#[derive(Deserialize)]
struct Config {
    #[serde(default)]
    providers: Map<String, Value>,
    #[serde(default)]
    links: Vec<Link>,
    #[serde(default)]
    check: Vec<String>,
    #[serde(default)]
    volumes: Vec<Volume>,
}

#[derive(Deserialize)]
struct Link {
    name: Value,
    url: Value,
    #[serde(default = "other")]
    category: Value,
}

fn other() -> Value {
    Value::from("Other")
}

#[derive(Deserialize)]
struct Volume {
    name: String,
    path: PathBuf,
    #[serde(default, deserialize_with = "present_value")]
    id: Option<Value>,
}

fn present_value<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

#[derive(Debug, Serialize)]
struct App {
    source: &'static str,
    name: String,
    url: String,
    category: String,
    status: &'static str,
}

#[derive(Debug, Serialize)]
struct Disk {
    name: String,
    free: u64,
    total: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
}

#[derive(Debug, Serialize)]
struct Snapshot {
    version: u8,
    at: u64,
    apps: Vec<App>,
    metrics: Map<String, Value>,
    disks: Vec<Disk>,
}

fn public_url(raw: &str) -> Option<Url> {
    let (scheme, address) = raw.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || address.is_empty()
        || address.starts_with('/')
        || raw.chars().count() > 1024
        || raw.chars().any(|c| {
            c.is_whitespace() || c <= '\u{1f}' || matches!(c, '?' | '#' | '@' | '\\' | '{' | '}')
        })
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (url.host().is_some() && url.port() != Some(0)).then_some(url)
}

fn entry(
    source: &'static str,
    name: Option<&str>,
    url: Option<&str>,
    category: Option<&str>,
    status: &'static str,
) -> Option<App> {
    let (name, url, category) = (name?.trim(), url?, category?);
    if name.is_empty() || public_url(url).is_none() {
        return None;
    }
    Some(App {
        source,
        name: name.chars().take(48).collect(),
        url: url.into(),
        category: category.chars().take(36).collect(),
        status,
    })
}

fn snapshot(apps: Vec<App>, metrics: Map<String, Value>, disks: Vec<Disk>) -> Result<Snapshot> {
    if apps.len() > MAX_LINKS {
        return Err("Too many links");
    }
    let metrics = metrics
        .into_iter()
        .filter_map(|(key, value)| match key.as_str() {
            "streams" | "plays" | "lights" | "entities" | "clients" | "devices"
                if value.is_u64() =>
            {
                Some((key, value))
            }
            "version" => {
                let version = match value {
                    Value::String(version) => version,
                    Value::Number(version) => version.to_string(),
                    _ => return None,
                };
                let bytes = version.as_bytes();
                ((2..=23).contains(&bytes.len())
                    && bytes[0].is_ascii_digit()
                    && bytes.iter().all(|b| b.is_ascii_digit() || *b == b'.'))
                .then(|| (key, Value::from(version)))
            }
            _ => None,
        })
        .collect();
    Ok(Snapshot {
        version: 1,
        at: crate::now_ms(),
        apps,
        metrics,
        disks,
    })
}

fn read_volume(volume: &Volume) -> Result<Option<Disk>> {
    use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt};

    let path =
        CString::new(volume.path.as_os_str().as_bytes()).map_err(|_| "Invalid volume path")?;
    let mut disk = MaybeUninit::<libc::statvfs>::uninit();
    // Both pointers are valid for the call. statvfs initializes the output on success.
    let disk = unsafe {
        if libc::statvfs(path.as_ptr(), disk.as_mut_ptr()) != 0 {
            return Err("Volume unavailable");
        }
        disk.assume_init()
    };
    let bytes = |blocks: libc::fsblkcnt_t| {
        u64::try_from(u128::from(disk.f_frsize) * u128::from(blocks))
            .map_err(|_| "Volume size out of range")
    };
    let (free, total) = (bytes(disk.f_bavail)?, bytes(disk.f_blocks)?);
    let mut id = None;
    if let Some(value) = &volume.id {
        let Some(value) = value.as_str().filter(|value| {
            (1..=64).contains(&value.len())
                && *value != "local"
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        }) else {
            return Ok(None);
        };
        id = Some(value.to_owned());
    }
    Ok((total > 0 && free <= total).then(|| Disk {
        name: volume.name.chars().take(32).collect(),
        free,
        total,
        id,
    }))
}

fn health(code: u16) -> &'static str {
    match code {
        401 | 403 => "protected",
        200..=399 => "up",
        _ => "down",
    }
}

async fn check_urls(apps: &mut [App], targets: &[String]) -> Result<()> {
    let approved: BTreeSet<_> = targets.iter().map(String::as_str).collect();
    let mut urls = apps
        .iter()
        .map(|app| app.url.as_str())
        .filter(|url| approved.contains(url))
        .collect::<BTreeSet<_>>();
    if urls.is_empty() {
        return Ok(());
    }
    if urls.len() > MAX_CHECKS {
        return Err("Too many HTTP checks");
    }
    let use_tls = urls
        .iter()
        .any(|raw| public_url(raw).is_some_and(|url| url.scheme() == "https"));
    let client = providers::client(Duration::from_secs(2), Duration::from_secs(4), use_tls)
        .await?
        .build()
        .map_err(|_| "Could not initialize HTTP checks")?;
    let mut jobs = JoinSet::new();
    let mut queue = || {
        let url = urls.pop_first()?.to_owned();
        let client = client.clone();
        Some(async move {
            let status = client
                .get(&url)
                .send()
                .await
                .map_or("down", |response| health(response.status().as_u16()));
            (url, status)
        })
    };
    for job in std::iter::from_fn(&mut queue).take(CHECK_WORKERS) {
        jobs.spawn(job);
    }
    let mut statuses = HashMap::new();
    while let Some(result) = jobs.join_next().await {
        let (url, status) = result.map_err(|_| "HTTP check failed")?;
        statuses.insert(url, status);
        if let Some(job) = queue() {
            jobs.spawn(job);
        }
    }
    for app in apps {
        if let Some(status) = statuses.get(&app.url) {
            app.status = status;
        }
    }
    Ok(())
}

async fn collect(config: Config, secret: impl Fn(&str) -> Result<String>) -> Result<Snapshot> {
    let mut apps: Vec<_> = config
        .links
        .iter()
        .filter_map(|link| {
            entry(
                "Manual",
                link.name.as_str(),
                link.url.as_str(),
                link.category.as_str(),
                "unknown",
            )
        })
        .collect();
    let mut metrics = Map::new();
    for (name, value) in config.providers {
        let cfg: providers::Config =
            serde_json::from_value(value).map_err(|_| "Invalid provider configuration")?;
        let (links, values) = providers::collect(&name, &cfg, secret(&cfg.env)?).await?;
        apps.extend(links);
        metrics.extend(values);
    }
    let mut disks = Vec::new();
    for (index, volume) in config.volumes.iter().enumerate() {
        if let Some(disk) = read_volume(volume)?
            && index < MAX_VOLUMES
        {
            disks.push(disk);
        }
    }
    check_urls(&mut apps, &config.check).await?;
    snapshot(apps, metrics, disks)
}

fn publish(directory: &Path, snapshot: &Snapshot) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let encoded = serde_json::to_vec(snapshot).map_err(|_| "Could not encode feed")?;
    if encoded.len() > MAX_FEED_BYTES {
        return Err("Feed too large");
    }
    let mut file = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o600))
        .tempfile_in(directory)
        .map_err(|_| "Could not create temporary feed")?;
    file.write_all(&encoded)
        .and_then(|_| file.as_file().sync_all())
        .map_err(|_| "Could not write temporary feed")?;
    file.persist(directory.join("discovery.json"))
        .map_err(|_| "Could not replace feed")?;
    Ok(())
}

async fn run_once(config: &Path, directory: &Path) -> Result<()> {
    let bytes = tokio::fs::read(config)
        .await
        .map_err(|_| "Could not read configuration")?;
    let config = serde_json::from_slice(&bytes).map_err(|_| "Invalid configuration")?;
    let data = collect(config, |name| {
        std::env::var(name).map_err(|_| "Provider credential unavailable")
    })
    .await?;
    publish(directory, &data)
}

/// Run as `lumo collect CONFIG DIRECTORY [--interval SECONDS]`.
/// Without an interval, one failed sample returns an error. In interval mode,
/// each attempt reloads the config and preserves the previous feed on failure.
pub async fn cli(args: &[String]) -> std::result::Result<(), String> {
    let (config, directory, seconds) = match args {
        [config, directory] => (config, directory, None),
        [config, directory, flag, seconds] if flag == "--interval" => {
            let seconds = seconds
                .parse::<u64>()
                .ok()
                .filter(|&value| value > 0)
                .ok_or("Interval must be a positive number of seconds")?;
            (config, directory, Some(Duration::from_secs(seconds)))
        }
        _ => return Err("Usage: lumo collect CONFIG DIRECTORY [--interval SECONDS]".into()),
    };
    let (config, directory) = (Path::new(config), Path::new(directory));
    let one_sample = || async {
        run_once(config, directory)
            .await
            .map_err(|error| format!("Snapshot not replaced: {error}"))
    };
    let Some(interval) = seconds else {
        return one_sample().await;
    };
    tokio::select! {
        result = tokio::signal::ctrl_c() => result.map_err(|_| "Could not listen for Ctrl-C".into()),
        () = async {
            loop {
                if let Err(message) = one_sample().await {
                    eprintln!("{message}");
                }
                tokio::time::sleep(interval).await;
            }
        } => Ok(()),
    }
}
