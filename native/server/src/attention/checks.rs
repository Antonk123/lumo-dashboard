use std::collections::HashSet;

use chrono::{DateTime, SecondsFormat};
use serde::Serialize;
use serde_json::{Value, json};

use crate::discovery::fresh_observation;

use super::{epoch, is_key, safe_integer, snapshot_is_fresh, valid_label};

const BACKUP_LABEL: &str = "Backup jobs";

#[derive(Clone, Copy)]
enum Reading<'a> {
    Monitor(&'a Value),
    Disk(&'a Value),
    Backup,
}

pub(super) struct Entry<'a> {
    pub key: String,
    label: &'a str,
    reading: Reading<'a>,
}

impl Entry<'_> {
    fn is_group(&self) -> bool {
        matches!(self.reading, Reading::Monitor(row) if row["group"] == true)
    }
}

pub(super) fn saved_key(item: &Value) -> &str {
    item["key"].as_str().expect("validated saved key")
}

fn source_for(key: &str) -> &'static str {
    if key == "backup" {
        "Proxmox Backup Server"
    } else if key.starts_with("monitor:") {
        "Uptime Kuma"
    } else {
        "Storage collector"
    }
}

fn metadata(key: &str, label: &str) -> Value {
    json!({"key": key, "label": label, "source": source_for(key)})
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

pub(super) fn catalogue(feed: &Value) -> Vec<Entry<'_>> {
    let mut current = Vec::new();
    for (field, prefix) in [("monitors", "monitor"), ("disks", "disk")] {
        for row in rows(&feed[field]) {
            if let (Some(id), Some(label)) = (row["id"].as_str(), row["name"].as_str()) {
                let key = format!("{prefix}:{id}");
                if is_key(&key) && valid_label(label) {
                    let reading = if field == "monitors" {
                        Reading::Monitor(row)
                    } else {
                        Reading::Disk(row)
                    };
                    current.push(Entry {
                        key,
                        label,
                        reading,
                    });
                }
            }
        }
    }
    let stats = &feed["stats"];
    if safe_integer(&stats["backupOk"]).is_some() && safe_integer(&stats["backupFailed"]).is_some()
    {
        current.push(Entry {
            key: "backup".into(),
            label: BACKUP_LABEL,
            reading: Reading::Backup,
        });
    }
    current
}

pub(super) fn available(feed: &Value, current: &[Entry<'_>], items: &[Value]) -> Vec<Value> {
    let mut known: Vec<_> = current
        .iter()
        .filter(|row| !row.is_group())
        .map(|row| metadata(&row.key, row.label))
        .collect();
    for item in items {
        let key = saved_key(item);
        match current.iter().find(|row| row.key == key) {
            Some(row) if row.is_group() => {
                let mut retained = metadata(key, row.label);
                retained["retainOnly"] = json!(true);
                known.push(retained);
            }
            Some(_) => {}
            None => {
                let label = item["label"].as_str().expect("validated saved label");
                let mut missing = metadata(key, label);
                if feed["state"] == "fresh" {
                    missing["missing"] = json!(true);
                }
                known.push(missing);
            }
        }
    }
    known
}

fn source_url<'a>(feed: &'a Value, source: &str) -> &'a Value {
    let source = source.to_lowercase();
    let mut matches = rows(&feed["apps"]).filter(|app| {
        app["name"]
            .as_str()
            .is_some_and(|name| name.to_lowercase() == source)
    });
    let candidate = matches.next();
    if matches.next().is_some() {
        &Value::Null
    } else {
        candidate.map_or(&Value::Null, |app| &app["url"])
    }
}

fn share_label<'a>(key: &str, actual: Option<&Entry<'a>>, volumes: &HashSet<String>) -> &'a str {
    if key == "backup" {
        BACKUP_LABEL
    } else if key.starts_with("monitor:") {
        match actual.map(|row| row.reading) {
            Some(Reading::Monitor(row)) => row["modelAlias"].as_str().unwrap_or("Kuma monitor"),
            _ => "Kuma monitor",
        }
    } else if let Some(Reading::Disk(row)) = actual.map(|row| row.reading)
        && row["id"] == row["name"]
        && let Some(name) = row["name"].as_str().filter(|name| volumes.contains(*name))
    {
        name
    } else {
        "Storage volume"
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum State {
    Down,
    Warning,
    Stale,
    Unknown,
    Ok,
}

impl State {
    fn text(self, key: &str) -> &'static str {
        match self {
            Self::Down => "Down",
            Self::Warning => "Warning",
            Self::Stale => "Stale",
            Self::Unknown => "Unknown",
            Self::Ok if key.starts_with("monitor:") => "Up",
            Self::Ok => "OK",
        }
    }
}

fn diagnostic_text(diagnostic: Option<&Value>) -> String {
    let diagnostic = diagnostic.unwrap_or(&Value::Null);
    match diagnostic["kind"].as_str() {
        Some("http_status") => format!("HTTP {}", diagnostic["status"]),
        Some("timeout") => "Timeout".into(),
        Some("dns") => "DNS error".into(),
        Some("tls") => "TLS error".into(),
        Some("refused") => "Connection refused".into(),
        _ => "No error code supplied".into(),
    }
}

fn storage_warning(cards: &Value, id: &Value) -> f64 {
    rows(cards)
        .find(|card| {
            card["type"] == "storage" && rows(&card["drives"]).any(|drive| drive["id"] == *id)
        })
        .and_then(|card| card["threshold"].as_f64())
        .unwrap_or(15.0)
}

