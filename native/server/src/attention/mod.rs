use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::sync::LazyLock;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::Builder;
use uuid::Uuid;

use crate::discovery::{self, Snapshot, fresh_snapshot, read_json, reviewed_names};
use crate::now_ms;

mod checks;
#[cfg(test)]
mod tests;

use checks::{available, catalogue, check, saved_key};

const WATCHLIST: &str = "attention-watchlist.json";
const SPOOL: &str = "attention-hermes";
const MAX_CHECKS: usize = 24;
const MAX_MESSAGE_BYTES: usize = 600;
const RUN_EXPIRY: u64 = 10 * 60_000;
const INVALID_WATCHLIST: (u16, &str) = (400, "Invalid watchlist.");
const UNREADABLE_WATCHLIST: (u16, &str) = (503, "Unable to read watchlist.");
const INTERNAL_ERROR: (u16, &str) = (500, "Internal error.");
const CONTEXT_CHANGED: (u16, &str) = (
    412,
    "Alert context changed. Refresh the preview before sending again.",
);
const NOT_CONNECTED: (u16, &str) = (503, "Hermes is not connected.");

type Reply = (u16, Value, Option<String>);
type Response = Result<Reply, (u16, &'static str)>;
type ContextMac = Hmac<Sha256>;

fn safe_integer(value: &Value) -> Option<u64> {
    let n = value.as_f64()?;
    ((0.0..=9_007_199_254_740_991.0).contains(&n) && n.fract() == 0.0).then_some(n as u64)
}

fn epoch(value: &Value) -> Option<u64> {
    safe_integer(value).filter(|&n| n > 0 && n < 8_640_000_000_000_000)
}

fn is_key(key: &str) -> bool {
    if key == "backup" {
        return true;
    }
    let Some(id) = key
        .strip_prefix("monitor:")
        .or_else(|| key.strip_prefix("disk:"))
    else {
        return false;
    };
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn is_uuid(value: &Value) -> bool {
    let Some(s) = value.as_str() else {
        return false;
    };
    s.len() == 36
        && Uuid::try_parse(s).is_ok_and(|id| {
            id.get_version_num() == 4
                && id.get_variant() == uuid::Variant::RFC4122
                && id.hyphenated().encode_lower(&mut Uuid::encode_buffer()) == s
        })
}

fn js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000d}' | '\u{0020}' | '\u{00a0}' | '\u{1680}' |
        '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' |
        '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

fn ascii_control(b: u8) -> bool {
    b <= 0x1f || b == 0x7f
}

fn valid_label(label: &str) -> bool {
    !label.trim_matches(js_whitespace).is_empty()
        && label.encode_utf16().count() <= 64
        && !label.bytes().any(ascii_control)
}

fn valid_selection<'a>(mut keys: impl ExactSizeIterator<Item = &'a Value>) -> bool {
    let mut seen = HashSet::new();
    keys.len() <= MAX_CHECKS
        && keys.all(|key| {
            key.as_str()
                .is_some_and(|key| is_key(key) && seen.insert(key))
        })
}

fn valid_message(message: &str) -> bool {
    static UNSAFE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[\x00-\x08\x0b-\x1f\x7f-\x9f\u{2028}\u{2029}]|[\p{Cf}&&[^\u{200c}\u{200d}]]")
            .expect("valid unsafe-character pattern")
    });
    // Hermes can expand built-in references before a model turn.
    static DIRECTIVE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"@(?:(?:file|folder|git|url):|(?:diff|staged)(?-u:\b))")
            .expect("valid Hermes directive pattern")
    });
    message.len() <= MAX_MESSAGE_BYTES
        && message
            .chars()
            .any(|c| !js_whitespace(c) && !matches!(c, '\u{200c}' | '\u{200d}'))
        && !UNSAFE.is_match(message)
        && !message.trim_start_matches(js_whitespace).starts_with('/')
        && !DIRECTIVE.is_match(message)
}

fn watch_tag(keys: &[&str]) -> String {
    let bytes = serde_json::to_vec(keys).expect("selection serializes");
    format!("\"{}\"", crate::hex::lower(Sha256::digest(bytes)))
}

