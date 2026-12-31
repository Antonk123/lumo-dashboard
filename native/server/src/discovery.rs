use crate::now_ms;
use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    sync::LazyLock,
};
use url::Url;

const DISCOVERY_LIMIT: usize = 512 * 1024;
const ALIAS_LIMIT: usize = 16 * 1024;
const MAX_ALIASES: usize = 64;
const MAX_SNAPSHOT_AGE: u64 = 300_000;
const MAX_SNAPSHOT_SKEW: u64 = 30_000;
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const MAX_DATE: u64 = 8_640_000_000_000_000;
const SOURCES: [&str; 4] = ["Portainer", "Proxy", "Homepage", "Manual"];
const FLAGS: [&str; 7] = [
    "up",
    "protected",
    "tls",
    "down",
    "running",
    "stopped",
    "unknown",
];
const PRODUCT_ALIASES: [&str; 11] = [
    "Proxmox",
    "Proxmox Backup Server",
    "Plex",
    "qBittorrent for Plex",
    "qBittorrent",
    "Portainer",
    "Tautulli",
    "Audiobookshelf",
    "qBittorrent for Audiobookshelf",
    "Immich",
    "Speedtest",
];

static MONITOR_ALIAS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[\p{L}\p{N}](?:[\p{L}\p{N} ()-]{0,46}[\p{L}\p{N})])?\z")
        .expect("valid monitor alias pattern")
});
static VERSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[0-9][0-9.]{1,22}\z").expect("valid version pattern"));

#[derive(PartialEq)]
struct Identity {
    dev: u64,
    ino: u64,
    size: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}

impl From<&Metadata> for Identity {
    fn from(stat: &Metadata) -> Self {
        Self {
            dev: stat.dev(),
            ino: stat.ino(),
            size: stat.size(),
            mtime: (stat.mtime(), stat.mtime_nsec()),
            ctime: (stat.ctime(), stat.ctime_nsec()),
        }
    }
}

pub struct Snapshot {
    pub feed: Value,
    pub inventory: Option<HashSet<String>>,
    identity: Option<Identity>,
}

impl Snapshot {
    pub fn is_current(&self, dir: &Path) -> bool {
        self.identity.as_ref().is_some_and(|identity| {
            fs::symlink_metadata(dir.join("discovery.json"))
                .is_ok_and(|stat| stat.is_file() && *identity == Identity::from(&stat))
        })
    }

    fn empty(state: &str) -> Self {
        Self {
            feed: json!({"state": state, "at": null, "apps": [], "metrics": {}, "disks": [], "sources": []}),
            inventory: None,
            identity: None,
        }
    }
}

fn snapshot_state(at: u64, now: u64) -> &'static str {
    if at > MAX_SAFE_INTEGER || at > now.saturating_add(MAX_SNAPSHOT_SKEW) {
        "invalid"
    } else if now.saturating_sub(at) > MAX_SNAPSHOT_AGE {
        "stale"
    } else {
        "fresh"
    }
}

pub fn fresh_snapshot(at: u64, now: u64) -> bool {
    snapshot_state(at, now) == "fresh"
}

pub fn fresh_observation(at: u64, snapshot_at: u64, now: u64) -> bool {
    at > 0 && at <= MAX_SAFE_INTEGER && at <= now.min(snapshot_at) && now - at <= MAX_SNAPSHOT_AGE
}

fn open_input(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

fn parse_json(bytes: &[u8]) -> Result<Value, ()> {
    serde_json::from_str(&String::from_utf8_lossy(bytes)).map_err(|_| ())
}

pub fn read_json(path: &Path, limit: usize) -> Result<Option<Value>, ()> {
    let file = match open_input(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    let stat = file.metadata().map_err(|_| ())?;
    // getuid takes no arguments and returns the process's real UID.
    let uid = unsafe { libc::getuid() };
    if !stat.is_file()
        || stat.uid() != uid
        || stat.nlink() != 1
        || stat.size() > limit as u64
        || stat.mode() & 0o077 != 0
    {
        return Err(());
    }

    let mut bytes = Vec::new();
    file.take(stat.size().saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| ())?;
    if bytes.len() as u64 != stat.size() {
        return Err(());
    }
    parse_json(&bytes).map(Some)
}

pub fn reviewed_names(dir: &Path) -> (HashSet<String>, HashSet<String>) {
    fn names(value: &Value, valid: impl Fn(&str) -> bool) -> Option<HashSet<String>> {
        let names = value
            .as_array()
            .filter(|names| names.len() <= MAX_ALIASES)?;
        names
            .iter()
            .map(|name| name.as_str().filter(|name| valid(name)).map(str::to_owned))
            .collect()
    }

    let mut monitors = PRODUCT_ALIASES
        .into_iter()
        .map(str::to_owned)
        .collect::<HashSet<_>>();
    let mut volumes = HashSet::new();
    if let Ok(Some(doc)) = read_json(&dir.join("hermes-aliases.json"), ALIAS_LIMIT)
        && doc.as_object().is_some_and(|fields| fields.len() == 3)
        && nonnegative(&doc["version"]) == Some(1)
        && let Some(reviewed) = names(&doc["monitors"], |name| MONITOR_ALIAS.is_match(name))
        && let Some(reviewed_volumes) = names(&doc["volumes"], |name| valid_id(name, 32))
    {
        monitors.extend(reviewed);
        volumes = reviewed_volumes;
    }
    (monitors, volumes)
}

fn js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000d}' | '\u{0020}' | '\u{00a0}' | '\u{1680}' |
        '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' |
        '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

fn text(value: &Value, max: usize) -> Option<&str> {
    value.as_str().filter(|s| {
        !s.trim_matches(js_whitespace).is_empty()
            && s.encode_utf16().count() <= max
            && !s.bytes().any(|b| b <= 0x1f || b == 0x7f)
    })
}

fn finite(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite())
}