pub(super) fn storage_space(free: f64, total: f64, limit: f64) -> (f64, bool, String) {
    let percent = 100.0 * free / total;
    let low = percent < limit;
    // toFixed rounds the actual binary float, with ties rounded up for positive inputs.
    let cents = (percent * 100.0).floor();
    let round_up = percent.mul_add(100.0, -(cents + 0.5)) >= 0.0;
    let rounded = (cents + f64::from(round_up)) / 100.0;
    let display = if percent > 0.0 && rounded == 0.0 {
        "<0.01%".into()
    } else if low && rounded == limit {
        format!("<{limit}%")
    } else {
        format!("{rounded}%")
    };
    (percent, low, display)
}

pub(super) struct Check {
    pub state: State,
    pub view: Value,
    pub context: String,
}

pub(super) fn check(
    item: &Value,
    actual: Option<&Entry<'_>>,
    feed: &Value,
    cards: &Value,
    volumes: &HashSet<String>,
    now: u64,
) -> Check {
    let key = saved_key(item);
    let label = actual.map_or_else(
        || item["label"].as_str().expect("validated saved label"),
        |row| row.label,
    );
    let source = source_for(key);
    let model_label = share_label(key, actual, volumes);
    let at = &feed["at"];
    let with_status = |state: State,
                       summary: &str,
                       at: &Value,
                       details: Option<&str>,
                       observed_at: Option<u64>,
                       diagnostic: Option<&Value>| {
        let mut view = json!({
            "key": key, "label": label, "source": source, "state": state,
            "summary": summary, "at": at, "url": source_url(feed, source),
        });
        let mut context = format!(
            "Alert: {model_label}\nSource: {source}\nState: {}",
            state.text(key)
        );
        if state == State::Down {
            context.push_str(&format!("\nError: {}", diagnostic_text(diagnostic)));
        }
        if let Some(details) = details {
            context.push('\n');
            context.push_str(details);
        }
        if let Some(observed_at) = observed_at {
            view["observedAt"] = json!(observed_at);
        }
        if let Some(diagnostic) = diagnostic {
            view["diagnostic"] = diagnostic.clone();
        }
        let timestamp = observed_at.map(|time| ("Observed at", time)).or_else(|| {
            epoch(at).filter(|time| *time <= now).map(|time| {
                (
                    if state == State::Stale {
                        "Last snapshot at"
                    } else {
                        "Snapshot at"
                    },
                    time,
                )
            })
        });
        if let Some((prefix, time)) = timestamp
            && let Some(date) = DateTime::from_timestamp_millis(time as i64)
        {
            context.push_str(&format!(
                "\n{prefix}: {}",
                date.to_rfc3339_opts(SecondsFormat::Millis, true)
            ));
        }
        view["shareContext"] = json!(context);
        Check {
            state,
            view,
            context,
        }
    };

    if feed["state"] == "stale" || (feed["state"] == "fresh" && !snapshot_is_fresh(feed, now)) {
        return with_status(
            State::Stale,
            "No fresh discovery snapshot",
            at,
            None,
            None,
            None,
        );
    }
    match actual.map(|row| row.reading) {
        None => with_status(
            State::Unknown,
            "No reading in the current snapshot",
            &Value::Null,
            None,
            None,
            None,
        ),
        Some(Reading::Monitor(mon)) if mon["group"] == true => with_status(
            State::Unknown,
            "Kuma group is not an individual check",
            &Value::Null,
            None,
            None,
            None,
        ),
        Some(Reading::Monitor(mon)) => {
            let observed = safe_integer(&mon["observedAt"]).filter(|&time| {
                safe_integer(at).is_some_and(|at| fresh_observation(time, at, now))
            });
            match mon["state"].as_str() {
                Some("down") => {
                    let diagnostic = (mon["group"] == false && observed.is_some())
                        .then(|| mon.get("diagnostic"))
                        .flatten();
                    with_status(
                        State::Down,
                        "Monitor reports down",
                        at,
                        None,
                        observed,
                        diagnostic,
                    )
                }
                Some("up") => {
                    with_status(State::Ok, "Monitor reports up", at, None, observed, None)
                }
                _ => with_status(
                    State::Unknown,
                    "Monitor state is unconfirmed",
                    at,
                    None,
                    observed,
                    None,
                ),
            }
        }
        Some(Reading::Disk(disk)) => {
            let limit = storage_warning(cards, &disk["id"]);
            let free = disk["free"].as_f64().expect("validated disk free space");
            let total = disk["total"].as_f64().expect("validated disk total space");
            let (_, low, display) = storage_space(free, total, limit);
            let state = if low { State::Warning } else { State::Ok };
            let summary = format!("{display} free · warns below {limit}%");
            let details = format!("Storage: {display} free; warns below {limit}%");
            with_status(state, &summary, at, Some(&details), None, None)
        }
        Some(Reading::Backup) => {
            let ok = safe_integer(&feed["stats"]["backupOk"]).expect("validated backup count");
            let failed =
                safe_integer(&feed["stats"]["backupFailed"]).expect("validated backup count");
            if failed > 0 {
                let jobs = if failed == 1 { "job" } else { "jobs" };
                let failures = format!("{failed} backup {jobs} failed in the last 24h");
                let details = format!("Backups: {failures}");
                with_status(State::Warning, &failures, at, Some(&details), None, None)
            } else if ok > 0 {
                let jobs = if ok == 1 { "job" } else { "jobs" };
                let successes = format!("{ok} successful backup {jobs} in the last 24h");
                let summary = format!("{successes} · no failures reported");
                let details = format!("Backups: {successes}; no failures reported");
                with_status(State::Ok, &summary, at, Some(&details), None, None)
            } else {
                with_status(
                    State::Unknown,
                    "No completed backup jobs reported",
                    &Value::Null,
                    None,
                    None,
                    None,
                )
            }
        }
    }
}