fn context_mac(secret: &[u8; 32], key: &str, context: &str) -> ContextMac {
    let mut mac = ContextMac::new_from_slice(secret).expect("valid HMAC key");
    mac.update(&serde_json::to_vec(&[key, context]).expect("preview serializes"));
    mac
}

fn context_tag(secret: &[u8; 32], key: &str, context: &str) -> String {
    URL_SAFE_NO_PAD.encode(context_mac(secret, key, context).finalize().into_bytes())
}

fn matches_tag(tag: &Value, secret: &[u8; 32], key: &str, context: &str) -> bool {
    let Some(tag) = tag.as_str().filter(|tag| tag.len() == 43) else {
        return false;
    };
    URL_SAFE_NO_PAD.decode(tag).is_ok_and(|bytes| {
        context_mac(secret, key, context)
            .verify_slice(&bytes)
            .is_ok()
    })
}

fn open_directory(dir: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
}

fn write_json(
    dir: &Path,
    name: &str,
    value: &Value,
    can_publish: impl FnOnce() -> bool,
) -> io::Result<bool> {
    let mut temp = Builder::new().prefix(".attention-").tempfile_in(dir)?;
    serde_json::to_writer(&mut temp, value)?;
    temp.write_all(b"\n")?;
    temp.as_file().sync_all()?;
    let temp = temp.into_temp_path();

    let parent = open_directory(dir)?;
    if !can_publish() {
        return Ok(false);
    }
    temp.persist(dir.join(name)).map_err(|error| error.error)?;
    parent.sync_all()?;
    Ok(true)
}

fn sync_watchlist(dir: &Path, snapshot: &Snapshot) -> Result<Vec<Value>, (u16, &'static str)> {
    let Some(data) = read_json(&dir.join(WATCHLIST), 16_384).map_err(|()| UNREADABLE_WATCHLIST)?
    else {
        return Ok(Vec::new());
    };
    let Some(items) = data["items"].as_array().filter(|items| {
        safe_integer(&data["version"]) == Some(1)
            && valid_selection(items.iter().map(|item| &item["key"]))
            && items
                .iter()
                .all(|item| item["label"].as_str().is_some_and(valid_label))
    }) else {
        return Err(UNREADABLE_WATCHLIST);
    };
    if let Some(inventory) = &snapshot.inventory {
        let kept: Vec<_> = items
            .iter()
            .filter(|item| {
                saved_key(item)
                    .strip_prefix("monitor:")
                    .is_none_or(|id| inventory.contains(id))
            })
            .collect();
        if kept.len() != items.len()
            && write_json(
                dir,
                WATCHLIST,
                &json!({"version": 1, "items": kept}),
                || snapshot_is_fresh(&snapshot.feed, now_ms()) && snapshot.is_current(dir),
            )
            .map_err(|_| INTERNAL_ERROR)?
        {
            return Ok(kept.into_iter().cloned().collect());
        }
    }
    Ok(items.clone())
}

fn snapshot_is_fresh(feed: &Value, now: u64) -> bool {
    safe_integer(&feed["at"]).is_some_and(|at| fresh_snapshot(at, now))
}

#[derive(Default)]
struct Worker {
    generation: Option<String>,
    queued_at: Option<u64>,
    job: Option<Value>,
}