fn nonnegative(value: &Value) -> Option<u64> {
    finite(value)
        .filter(|&n| (0.0..=MAX_SAFE_INTEGER as f64).contains(&n) && n.fract() == 0.0)
        .map(|n| n as u64)
}

fn number(n: f64) -> Value {
    // Match JSON.stringify for whole, safe numbers, including negative zero.
    if n.abs() <= MAX_SAFE_INTEGER as f64 && n.fract() == 0.0 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

fn valid_id(id: &str, max: usize) -> bool {
    (1..=max).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn identifier(value: &Value) -> Option<&str> {
    value.as_str().filter(|id| valid_id(id, 64))
}

fn rows(input: &Value) -> &[Value] {
    input.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn project_rows(
    input: &Value,
    max: usize,
    mut project: impl FnMut(&Value) -> Option<Map<String, Value>>,
) -> Vec<Value> {
    let mut ids = HashSet::new();
    let mut output = Vec::new();
    for row in rows(input) {
        if output.len() == max {
            break;
        }
        let (Some(id), Some(name)) = (identifier(&row["id"]), text(&row["name"], 64)) else {
            continue;
        };
        if !ids.contains(id)
            && let Some(fields) = project(row)
        {
            ids.insert(id);
            let mut item = Map::from_iter([("id".into(), json!(id)), ("name".into(), json!(name))]);
            item.extend(fields);
            output.push(Value::Object(item));
        }
    }
    output
}

fn interval(value: &Value) -> Option<Value> {
    let up = nonnegative(&value["up"])?;
    let down = nonnegative(&value["down"])?;
    let bars = value["bars"]
        .as_str()
        .filter(|s| s.len() == 24 && s.bytes().all(|b| matches!(b, b'u' | b'd' | b'?' | b'-')))?;
    Some(json!({"up": up, "down": down, "bars": bars}))
}

fn flag(value: Option<&Value>) -> Option<Value> {
    value.filter(|v| v.is_boolean() || v.is_null()).cloned()
}

fn percent(value: &Value) -> Option<f64> {
    finite(value).filter(|n| (0.0..=100.0).contains(n))
}

fn nullable(value: &Value, project: impl FnOnce(&Value) -> Option<Value>) -> Option<Value> {
    if value.is_null() {
        Some(Value::Null)
    } else {
        project(value)
    }
}

fn project_cluster(row: &Value) -> Option<Map<String, Value>> {
    let quorum = flag(row.get("quorum"))?;
    let nodes = &row["nodes"];
    if !(1..=64).contains(&rows(nodes).len()) {
        return None;
    }
    let members = project_rows(nodes, 64, |node| {
        let online = flag(node.get("online"))?;
        let cpu = nullable(node.get("cpu")?, |v| percent(v).map(number))?;
        let ram = nullable(node.get("ram")?, |v| percent(v).map(number))?;
        let vms = nullable(node.get("vms")?, |v| nonnegative(v).map(Value::from))?;
        let containers = nullable(node.get("containers")?, |v| nonnegative(v).map(Value::from))?;
        Some(Map::from_iter([
            ("online".into(), online),
            ("cpu".into(), cpu),
            ("ram".into(), ram),
            ("vms".into(), vms),
            ("containers".into(), containers),
        ]))
    });
    // Losing any node makes the cluster unsuitable for display.
    (members.len() == rows(nodes).len())
        .then(|| Map::from_iter([("quorum".into(), quorum), ("nodes".into(), json!(members))]))
}

fn diagnostic(value: &Value) -> Option<Value> {
    let fields = value.as_object()?;
    let kind = value["kind"].as_str()?;
    match (kind, fields.len()) {
        ("http_status", 2) => {
            let status = nonnegative(&value["status"]).filter(|n| (400..=599).contains(n))?;
            Some(json!({"kind": kind, "status": status}))
        }
        ("timeout" | "dns" | "tls" | "refused", 1) => Some(json!({"kind": kind})),
        _ => None,
    }
}

fn project_monitors(data: &Value, at: u64, now: u64, aliases: &HashSet<String>) -> Vec<Value> {
    project_rows(&data["monitors"], 128, |row| {
        let group = match row.get("group") {
            Some(value) => Some(value.as_bool()?),
            None => None,
        };
        let state = row["state"]
            .as_str()
            .filter(|s| ["up", "down", "unknown"].contains(s))?;
        let day = interval(&row["day"])?;
        let week = interval(&row["week"])?;
        let mut monitor = Map::from_iter([
            ("state".into(), json!(state)),
            ("day".into(), day),
            ("week".into(), week),
        ]);
        if let Some(group) = group {
            monitor.insert("group".into(), json!(group));
        }
        if group != Some(true) {
            if let Some(alias) = row["modelAlias"]
                .as_str()
                .filter(|alias| aliases.contains(*alias))
            {
                monitor.insert("modelAlias".into(), json!(alias));
            }
            if let Some(observed_at) = nonnegative(&row["observedAt"])
                .filter(|&observed_at| fresh_observation(observed_at, at, now))
            {
                monitor.insert("observedAt".into(), json!(observed_at));
                if group == Some(false)
                    && state == "down"
                    && let Some(value) = diagnostic(&row["diagnostic"])
                {
                    monitor.insert("diagnostic".into(), value);
                }
            }
        }
        Some(monitor)
    })
}

fn project_stats(input: &Value) -> Map<String, Value> {
    [
        "running",
        "stopped",
        "queued",
        "backupOk",
        "backupFailed",
        "backupAt",
        "downloadMbps",
        "uploadMbps",
        "latencyMs",
        "blockedPercent",
        "downloadBps",
        "temperatureC",
    ]
    .into_iter()
    .filter_map(|key| {
        let value = &input[key];
        let projected = match key {
            "backupAt" => Value::from(nonnegative(value).filter(|&n| n <= MAX_DATE)?),
            "blockedPercent" => number(percent(value)?),
            "temperatureC" => number(finite(value).filter(|n| (-100.0..=100.0).contains(n))?),
            "downloadMbps" | "uploadMbps" | "latencyMs" | "downloadBps" => {
                number(finite(value).filter(|&n| n >= 0.0)?)
            }
            _ => Value::from(nonnegative(value)?),
        };
        Some((key.into(), projected))
    })
    .collect()
}

// Small, static operator-generated thumbnails only. No URLs, metadata or animation.
fn poster(input: &Value) -> Option<&str> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let uri = input.as_str()?;
    let data = uri.strip_prefix("data:image/webp;base64,")?;
    if data.len() > 16_384 { return None; }
    let bytes = STANDARD.decode(data).ok()?;
    let le = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    if bytes.len() < 30 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WEBP"
        || le(4) != bytes.len() - 8 || le(16).next_multiple_of(2) != bytes.len() - 20 {
        return None;
    }
    let (width, height) = match &bytes[12..16] {
        b"VP8 " if bytes[20] & 1 == 0 && bytes[23..26] == [0x9d, 1, 0x2a] =>
            (le(26) & 0x3fff, (le(26) >> 16) & 0x3fff),
        b"VP8L" if bytes[20] == 0x2f =>
            (1 + (le(21) & 0x3fff), 1 + ((le(21) >> 14) & 0x3fff)),
        _ => return None,
    };
    ((1..=320).contains(&width) && (1..=480).contains(&height)).then_some(uri)
}

fn project_session(row: &Value) -> Option<Value> {
    let state = row["state"].as_str()?;
    if !matches!(state, "playing" | "paused" | "buffering") { return None; }
    let mut session = json!({
        "viewer":text(&row["viewer"], 64)?, "title":text(&row["title"], 200)?,
        "player":text(&row["player"], 64)?, "state":state
    });
    for key in ["quality", "decision"] {
        if let Some(value) = text(&row[key], 32) { session[key] = json!(value); }
    }
    if let Some((pos, duration)) = nonnegative(&row["positionMs"]).zip(nonnegative(&row["durationMs"]))
        .filter(|(p, d)| *d > 0 && p <= d) {
        session["positionMs"] = json!(pos);
        session["durationMs"] = json!(duration);
    }
    if let Some(image) = poster(&row["poster"]) { session["poster"] = json!(image); }
    Some(session)
}

fn project_resolvers(input: &Value) -> Vec<Value> {
    let projected = project_rows(input, 8, |row| {
        let mut fields = Map::new();
        if let Some((q, b)) = nonnegative(&row["queries"]).zip(nonnegative(&row["blocked"]))
            .filter(|(queries, blocked)| blocked <= queries) {
            fields.insert("queries".into(), json!(q));
            fields.insert("blocked".into(), json!(b));
        }
        Some(fields)
    });
    // Dropping one invalid or duplicate source would silently skew the combined rate.
    if projected.len() == rows(input).len() { projected } else { Vec::new() }
}

fn project_history(input: &Value) -> Map<String, Value> {
    ["clients", "streams", "plays", "lights", "downloadMbps", "uploadMbps"]
        .into_iter()
        .filter_map(|key| {
            let series = rows(&input[key]);
            if !(2..=120).contains(&series.len()) {
                return None;
            }
            let values = series
                .iter()
                .map(|value| finite(value).filter(|&n| n >= 0.0).map(number))
                .collect::<Option<Vec<_>>>()?;
            Some((key.into(), Value::Array(values)))
        })
        .collect()
}

fn app_url(value: &Value) -> Option<Url> {
    let value = text(value, 1024)?;
    let (scheme, path) = value.split_once("://")?;
    let authority = path.split('/').next()?;
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || authority.is_empty()
        || authority.contains('@')
        || value.contains(|c| matches!(c, '?' | '#' | '\\') || js_whitespace(c))
    {
        return None;
    }
    let url = Url::parse(value).ok()?;
    (url.host().is_some() && url.username().is_empty() && url.password().is_none()).then_some(url)
}

fn app_catalogue(input: &[Value], stale: bool) -> Vec<Value> {
    let mut positions = HashMap::new();
    let mut apps: Vec<Value> = Vec::new();
    for row in input {
        let Some(source) = row["source"].as_str().filter(|s| SOURCES.contains(s)) else {
            continue;
        };
        let (Some(name), Some(url)) = (text(&row["name"], 48), app_url(&row["url"])) else {
            continue;
        };
        let href = url.as_str();
        let key = href.strip_suffix('/').unwrap_or(href);
        let index = *positions.entry(key.to_owned()).or_insert_with(|| {
            let category = text(&row["category"], 36).map(|s| s.trim_matches(js_whitespace));
            apps.push(json!({
                "url": href,
                "name": name.trim_matches(js_whitespace),
                "category": category.unwrap_or("Other"),
                "sources": [],
                "status": "unknown",
            }));
            apps.len() - 1
        });
        let app = &mut apps[index];
        let sources = app["sources"].as_array_mut().expect("catalogue sources");
        if !sources.iter().any(|s| s == source) {
            sources.push(json!(source));
        }
        if !stale {
            let status = match row["status"].as_str() {
                Some("down") if row["failure"] == "tls" && url.scheme() == "https" => "tls",
                Some("tls") | None => "unknown",
                Some(value) => value,
            };
            let next = FLAGS.iter().position(|&flag| flag == status);
            let current = FLAGS.iter().position(|&status| app["status"] == status);
            if let (Some(next), Some(current)) = (next, current)
                && next < current
            {
                app["status"] = json!(FLAGS[next]);
            }
        }
    }
    apps
}

// The metric version uses JavaScript's String conversion, including array joins.
fn version_string(value: &Value) -> Result<String, ()> {
    match value {
        Value::Array(values) => values
            .iter()
            .map(|v| {
                if v.is_null() {
                    Ok(String::new())
                } else {
                    version_string(v)
                }
            })
            .collect::<Result<Vec<_>, _>>()
            .map(|parts| parts.join(",")),
        Value::Number(_) => {
            let n = value.as_f64().ok_or(())?;
            if n == 0.0 {
                Ok("0".into())
            } else if (1e-6..1e21).contains(&n.abs()) {
                Ok(n.to_string())
            } else {
                Ok(format!("{n:e}"))
            }
        }
        Value::Object(fields) if fields.contains_key("toString") => Err(()),
        Value::Object(_) => Ok("[object Object]".into()),
        Value::String(s) => Ok(s.clone()),
        _ => Ok(value.to_string()),
    }
}

fn project_metrics(input: &Value) -> Result<Map<String, Value>, ()> {
    let mut metrics = [
        "streams", "plays", "lights", "clients", "entities", "devices",
    ]
    .into_iter()
    .filter_map(|key| Some((key.into(), Value::from(nonnegative(&input[key])?))))
    .collect::<Map<_, _>>();
    if let Some(version) = input.get("version") {
        let version = version_string(version)?;
        if VERSION.is_match(&version) {
            metrics.insert("version".into(), json!(version));
        }
    }
    Ok(metrics)
}

fn project_disks(input: &Value) -> Vec<Value> {
    let mut ids = HashSet::new();
    rows(input)
        .iter()
        .filter_map(|disk| {
            let name = text(&disk["name"], 32)?;
            let free = nonnegative(&disk["free"])?;
            let total = nonnegative(&disk["total"]).filter(|&total| total > 0 && free <= total)?;
            let id = match disk.get("id") {
                Some(value) => identifier(value).filter(|&id| id != "local")?.to_owned(),
                None => {
                    let digest = crate::hex::lower(Sha256::digest(name.as_bytes()));
                    format!("vol-{}", &digest[..24])
                }
            };
            ids.insert(id.clone())
                .then(|| json!({"id": id, "name": name, "free": free, "total": total}))
        })
        .take(64)
        .collect()
}

fn project_snapshot(data: &Value, now: u64, aliases: &HashSet<String>) -> Result<Value, ()> {
    let at = nonnegative(&data["at"]).ok_or(())?;
    let state = snapshot_state(at, now);
    let input = data["apps"]
        .as_array()
        .filter(|apps| apps.len() <= 500)
        .ok_or(())?;
    if nonnegative(&data["version"]) != Some(1) || state == "invalid" {
        return Err(());
    }

    let stale = state == "stale";
    let apps = app_catalogue(input, stale);
    let mut feed = json!({"state": state, "at": at, "apps": apps, "metrics": {}, "disks": []});
    if !stale {
        feed["metrics"] = project_metrics(&data["metrics"])?.into();
        feed["disks"] = project_disks(&data["disks"]).into();
        feed["monitors"] = project_monitors(data, at, now, aliases).into();
        feed["clusters"] = project_rows(&data["clusters"], 16, project_cluster).into();
        feed["sensors"] = project_rows(&data["sensors"], 128, |row| {
            let value = number(finite(&row["value"])?);
            let unit = text(&row["unit"], 16)?;
            Some(Map::from_iter([
                ("value".into(), value),
                ("unit".into(), json!(unit)),
            ]))
        })
        .into();
        feed["stats"] = project_stats(&data["stats"]).into();
        feed["history"] = project_history(&data["history"]).into();
        if let Some(resolvers) = data.get("resolvers") {
            feed["resolvers"] = project_resolvers(resolvers).into();
        }
        if let Some(sessions) = data["playback"].as_array().filter(|v| v.len() <= 12) {
            feed["playback"] = Value::Array(sessions.iter().filter_map(project_session).collect());
        }
    }

    feed["sources"] = SOURCES
        .into_iter()
        .filter(|&source| input.iter().any(|app| app["source"] == source))
        .collect();
    Ok(feed)
}

fn monitor_inventory(data: &Value, feed: &Value) -> Option<HashSet<String>> {
    let inventory = &data["monitorInventory"];
    if feed["state"] != "fresh" || inventory["complete"].as_bool() != Some(true) {
        return None;
    }
    let ids = inventory["ids"]
        .as_array()
        .filter(|ids| ids.len() <= 1024)?;
    let monitors = feed["monitors"].as_array()?;
    // Only a complete inventory can authorize removal of missing monitors.
    if data["monitors"].as_array()?.len() != monitors.len() {
        return None;
    }
    let set = ids
        .iter()
        .map(|id| identifier(id).map(str::to_owned))
        .collect::<Option<HashSet<_>>>()?;
    (set.len() == ids.len()
        && monitors
            .iter()
            .all(|m| m["id"].as_str().is_some_and(|id| set.contains(id))))
    .then_some(set)
}

fn read_snapshot(mut file: File, dir: &Path) -> Result<Snapshot, ()> {
    let stat = file.metadata().map_err(|_| ())?;
    if !stat.is_file() || stat.size() > DISCOVERY_LIMIT as u64 {
        return Err(());
    }
    let identity = Identity::from(&stat);
    let mut bytes = vec![0; stat.size() as usize];
    file.read_exact(&mut bytes).map_err(|_| ())?;
    if identity != Identity::from(&file.metadata().map_err(|_| ())?) {
        return Err(());
    }
    let data = parse_json(&bytes)?;
    let (aliases, _) = reviewed_names(dir);
    let feed = project_snapshot(&data, now_ms(), &aliases)?;
    let inventory = monitor_inventory(&data, &feed);
    Ok(Snapshot {
        feed,
        inventory,
        identity: Some(identity),
    })
}

pub fn read(dir: &Path) -> Snapshot {
    match open_input(&dir.join("discovery.json")) {
        Ok(file) => read_snapshot(file, dir).unwrap_or_else(|()| Snapshot::empty("invalid")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Snapshot::empty("missing"),
        Err(_) => Snapshot::empty("invalid"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use tempfile::tempdir;

    const NOW: u64 = 1_800_000_000_000;

    fn sample(at: u64) -> Value {
        json!({"version": 1, "at": at, "apps": []})
    }

    fn project(doc: &Value) -> Value {
        let aliases = PRODUCT_ALIASES.into_iter().map(str::to_owned).collect();
        project_snapshot(doc, NOW, &aliases).expect("valid sample")
    }

    fn monitor(id: &str) -> Value {
        let period = json!({"up": 0, "down": 1, "bars": "ud?-".repeat(6), "extra": true});
        json!({
            "id": id, "name": "Example check", "state": "down",
            "day": period, "week": period, "modelAlias": "Plex",
            "observedAt": NOW - MAX_SNAPSHOT_AGE, "diagnostic": {"kind": "http_status", "status": 503.0},
            "url": "https://example.test/",
        })
    }

    #[test]
    fn snapshot_and_observation_clocks_have_independent_inclusive_bounds() {
        assert!(fresh_snapshot(NOW - MAX_SNAPSHOT_AGE, NOW));
        assert!(fresh_snapshot(NOW + MAX_SNAPSHOT_SKEW, NOW));
        assert!(!fresh_snapshot(NOW - MAX_SNAPSHOT_AGE - 1, NOW));
        assert!(!fresh_snapshot(NOW + MAX_SNAPSHOT_SKEW + 1, NOW));
        assert!(fresh_snapshot(0, 0));
        assert!(!fresh_snapshot(MAX_SAFE_INTEGER + 1, MAX_SAFE_INTEGER + 1));
        assert!(fresh_observation(NOW - MAX_SNAPSHOT_AGE, NOW, NOW));
        assert!(!fresh_observation(NOW - MAX_SNAPSHOT_AGE - 1, NOW, NOW));
        assert!(!fresh_observation(NOW, NOW - 1, NOW));
        assert!(!fresh_observation(NOW + 1, NOW + 1, NOW));
        assert!(!fresh_observation(0, NOW, NOW));

        let mut doc = sample(NOW);
        doc["at"] = json!(NOW as f64);
        assert_eq!(project(&doc)["at"].as_u64(), Some(NOW));
        doc["at"] = json!(NOW as f64 - 0.5);
        assert!(project_snapshot(&doc, NOW, &HashSet::new()).is_err());
    }

    #[test]
    fn catalogue_orders_sources_and_keeps_stale_apps_without_telemetry() {
        let mut doc = sample(NOW);
        doc["apps"] = json!([
            {"source": "Proxy", "name": "\u{feff} Example \u{00a0}", "url": "HTTPS://EXAMPLE.test:443/root/../a/", "status": "running", "secret": "ignored"},
            {"source": "Manual", "name": "Later", "url": "https://example.test/a", "status": "protected"},
            {"source": "Portainer", "name": "Later", "url": "https://example.test/a/", "status": "up"},
            {"source": "Proxy", "name": "Later", "url": "https://example.test/a", "status": "stopped"},
            {"source": "Homepage", "name": "Invalid", "url": "https://example.test/?q=1"},
            {"source": "Manual", "name": "Invalid", "url": "https://user@example.test/"},
            {"source": "Manual", "name": "Invalid", "url": "https:///example.test/"},
            {"source": "Manual", "name": "Invalid", "url": "https://example.test/\u{feff}"},
            {"source": "Manual", "name": "Invalid", "url": "https://example.test/\\foo"},
            {"source": "Manual", "name": "Invalid", "url": "https://example.test/#"},
            {"source": "Other", "name": "Invalid", "url": "https://other.example.test/"},
            {"source": "Manual", "name": "🧭".repeat(25), "url": "https://other.example.test/"}
        ]);
        doc["metrics"] = json!({"streams": 0, "devices": 1.0, "version": [["2026.1"]], "plays": MAX_SAFE_INTEGER + 1});
        let feed = project(&doc);
        assert_eq!(
            feed["apps"],
            json!([{
                "url": "https://example.test/a/", "name": "Example", "category": "Other",
                "sources": ["Proxy", "Manual", "Portainer"], "status": "up"
            }])
        );
        assert_eq!(
            feed["sources"],
            json!(["Portainer", "Proxy", "Homepage", "Manual"])
        );
        assert_eq!(
            feed["metrics"],
            json!({"streams": 0, "devices": 1, "version": "2026.1"})
        );
        doc["at"] = json!(NOW - MAX_SNAPSHOT_AGE - 1);
        let stale = project(&doc);
        assert_eq!(stale["state"], "stale");
        assert_eq!(stale["apps"][0]["status"], "unknown");
        assert_eq!(stale["metrics"], json!({}));
        assert_eq!(stale["disks"], json!([]));
        for key in ["monitors", "clusters", "sensors", "stats", "history"] {
            assert!(stale.get(key).is_none());
        }
        doc["apps"] = json!(vec![Value::Null; 501]);
        assert!(project_snapshot(&doc, NOW, &HashSet::new()).is_err());
    }

    #[test]
    fn optional_widget_details_are_bounded_and_fresh_only() {
        let mut doc = sample(NOW);
        let poster = "data:image/webp;base64,UklGRiIAAABXRUJQVlA4IBYAAAAwAQCdASoBAAEADsD+JaQAA3AAAAAA";
        let session = json!({"viewer":"Example", "title":"Test", "player":"Web", "state":"playing", "poster":poster});
        doc["playback"] = json!([session, {"viewer":"Test", "title":"Film", "player":"TV", "state":"paused", "poster":"https://example.test/never", "raw":"omit"}]);
        doc["resolvers"] = json!([{"id":"a","name":"A","queries":0,"blocked":0}, {"id":"b","name":"B","queries":5,"blocked":6}]);
        let data = project(&doc);
        assert_eq!(data["playback"][0], session);
        assert!(data["playback"][1].get("poster").is_none());
        assert!(data["playback"][1].get("raw").is_none());
        assert_eq!(data["resolvers"][0]["queries"], 0);
        assert!(data["resolvers"][1].get("blocked").is_none());
        doc["resolvers"][1]["id"] = json!("a");
        assert_eq!(project(&doc)["resolvers"], json!([]));
        doc["at"] = json!(NOW - MAX_SNAPSHOT_AGE - 1);
        assert!(project(&doc).get("playback").is_none());
        assert!(project(&doc).get("resolvers").is_none());
    }

    #[test]
    fn telemetry_projects_only_bounded_fields_and_keeps_nulls_and_zeroes() {
        let mut doc = sample(NOW);
        let node = json!({
            "id": "n1", "name": "Lab node", "online": null, "cpu": 0, "ram": 100,
            "vms": null, "containers": 0, "ignore": "unprojected"
        });
        let mut invalid_node = node.clone();
        invalid_node.as_object_mut().unwrap().remove("vms");
        doc["clusters"] = json!([
            {"id": "valid", "name": "Example lab", "quorum": false, "nodes": [node]},
            {"id": "duplicate", "name": "Example lab", "quorum": true, "nodes": [node, node]},
            {"id": "missing", "name": "Example lab", "quorum": null, "nodes": [invalid_node]},
        ]);
        doc["sensors"] = json!([
            {"id": "temp", "name": "Outdoor", "value": -7.25, "unit": "°C", "ignore": "unprojected"},
            {"id": "bad", "name": "Outdoor", "value": "0", "unit": "°C"}
        ]);
        doc["stats"] = json!({
            "queued": 0, "backupAt": MAX_DATE, "backupOk": MAX_SAFE_INTEGER, "backupFailed": -1,
            "running": 1.5, "blockedPercent": 100, "temperatureC": -100, "downloadBps": 0.25,
            "latencyMs": -0.5, "uploadMbps": 0, "downloadMbps": 2.5, "ignore": "unprojected",
        });
        doc["history"] = json!({
            "clients": [2, 0], "streams": [0, -1], "plays": [1], "lights": vec![0; 121],
            "downloadMbps": vec![0; 120], "ignore": [0, 1],
        });
        let feed = project(&doc);
        assert_eq!(feed["clusters"].as_array().unwrap().len(), 1);
        assert_eq!(feed["clusters"][0]["nodes"][0]["vms"], Value::Null);
        assert_eq!(feed["clusters"][0]["nodes"][0]["containers"], 0);
        assert_eq!(
            feed["sensors"],
            json!([{"id": "temp", "name": "Outdoor", "value": -7.25, "unit": "°C"}])
        );
        assert_eq!(
            feed["stats"],
            json!({
                "queued": 0, "backupAt": MAX_DATE, "backupOk": MAX_SAFE_INTEGER, "blockedPercent": 100,
                "temperatureC": -100, "downloadBps": 0.25, "uploadMbps": 0, "downloadMbps": 2.5
            })
        );
        assert_eq!(
            feed["history"],
            json!({"clients": [2, 0], "downloadMbps": vec![0; 120]})
        );
        assert!(!feed.to_string().contains("unprojected"));
        for invalid in [json!(MAX_DATE + 1), json!(-1), json!(0.5)] {
            doc["stats"]["backupAt"] = invalid;
            assert!(project(&doc)["stats"].get("backupAt").is_none());
        }
    }

    #[test]
    fn monitor_aliases_observations_and_closed_diagnostics_are_independent() {
        let mut legacy = monitor("legacy");
        let mut individual = monitor("individual");
        individual["group"] = json!(false);
        let mut grouped = monitor("grouped");
        grouped["group"] = json!(true);
        let mut malformed = monitor("malformed");
        malformed["group"] = Value::Null;
        let mut expired = monitor("expired");
        expired["group"] = json!(false);
        expired["observedAt"] = json!(NOW - MAX_SNAPSHOT_AGE - 1);
        expired["modelAlias"] = json!("plex");
        let mut extra = monitor("extra");
        extra["group"] = json!(false);
        extra["diagnostic"]["detail"] = json!("unprojected");
        let mut up = monitor("up");
        up["group"] = json!(false);
        up["state"] = json!("up");
        let mut doc = sample(NOW);
        doc["monitors"] = json!([legacy, individual, grouped, malformed, expired, extra, up]);
        let feed = project(&doc);
        let rows = rows(&feed["monitors"]);
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[0]["modelAlias"], "Plex");
        assert_eq!(rows[0]["observedAt"], NOW - MAX_SNAPSHOT_AGE);
        assert_eq!(
            rows[1]["diagnostic"],
            json!({"kind": "http_status", "status": 503})
        );
        assert!(rows[2].get("modelAlias").is_none());
        assert!(rows[2].get("observedAt").is_none());
        assert!(rows[3].get("modelAlias").is_none());
        assert!(rows[3].get("observedAt").is_none());
        assert!(
            rows.iter()
                .enumerate()
                .all(|(i, m)| i == 1 || m.get("diagnostic").is_none())
        );
        assert!(
            rows.iter()
                .all(|m| m.get("url").is_none() && m["day"].get("extra").is_none())
        );
        for (i, kind) in ["timeout", "dns", "tls", "refused"].into_iter().enumerate() {
            legacy["id"] = json!(format!("m{i}"));
            legacy["group"] = json!(false);
            legacy["diagnostic"] = json!({"kind": kind});
            doc["monitors"] = json!([legacy]);
            assert_eq!(
                project(&doc)["monitors"][0]["diagnostic"],
                legacy["diagnostic"]
            );
        }
    }

    #[test]
    fn disks_deduplicate_by_effective_id_and_keep_first_valid_entry() {
        let mut doc = sample(NOW);
        let legacy = json!({"name": "Data", "free": 0, "total": 20});
        doc["disks"] = json!([legacy]);
        let feed = project(&doc);
        let id = feed["disks"][0]["id"].as_str().unwrap();
        assert_eq!(id, "vol-cec3a9b89b2e391393d0f68e");
        doc["disks"] = json!([
            {"id": "local", "name": "Data", "free": 0, "total": 20},
            {"id": "bad/id", "name": "Data", "free": 0, "total": 20},
            {"id": null, "name": "Data", "free": 0, "total": 20},
            {"id": id, "name": "Other", "free": 1, "total": 20},
            legacy,
            {"id": "second", "name": "Other", "free": 0, "total": 20}
        ]);
        let disks = project(&doc)["disks"].clone();
        assert_eq!(
            disks,
            json!([
                {"id": id, "name": "Other", "free": 1, "total": 20},
                {"id": "second", "name": "Other", "free": 0, "total": 20},
            ])
        );
        doc["disks"] = (0..65)
            .map(|i| json!({"name": format!("Volume {i}"), "free": 0, "total": 1}))
            .collect();
        assert_eq!(rows(&project(&doc)["disks"]).len(), 64);
    }

    #[test]
    fn inventory_requires_a_fresh_complete_sample_with_no_discarded_samples() {
        let mut doc = sample(NOW);
        let m = monitor("m1");
        doc["monitors"] = json!([m]);
        doc["monitorInventory"] = json!({"complete": true, "ids": ["m1", "paused"]});
        assert_eq!(
            monitor_inventory(&doc, &project(&doc)),
            Some(HashSet::from(["m1".to_owned(), "paused".to_owned()]))
        );
        for broken in [
            json!({"complete": false, "ids": ["m1"]}),
            json!({"complete": true, "ids": ["m1", "m1"]}),
            json!({"complete": true, "ids": ["m1", null]}),
            json!({"complete": true, "ids": ["paused"]}),
            json!({"complete": true, "ids": (0..1025).map(|i| format!("m{i}")).collect::<Vec<_>>()}),
        ] {
            doc["monitorInventory"] = broken;
            assert_eq!(monitor_inventory(&doc, &project(&doc)), None);
        }
        doc["monitorInventory"] = json!({"complete": true, "ids": ["m1"]});
        for broken in [Value::Null, json!([{}]), json!([m, m])] {
            doc["monitors"] = broken;
            assert_eq!(monitor_inventory(&doc, &project(&doc)), None);
        }
        doc["monitors"] = (0..129).map(|i| monitor(&format!("m{i}"))).collect();
        doc["monitorInventory"]["ids"] = (0..129).map(|i| format!("m{i}")).collect();
        let capped = project(&doc);
        assert_eq!(rows(&capped["monitors"]).len(), 128);
        assert_eq!(monitor_inventory(&doc, &capped), None);
        doc["monitors"] = json!([]);
        doc["monitorInventory"]["ids"] = json!([]);
        assert_eq!(
            monitor_inventory(&doc, &project(&doc)),
            Some(HashSet::new())
        );
        doc["at"] = json!(NOW - MAX_SNAPSHOT_AGE - 1);
        assert_eq!(monitor_inventory(&doc, &project(&doc)), None);
    }

    #[test]
    fn private_json_distinguishes_absence_from_unusable_files_and_accepts_exact_limit() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("input.json");
        assert_eq!(read_json(&path, 4), Ok(None));
        fs::write(&path, "null").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(read_json(&path, 4), Ok(Some(Value::Null)));
        assert_eq!(read_json(&path, 3), Err(()));

        let link = dir.path().join("link.json");
        fs::hard_link(&path, &link).unwrap();
        assert_eq!(read_json(&path, 4), Err(()));
        fs::remove_file(&link).unwrap();
        symlink(&path, &link).unwrap();
        assert_eq!(read_json(&link, 4), Err(()));
        assert_eq!(read_json(dir.path(), 4), Err(()));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        assert_eq!(read_json(&path, 4), Err(()));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&path, "{").unwrap();
        assert_eq!(read_json(&path, 4), Err(()));
        fs::write(&path, b"\"\xff\"").unwrap();
        assert_eq!(read_json(&path, 4), Ok(Some(json!("�"))));
    }

    #[test]
    fn reviewed_aliases_reload_and_fail_as_a_whole() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("hermes-aliases.json");
        let good = json!({"version": 1, "monitors": ["Trädgård (Ljus)", "A", "灯".repeat(48)], "volumes": ["media-1"]});
        let save = |doc: &Value| {
            fs::write(&path, doc.to_string()).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        };
        let builtin = reviewed_names(dir.path());
        assert!(builtin.0.contains("Plex"));
        assert!(builtin.1.is_empty());
        save(&good);
        let (monitors, volumes) = reviewed_names(dir.path());
        assert!(monitors.contains("Trädgård (Ljus)"));
        assert!(monitors.contains(&"灯".repeat(48)));
        assert_eq!(volumes, HashSet::from(["media-1".to_string()]));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(reviewed_names(dir.path()), builtin);
        for bad in [
            json!({"version": 1, "monitors": ["Trädgård (Ljus)", "node.example.test"], "volumes": ["media-1"]}),
            json!({"version": 1, "monitors": ["a".repeat(49)], "volumes": []}),
            json!({"version": 1, "monitors": ["A\n"], "volumes": []}),
            json!({"version": 1, "monitors": vec!["A"; 65], "volumes": []}),
            json!({"version": 1, "monitors": [], "volumes": ["a b"]}),
            json!({"version": 1, "monitors": [], "volumes": [], "extra": true}),
        ] {
            save(&bad);
            assert_eq!(reviewed_names(dir.path()), builtin);
        }
    }

    #[test]
    fn snapshot_identity_detects_replacement_mutation_and_links() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("discovery.json");
        let original = read(dir.path());
        assert_eq!(original.feed["state"], "missing");
        assert!(!original.is_current(dir.path()));
        let mut bytes = sample(now_ms()).to_string().into_bytes();
        bytes.resize(DISCOVERY_LIMIT, b' ');
        fs::write(&path, &bytes).unwrap();
        let original = read(dir.path());
        assert_eq!(original.feed["state"], "fresh");
        assert!(original.is_current(dir.path()));

        let replacement = dir.path().join("next");
        fs::write(&replacement, &bytes).unwrap();
        fs::rename(&replacement, &path).unwrap();
        assert!(!original.is_current(dir.path()));
        let current = read(dir.path());
        assert!(current.is_current(dir.path()));
        bytes.push(b' ');
        fs::write(&path, &bytes).unwrap();
        assert!(!current.is_current(dir.path()));
        assert_eq!(read(dir.path()).feed["state"], "invalid");
        fs::rename(&path, &replacement).unwrap();
        symlink(&replacement, &path).unwrap();
        assert_eq!(read(dir.path()).feed["state"], "invalid");
        assert!(!current.is_current(dir.path()));
    }
}