fn spool(dir: &Path, now: u64) -> Worker {
    let dir = dir.join(SPOOL);
    if !fs::symlink_metadata(&dir).is_ok_and(|st| {
        // SAFETY: getuid takes no arguments and returns the UID used by Node's getuid.
        st.is_dir() && st.uid() == unsafe { libc::getuid() } && st.mode() & 0o777 == 0o700
    }) {
        return Worker::default();
    }
    let generation = read_json(&dir.join("heartbeat.json"), 256)
        .ok()
        .flatten()
        .filter(|doc| {
            safe_integer(&doc["version"]) == Some(1)
                && is_uuid(&doc["generation"])
                && epoch(&doc["at"])
                    .is_some_and(|at| at <= now + 30_000 && now.saturating_sub(at) < 150_000)
        })
        .and_then(|doc| doc["generation"].as_str().map(str::to_owned));

    let event = match read_json(&dir.join("request.json"), 4096) {
        Ok(Some(event)) => event,
        Ok(None) => {
            return Worker {
                generation,
                ..Worker::default()
            };
        }
        Err(()) => return Worker::default(),
    };
    // Older requests remain readable so existing receipts survive a backend switch.
    let v2 = safe_integer(&event["version"]) == Some(2)
        && event.as_object().is_some_and(|doc| doc.len() == 6)
        && event["message"].as_str().is_some_and(valid_message);
    if !(v2 || safe_integer(&event["version"]) == Some(1))
        || !is_uuid(&event["id"])
        || !is_uuid(&event["generation"])
        || !event["key"].as_str().is_some_and(is_key)
    {
        return Worker::default();
    }
    let Some(queued_at) = epoch(&event["queuedAt"]).filter(|&at| at <= now + 30_000) else {
        return Worker::default();
    };
    let mut job = json!({"id": event["id"], "key": event["key"], "state": "queued"});
    if v2 {
        job["queuedAt"] = json!(queued_at);
    }
    if let Ok(Some(result)) = read_json(&dir.join("result.json"), 32_768)
        && safe_integer(&result["version"]) == Some(1)
        && result["id"] == job["id"]
    {
        match result["state"].as_str() {
            Some("failed") => job["state"] = json!("failed"),
            Some("completed") => {
                if let Some(answer) = result["answer"].as_str().filter(|s| {
                    !s.trim_matches(js_whitespace).is_empty()
                        && s.chars().count() <= 500
                        && !s.bytes().any(ascii_control)
                }) {
                    job["state"] = json!("completed");
                    job["answer"] = json!(answer);
                }
            }
            _ => {}
        }
    }
    if job["state"] == "queued" && now.saturating_sub(queued_at) >= RUN_EXPIRY {
        job["state"] = json!("failed");
    }
    Worker {
        generation,
        queued_at: Some(queued_at),
        job: Some(job),
    }
}

fn view(dir: &Path, feed: &Value, items: &[Value], cards: &Value, secret: &[u8; 32]) -> Reply {
    let worker = spool(dir, now_ms());
    let (_, volumes) = reviewed_names(dir);
    let current = catalogue(feed);
    let now = now_ms();
    let mut checks: Vec<_> = items
        .iter()
        .map(|item| {
            check(
                item,
                current.iter().find(|row| row.key == saved_key(item)),
                feed,
                cards,
                &volumes,
                now,
            )
        })
        .collect();
    checks.sort_by_key(|check| check.state);
    let checks: Vec<_> = checks
        .into_iter()
        .map(|mut check| {
            check.view["contextTag"] = json!(context_tag(
                secret,
                check.view["key"].as_str().expect("check key"),
                &check.context,
            ));
            check.view
        })
        .collect();
    let selected: Vec<_> = items.iter().map(saved_key).collect();
    (
        200,
        json!({
            "snapshotAt": feed["at"],
            "selected": selected,
            "available": available(feed, &current, items),
            "checks": checks,
            "maxChecks": MAX_CHECKS,
            // Only an operator creates the spool, so its absence means the handoff was never set up.
            "agentConfigured": fs::symlink_metadata(dir.join(SPOOL)).is_ok(),
            "agentAvailable": worker.generation.is_some(),
            "job": worker.job,
        }),
        Some(watch_tag(&selected)),
    )
}

fn put(
    dir: &Path,
    body: &Value,
    if_match: Option<&str>,
    cards: &Value,
    secret: &[u8; 32],
) -> Response {
    let keys = body["selected"].as_array().ok_or(INVALID_WATCHLIST)?;
    if keys.len() > MAX_CHECKS {
        return Err((
            400,
            "Select up to 24 checks. Deselect a check to add another.",
        ));
    }
    if !body.as_object().is_some_and(|body| body.len() == 1) || !valid_selection(keys.iter()) {
        return Err(INVALID_WATCHLIST);
    }
    let tag = if_match.ok_or((428, "Reload Lumo before saving the watchlist."))?;
    let snapshot = discovery::read(dir);
    let prior = sync_watchlist(dir, &snapshot)?;
    let previous: Vec<_> = prior.iter().map(saved_key).collect();
    if tag != watch_tag(&previous) {
        return Err((
            412,
            "The saved watchlist changed. Reload the saved selection before saving again.",
        ));
    }
    let current = catalogue(&snapshot.feed);
    let known = available(&snapshot.feed, &current, &prior);
    let mut items = Vec::with_capacity(keys.len());
    for key in keys {
        let row = known
            .iter()
            .find(|row| &row["key"] == key)
            .ok_or((400, "Select checks from the current catalogue."))?;
        items.push(json!({"key": key, "label": row["label"]}));
    }
    write_json(
        dir,
        WATCHLIST,
        &json!({"version": 1, "items": items}),
        || true,
    )
    .map_err(|_| INTERNAL_ERROR)?;
    Ok(view(dir, &snapshot.feed, &items, cards, secret))
}

fn hermes(
    dir: &Path,
    body: &Value,
    cards: &Value,
    secret: &[u8; 32],
    clock: impl Fn() -> u64,
) -> Response {
    let key = body["key"]
        .as_str()
        .filter(|key| is_key(key))
        .ok_or((400, "Select one check."))?;
    let message = body["message"]
        .as_str()
        .filter(|message| valid_message(message))
        .ok_or((
            400,
            "Enter 1–600 UTF-8 bytes of plain text without Hermes directives or unsafe controls.",
        ))?;
    if body.as_object().is_some_and(|fields| {
        fields
            .keys()
            .any(|field| !matches!(field.as_str(), "key" | "message" | "context" | "contextTag"))
    }) {
        return Err((400, "Unexpected question fields."));
    }

    let snapshot = discovery::read(dir);
    let items = sync_watchlist(dir, &snapshot)?;
    let item = items
        .iter()
        .find(|item| saved_key(item) == key)
        .ok_or((404, "Check not in the watchlist."))?;
    let feed = &snapshot.feed;
    if feed["state"] != "fresh" || !snapshot.is_current(dir) {
        return Err(CONTEXT_CHANGED);
    }
    let current = catalogue(feed);
    let actual = current.iter().find(|item| item.key == key);
    let (_, volumes) = reviewed_names(dir);
    let preview_at = |time| check(item, actual, feed, cards, &volumes, time).context;
    let now = clock();
    if !snapshot_is_fresh(feed, now) {
        return Err(CONTEXT_CHANGED);
    }
    let preview = preview_at(now);
    if body["context"] != preview || !matches_tag(&body["contextTag"], secret, key, &preview) {
        return Err(CONTEXT_CHANGED);
    }
    let framed = format!("{preview}\n\nQuestion:\n{message}");
    if !valid_message(&framed) {
        return Err((
            400,
            "The context and question together must fit in 600 UTF-8 bytes. Shorten the question.",
        ));
    }
    let worker = spool(dir, now);
    let generation = worker.generation.ok_or(NOT_CONNECTED)?;
    if worker.job.is_some_and(|job| job["state"] == "queued") {
        return Err((409, "A request is already in progress."));
    }
    if worker
        .queued_at
        .is_some_and(|at| now.saturating_sub(at) < 30_000)
    {
        return Err((429, "Wait before sending another check."));
    }
    let id = Uuid::new_v4().to_string();
    let event = json!({
        "version": 2, "id": id, "generation": generation, "key": key,
        "message": framed, "queuedAt": now,
    });
    let published = write_json(&dir.join(SPOOL), "request.json", &event, || {
        // The prepared file is durable. Recheck the reviewed data immediately before rename.
        let publish_at = clock();
        snapshot_is_fresh(feed, publish_at)
            && preview_at(publish_at) == preview
            && snapshot.is_current(dir)
    })
    .map_err(|_| INTERNAL_ERROR)?;
    if !published {
        return Err(CONTEXT_CHANGED);
    }
    Ok((
        202,
        json!({"job": {"id": id, "key": key, "state": "queued", "queuedAt": now}}),
        None,
    ))
}

/// The caller checks the administrator role and serializes Watchlist and Hermes access.
pub fn handle(
    dir: &Path,
    action: &str,
    body: &Value,
    if_match: Option<&str>,
    cards: &Value,
    secret: &[u8; 32],
) -> Response {
    match action {
        "get" => {
            let snapshot = discovery::read(dir);
            let items = sync_watchlist(dir, &snapshot)?;
            Ok(view(dir, &snapshot.feed, &items, cards, secret))
        }
        "put" => put(dir, body, if_match, cards, secret),
        "hermes" => hermes(dir, body, cards, secret, now_ms),
        _ => Err((404, "Not found.")),
    }
}
