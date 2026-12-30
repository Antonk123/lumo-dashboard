use crate::*;
use maud::{Markup, html};
use std::collections::HashSet;

mod insights;

pub(super) const PAGE_CAPACITY: usize = 6;

#[derive(Default)]
pub struct State {
    page: usize,
    detail: Option<Detail>,
    // Per card and session only: preserve the rollback-compatible dashboard format.
    resolvers: std::collections::HashMap<String, String>,
}

impl State {
    pub(super) fn reset_view(&mut self) {
        self.page = 0;
        self.detail = None;
    }
}

// Browser delegation uses data-deck-swipe for touch gestures. A data-deck-modal
// dialog is opened modally, and its cancel or backdrop click sends deck-close.
enum Detail {
    Metric(String),
    Drive {
        card: String,
        drive: String,
    },
    Cluster {
        card: String,
        cluster: String,
        node: Option<String>,
    },
}

struct Availability<'a> {
    selected: Vec<&'a Value>,
    missing: usize,
    up: f64,
    down: f64,
    bars: String,
    percent: Option<f64>,
}

fn availability<'a>(card: &Value, monitors: &'a [Value]) -> Availability<'a> {
    let ids = card["monitors"].as_array();
    let selected: Vec<_> = monitors
        .iter()
        .filter(|monitor| ids.is_none_or(|ids| ids.contains(&monitor["id"])))
        .collect();
    let missing = ids.map_or(0, |ids| ids.len().saturating_sub(selected.len()));
    let period = text_or(&card["period"], "day");
    let samples: Vec<_> = selected.iter().map(|m| &m[period]).collect();
    let up: f64 = samples.iter().filter_map(|v| num(&v["up"])).sum();
    let down: f64 = samples.iter().filter_map(|v| num(&v["down"])).sum();
    let bars = (0..24)
        .map(|i| {
            let bin = |v: &&Value| s(&v["bars"]).as_bytes().get(i).copied();
            if samples.iter().any(|v| bin(v) == Some(b'd')) {
                'd'
            } else if samples.iter().all(|v| bin(v) == Some(b'-')) {
                '-'
            } else if missing == 0 && samples.iter().all(|v| bin(v) == Some(b'u')) {
                'u'
            } else {
                '?'
            }
        })
        .collect();
    Availability {
        selected,
        missing,
        up,
        down,
        bars,
        percent: (up + down > 0.0).then(|| 100.0 * up / (up + down)),
    }
}

struct ClusterSummary {
    online: usize,
    offline: usize,
    unknown: usize,
    cpu: Option<f64>,
    ram: Option<f64>,
    vms: Option<f64>,
    containers: Option<f64>,
}

fn cluster_summary(nodes: &[Value]) -> ClusterSummary {
    let active: Vec<_> = nodes.iter().filter(|n| n["online"] == true).collect();
    let online = active.len();
    let offline = nodes.iter().filter(|n| n["online"] == false).count();
    let mean = |key| {
        let values: Vec<_> = active.iter().filter_map(|n| num(&n[key])).collect();
        (!values.is_empty())
            .then(|| (values.iter().sum::<f64>() / values.len() as f64 + 0.5).floor())
    };
    let total = |key| {
        if online == 0 || online != nodes.len() {
            return None;
        }
        active.iter().map(|n| num(&n[key])).sum::<Option<f64>>()
    };
    ClusterSummary {
        online,
        offline,
        unknown: nodes.len() - online - offline,
        cpu: mean("cpu"),
        ram: mean("ram"),
        vms: total("vms"),
        containers: total("containers"),
    }
}

struct Drive {
    id: String,
    label: String,
    name: Option<String>,
    free: Option<f64>,
    total: Option<f64>,
    percent: Option<f64>,
    low: bool,
    display: String,
}

fn threshold(card: &Value) -> f64 {
    num(&card["threshold"]).unwrap_or(15.0)
}

fn drive_readings(card: &Value, metrics: &Value, disks: &[Value], admin: bool) -> Vec<Drive> {
    let local = json!({"id": "local", "name": "Data volume", "free": metrics["free"], "total": metrics["total"]});
    let choices: Vec<_> = std::iter::once(&local).chain(disks).collect();
    let selection: Vec<_> = match card["drives"].as_array() {
        Some(drives) => drives
            .iter()
            .filter(|d| admin || d["id"] == "local")
            .map(|d| (s(&d["id"]), s(&d["label"])))
            .collect(),
        None => choices.iter().take(3).map(|d| (s(&d["id"]), "")).collect(),
    };
    selection
        .into_iter()
        .map(|(id, alias)| {
            let disk = choices.iter().find(|d| d["id"] == id);
            let name = disk.and_then(|d| d["name"].as_str());
            let free = disk.and_then(|d| num(&d["free"]));
            let total = disk.and_then(|d| num(&d["total"]));
            let percent = free
                .zip(total)
                .filter(|&(free, total)| total > 0.0 && free >= 0.0 && free <= total)
                .map(|(free, total)| 100.0 * free / total);
            let limit = threshold(card);
            let low = percent.is_some_and(|p| p < limit);
            let display = match percent {
                Some(p) => {
                    let rounded = fixed_two(p);
                    if p > 0.0 && rounded == "0.00" {
                        "<0.01%".into()
                    } else if low && rounded.parse::<f64>().ok() == Some(limit) {
                        format!("<{limit}%")
                    } else {
                        format!("{}%", trim_decimal(&rounded))
                    }
                }
                None => "—".into(),
            };
            let label = if alias.is_empty() {
                name.filter(|n| !n.is_empty()).unwrap_or("Unavailable")
            } else {
                alias
            };
            Drive {
                id: id.into(),
                label: label.into(),
                name: name.map(str::to_owned),
                free,
                total,
                percent,
                low,
                display,
            }
        })
        .collect()
}

fn base(kind: &str) -> bool {
    matches!(kind, "apps" | "favorites" | "system" | "storage" | "clock")
}

fn pinned(kind: &str) -> bool {
    matches!(kind, "storage" | "cluster")
}

fn visible(a: &App, card: &Value) -> bool {
    a.admin() || base(s(&card["type"]))
}

fn metric_cards(a: &App) -> impl Iterator<Item = &Value> {
    arr(&a.data["cards"])
        .iter()
        .filter(move |card| visible(a, card) && !pinned(s(&card["type"])))
}

fn current_page(a: &App, pages: usize) -> usize {
    a.deck.page.min(pages.saturating_sub(1))
}

fn telemetry(a: &App) -> &Value {
    if a.admin() && !a.feed_failed && fresh(&a.feed) && a.feed["state"] == "fresh" {
        &a.feed
    } else {
        &Value::Null
    }
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|f| f.is_finite())
}

fn raw_number(n: f64) -> String {
    if n == 0.0 {
        return "0".into();
    }
    if !(1e-6..1e21).contains(&n.abs()) {
        let exponent = format!("{n:e}");
        if let Some((mantissa, power)) = exponent.split_once('e') {
            if !power.starts_with('-') {
                return format!("{mantissa}e+{power}");
            }
        }
        return exponent;
    }
    n.to_string()
}

fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::to_owned)
        .or_else(|| num(v).map(raw_number))
}

fn text_or<'a>(v: &'a Value, fallback: &'a str) -> &'a str {
    v.as_str().filter(|s| !s.is_empty()).unwrap_or(fallback)
}

fn fixed_two(n: f64) -> String {
    // At exact binary ties JavaScript's toFixed rounds away from zero.
    let magnitude = n.abs();
    if magnitude % 0.25 == 0.125 {
        format!("{:.2}", (magnitude * 100.0).ceil().copysign(n) / 100.0)
    } else if n == 0.0 {
        "0.00".into()
    } else if magnitude >= 1e21 {
        raw_number(n)
    } else {
        format!("{n:.2}")
    }
}

fn trim_decimal(n: &str) -> &str {
    if n.contains('.') {
        n.trim_end_matches('0').trim_end_matches('.')
    } else {
        n
    }
}

fn rounded(n: f64) -> String {
    let value = fixed_two(n);
    let value = trim_decimal(&value);
    if value == "-0" {
        "0".into()
    } else {
        value.into()
    }
}

fn reading(value: Option<f64>, unit: &str) -> String {
    value.map_or_else(|| "—".into(), |n| format!("{}{unit}", rounded(n)))
}

struct DateParts {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
}

#[cfg(target_arch = "wasm32")]
fn date_parts(at: f64, utc: bool) -> Option<DateParts> {
    use js_sys::Date;
    let date = Date::new(&at.into());
    if !date.get_time().is_finite() {
        return None;
    }
    let (year, month, day, hour, minute, second) = if utc {
        (
            date.get_utc_full_year(),
            date.get_utc_month(),
            date.get_utc_date(),
            date.get_utc_hours(),
            date.get_utc_minutes(),
            date.get_utc_seconds(),
        )
    } else {
        (
            date.get_full_year(),
            date.get_month(),
            date.get_date(),
            date.get_hours(),
            date.get_minutes(),
            date.get_seconds(),
        )
    };
    Some(DateParts {
        year: year as i32,
        month: month + 1,
        day,
        hour,
        minute,
        second,
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn date_parts(at: f64, utc: bool) -> Option<DateParts> {
    use chrono::{DateTime, Datelike, Local, Timelike, Utc};
    let date = DateTime::<Utc>::from_timestamp_millis(at as i64)?;
    let date = if utc {
        date.fixed_offset()
    } else {
        date.with_timezone(&Local).fixed_offset()
    };
    Some(DateParts {
        year: date.year(),
        month: date.month(),
        day: date.day(),
        hour: date.hour(),
        minute: date.minute(),
        second: date.second(),
    })
}

fn time(at: f64, utc: bool) -> String {
    date_parts(at, utc).map_or_else(
        || "Invalid Date".into(),
        |p| format!("{:02}:{:02}", p.hour, p.minute),
    )
}

fn calendar(at: f64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    date_parts(at, true).map_or_else(
        || "Invalid Date".into(),
        |p| format!("{} {}, {}", MONTHS[p.month as usize - 1], p.day, p.year),
    )
}

fn timestamp(at: f64) -> String {
    date_parts(at, false).map_or_else(
        || "Invalid Date".into(),
        |p| {
            format!(
                "{:02}/{:02}/{}, {:02}:{:02}:{:02}",
                p.day, p.month, p.year, p.hour, p.minute, p.second
            )
        },
    )
}

type Rows = Vec<(String, Option<String>)>;

fn fact(label: &str, value: &Value) -> (String, Option<String>) {
    (label.into(), text(value))
}

fn row(label: impl Into<String>, value: impl Into<String>) -> (String, Option<String>) {
    (label.into(), Some(value.into()))
}

fn facts(rows: &Rows) -> Markup {
    html! {
        dl class="wd-facts" {
            @for (label, value) in rows {
                div { dt { (label) } dd { (value.as_deref().unwrap_or("—")) } }
            }
        }
    }
}

const INTERVALS: [(char, &str); 4] = [
    ('u', "Up"),
    ('d', "Failure"),
    ('?', "Unknown or partial"),
    ('-', "No samples"),
];

fn interval(bin: char) -> &'static str {
    match bin {
        'u' => "Up",
        'd' => "Failure",
        '?' => "Unknown or partial",
        _ => "No samples",
    }
}

fn timeline(bars: &str) -> Markup {
    let description = bars.chars().map(interval).collect::<Vec<_>>().join(", ");
    html! {
        span class="wd-chart wd-bins" role="img" aria-label=(format!("Oldest to newest: {description}")) {
            @for bin in bars.chars() {
                i data-bin=(bin) title=(interval(bin)) {}
            }
        }
    }
}

fn history(values: &[Value], id: &str) -> Markup {
    let Some(values) = values.iter().map(num).collect::<Option<Vec<_>>>() else {
        return html! {};
    };
    if values.len() < 2 {
        return html! {};
    }
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let points = values
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let y = if min == max {
                16.0
            } else {
                29.0 - 26.0 * (n - min) / (max - min)
            };
            format!(
                "{},{}",
                (240 * i) as f64 / (values.len() - 1) as f64,
                raw_number(y)
            )
        })
        .collect::<Vec<_>>()
        .join(" L");
    let path = format!("M{points}");
    html! {
        svg class="wd-chart" viewBox="0 0 240 32" preserveAspectRatio="none" role="img"
            aria-label=(format!("{} readings, range {} to {}", values.len(), raw_number(min), raw_number(max))) {
            defs {
                linearGradient id=(id) x1="0" y1="0" x2="0" y2="1" {
                    stop stop-color="currentColor" stop-opacity=".32" {}
                    stop offset="1" stop-color="currentColor" stop-opacity="0" {}
                }
            }
            path d=(format!("{path} L240 32 L0 32Z")) fill=(format!("url(#{id})")) {}
            path d=(path) fill="none" stroke="currentColor" stroke-linejoin="round" vector-effect="non-scaling-stroke" {}
        }
    }
}

fn metric_info(kind: &str) -> Option<(&'static str, &'static str, Option<&'static str>)> {
    Some(match kind {
        "apps" => ("Apps", "LayoutGrid", None),
        "favorites" => ("Favorites", "Star", None),
        "system" => ("Lumo", "Activity", None),
        "clock" => ("UTC clock", "Clock3", None),
        "plex" => ("Plex", "Play", Some("Plex")),
        "ha" => ("Home Assistant", "House", Some("Home Assistant")),
        "unifi" => ("UniFi", "Wifi", Some("UniFi")),
        "uptime" => ("Uptime Kuma", "Activity", Some("Uptime Kuma")),
        "wan" => ("Internet", "Globe", Some("UniFi")),
        "dns" => ("Pi-hole", "ShieldCheck", Some("Pi-hole")),
        "containers" => ("Docker", "Boxes", Some("Portainer")),
        "download" => ("Downloads", "ArrowDownToLine", Some("qBittorrent")),
        "weather" => ("Weather", "CloudSun", None),
        "backup" => ("Backups", "Database", Some("Proxmox Backup Server")),
        _ => return None,
    })
}

#[derive(Default)]
struct Metric<'a> {
    value: Option<String>,
    unit: Option<&'a str>,
    hint: String,
    empty_hint: Option<String>,
    rows: Rows,
    extra: Option<String>,
    history: &'a [Value],
    uptime: Option<Availability<'a>>,
    issue: bool,
}

fn metric<'a>(a: &'a App, card: &Value, feed: &'a Value, kind: &str) -> Metric<'a> {
    let m = &feed["metrics"];
    let stats = &feed["stats"];
    let hist = &feed["history"];
    let apps = arr(&a.data["apps"]);
    let groups = arr(&a.data["groups"]);
    let favorites = arr(&a.data["favorites"]);
    match kind {
        "apps" => {
            let count = apps
                .iter()
                .map(|app| s(&app["category"]))
                .collect::<HashSet<_>>()
                .len();
            Metric {
                value: Some(apps.len().to_string()),
                unit: Some("saved"),
                hint: if count == 1 {
                    "1 category".into()
                } else {
                    format!("{count} categories")
                },
                rows: vec![
                    row("Categories", count.to_string()),
                    row("Groups", groups.len().to_string()),
                    row("Favorites", favorites.len().to_string()),
                ],
                extra: Some(format!("{} groups", groups.len())),
                ..Metric::default()
            }
        }
        "favorites" => Metric {
            value: Some(favorites.len().to_string()),
            unit: Some("pinned"),
            hint: "On your dashboard".into(),
            extra: Some(format!("{} saved apps", apps.len())),
            rows: favorites
                .iter()
                .filter_map(|id| apps.iter().find(|app| &app["id"] == id))
                .map(|app| fact(s(&app["name"]), &app["category"]))
                .collect(),
            ..Metric::default()
        },
        "system" => {
            let online = !a.metrics.is_null();
            let version = text(&a.metrics["version"]);
            let build = s(&a.metrics["revision"]);
            Metric {
                value: Some(if online { "Online" } else { "Unknown" }.into()),
                hint: if online {
                    format!("v{}", version.as_deref().unwrap_or(""))
                } else {
                    "Status unavailable".into()
                },
                extra: online.then(|| build.chars().take(8).collect()),
                rows: vec![
                    ("Version".into(), version),
                    (
                        "Build".into(),
                        online.then(|| build.chars().take(12).collect()),
                    ),
                ],
                ..Metric::default()
            }
        }
        "clock" => {
            let at = now();
            let day = calendar(at);
            Metric {
                value: Some(time(at, true)),
                hint: "Universal time".into(),
                extra: Some(day.clone()),
                rows: vec![row("UTC date", day), row("Local time", time(at, false))],
                ..Metric::default()
            }
        }
        "plex" => {
            let key = if card["metric"] == "plays" {
                "plays"
            } else {
                "streams"
            };
            Metric {
                value: text(&m[key]),
                unit: Some(match (key, num(&m[key]) == Some(1.0)) {
                    ("plays", true) => "play",
                    ("streams", true) => "stream",
                    _ => key,
                }),
                history: arr(&hist[key]),
                hint: if key == "plays" {
                    "Last 24 hours".into()
                } else {
                    text(&m["plays"])
                        .map_or_else(|| "Active now".into(), |p| {
                            let unit = if p == "1" { "play" } else { "plays" };
                            format!("{p} {unit} · 24h")
                        })
                },
                rows: vec![
                    fact("Active streams", &m["streams"]),
                    fact("Plays in 24 hours", &m["plays"]),
                ],
                ..Metric::default()
            }
        }
        "ha" => {
            let target = s(&card["target"]);
            let sensor = arr(&feed["sensors"]).iter().find(|v| v["id"] == target);
            let mut rows = vec![
                fact("Lights on", &m["lights"]),
                fact("Entities", &m["entities"]),
                fact("Version", &m["version"]),
            ];
            rows.extend(arr(&feed["sensors"]).iter().map(|v| {
                row(
                    s(&v["name"]),
                    format!(
                        "{} {}",
                        text(&v["value"]).unwrap_or_default(),
                        s(&v["unit"])
                    ),
                )
            }));
            let mut metric = Metric {
                rows,
                ..Metric::default()
            };
            if target.is_empty() {
                metric.value = text(&m["lights"]);
                metric.unit = Some("lights on");
                metric.hint = text(&m["entities"])
                    .map_or_else(|| "Home Assistant".into(), |n| format!("{n} entities"));
                metric.history = arr(&hist["lights"]);
            } else {
                metric.value = sensor.and_then(|v| text(&v["value"]));
                metric.unit = sensor.and_then(|v| v["unit"].as_str());
                metric.hint = sensor
                    .and_then(|v| text(&v["name"]))
                    .unwrap_or_else(|| "Home Assistant".into());
                metric.empty_hint = (!feed.is_null() && sensor.is_none())
                    .then(|| "Configured sensor unavailable".into());
            }
            metric
        }
        "unifi" | "wan" => {
            let wan = kind == "wan" || card["metric"] == "download";
            let mut rows = vec![];
            if kind == "unifi" {
                rows.extend([
                    fact("Clients", &m["clients"]),
                    fact("Network devices", &m["devices"]),
                ]);
            }
            rows.extend([
                row("Download", reading(num(&stats["downloadMbps"]), " Mbit/s")),
                row("Upload", reading(num(&stats["uploadMbps"]), " Mbit/s")),
                row("Latency", reading(num(&stats["latencyMs"]), " ms")),
            ]);
            Metric {
                value: if wan {
                    num(&stats["downloadMbps"]).map(rounded)
                } else {
                    text(&m["clients"])
                },
                unit: Some(if wan { "Mbit/s" } else { "clients" }),
                rows,
                hint: if wan {
                    text(&stats["latencyMs"])
                        .map_or_else(|| "Download".into(), |n| format!("{n} ms latency"))
                } else {
                    text(&m["devices"])
                        .map_or_else(|| "Connected".into(), |n| format!("{n} devices"))
                },
                history: arr(&hist[if wan { "downloadMbps" } else { "clients" }]),
                ..Metric::default()
            }
        }
        "uptime" => {
            let uptime = availability(card, arr(&feed["monitors"]));
            let value = uptime.percent.map(|percent| {
                let value = rounded(percent);
                if value == "100" && uptime.down > 0.0 {
                    "<100".into()
                } else {
                    value
                }
            });
            let down = uptime
                .selected
                .iter()
                .filter(|m| m["state"] == "down")
                .count();
            let up = uptime
                .selected
                .iter()
                .filter(|m| m["state"] == "up")
                .count();
            let total = uptime.selected.len();
            let period = if card["period"] == "week" {
                "7d"
            } else {
                "24h"
            };
            Metric {
                value,
                unit: Some("%"),
                issue: down > 0,
                hint: if down > 0 {
                    format!("{down} down · {period}")
                } else {
                    format!("Availability · {period}")
                },
                extra: (total > 0).then(|| format!("{up} of {} up", total + uptime.missing)),
                rows: vec![(
                    format!("Observed heartbeats · {period}"),
                    (total > 0).then(|| format!("{} up · {} down", uptime.up, uptime.down)),
                )],
                uptime: Some(uptime),
                ..Metric::default()
            }
        }
        "dns" => insights::dns(a, card, feed),
        "containers" => Metric {
            value: text(&stats["running"]),
            unit: Some("running"),
            hint: text(&stats["stopped"])
                .map_or_else(|| "Containers".into(), |n| format!("{n} stopped")),
            rows: vec![
                fact("Running", &stats["running"]),
                fact("Stopped", &stats["stopped"]),
            ],
            ..Metric::default()
        },
        "download" => {
            let rate = num(&stats["downloadBps"]);
            let queue = text(&stats["queued"]).map(|n| format!("{n} queued"));
            Metric {
                value: rate.map(|n| rounded(n / 1e6)),
                unit: Some("MB/s"),
                hint: queue.clone().unwrap_or_else(|| "Download rate".into()),
                empty_hint: Some(queue.unwrap_or_else(|| {
                    if feed.is_null() {
                        "Source status unknown"
                    } else {
                        "Source not connected"
                    }
                    .into()
                })),
                rows: vec![
                    row("Download", reading(rate, " B/s")),
                    fact("Queued", &stats["queued"]),
                ],
                ..Metric::default()
            }
        }
        "weather" => Metric {
            value: text(&stats["temperatureC"]),
            unit: Some("°C"),
            hint: "Temperature".into(),
            rows: vec![row(
                "Temperature",
                reading(num(&stats["temperatureC"]), " °C"),
            )],
            ..Metric::default()
        },
        "backup" => {
            let ok = num(&stats["backupOk"]);
            let failed = num(&stats["backupFailed"]);
            let issue = failed.is_some_and(|n| n != 0.0);
            let at = num(&stats["backupAt"]);
            Metric {
                value: ok.map(|ok| {
                    failed.map_or_else(|| raw_number(ok), |failed| format!("{ok}/{}", ok + failed))
                }),
                unit: Some("successful"),
                issue,
                hint: if issue {
                    format!("{} failed", failed.unwrap_or_default())
                } else {
                    at.map_or_else(
                        || "Backup jobs".into(),
                        |at| format!("Last run · {}", time(at, false)),
                    )
                },
                rows: vec![
                    fact("Successful jobs", &stats["backupOk"]),
                    fact("Failed jobs", &stats["backupFailed"]),
                    ("Last run".into(), at.map(timestamp)),
                ],
                ..Metric::default()
            }
        }
        _ => Metric::default(),
    }
}

fn saved<'a>(a: &'a App, name: Option<&str>) -> Option<&'a Value> {
    let name = name?;
    let mut matching = arr(&a.data["apps"])
        .iter()
        .filter(|app| app["name"] == name);
    let app = matching.next()?;
    (matching.next().is_none() && safe_url(s(&app["url"])).is_some()).then_some(app)
}

struct ModalAction<'a> {
    label: &'a str,
    name: &'a str,
    id: &'a str,
    icon: Option<&'a str>,
}

fn modal(
    a: &App,
    card: &Value,
    title: &str,
    back: bool,
    action: Option<ModalAction<'_>>,
    app: Option<&Value>,
    content: Markup,
) -> Markup {
    let id = s(&card["id"]);
    let heading = format!("wd-heading-{id}");
    let drives = card["type"] == "storage";
    html! {
        dialog class="wd-modal" data-deck-modal data-deck-kind=(s(&card["type"])) aria-labelledby=(heading) {
            div class="sheet" {
                div class="wd-head" {
                    @if back {
                        button type="button" class="bare" aria-label="Back" data-act="deck-back" data-id=(id) {
                            (icon("ChevronLeft"))
                        }
                    }
                    h2 id=(heading) { (title) }
                    button type="button" class="bare" aria-label="Close" data-act="deck-close" { (icon("X")) }
                }
                div class="wd-content" { (content) }
                div class="wd-foot" {
                    @if !back {
                        button type="button" disabled[a.busy] class=(if drives { "primary" } else { "" })
                            data-act="deck-configure" data-id=(id) {
                            (icon("Settings2")) (if drives { "Select drives" } else { "Configure" })
                        }
                    }
                    @if let Some(action) = action {
                        button type="button" disabled[a.busy] class=(if app.is_some() { "" } else { "primary" })
                            data-act=(action.name) data-id=(action.id) {
                            @if let Some(name) = action.icon { (icon(name)) }
                            (action.label)
                        }
                    }
                    @if let Some(app) = app {
                        a class="primary" href=(s(&app["url"])) target="_blank" rel="noopener noreferrer" {
                            "Open " (s(&app["name"])) (icon("ArrowUpRight"))
                        }
                    }
                }
            }
        }
    }
}

fn gear(a: &App, card: &Value, title: &str) -> Markup {
    html! {
        button type="button" class="wd-gear bare" aria-label=(format!("Configure {title}"))
            disabled[a.busy] data-act="deck-configure" data-id=(s(&card["id"])) { (icon("Settings2")) }
    }
}

fn amount(metric: &Metric<'_>) -> Markup {
    html! {
        strong {
            span class="wd-value" { (metric.value.as_deref().unwrap_or("—")) }
            @if let Some(unit) = metric.unit.filter(|unit| !unit.is_empty() && metric.value.is_some()) {
                " " em { (unit) }
            }
        }
    }
}

fn empty_reason<'a>(metric: &'a Metric<'_>) -> Option<&'a str> {
    metric.empty_hint.as_deref().filter(|_| metric.value.is_none())
}

fn metric_note<'a>(metric: &'a Metric<'_>) -> &'a str {
    empty_reason(metric).unwrap_or_else(|| {
        if metric.value.is_none() && !metric.issue { "No data" } else { &metric.hint }
    })
}

fn metric_updated(feed: &Value, kind: &str) -> Option<String> {
    num(&feed["at"])
        .filter(|n| !base(kind) && *n != 0.0)
        .map(|at| format!("Updated {}", time(at, false)))
}

fn chart(m: &Metric<'_>, id: &str) -> Markup {
    if let Some(uptime) = &m.uptime {
        if !uptime.selected.is_empty() {
            return timeline(&uptime.bars);
        }
    }
    history(m.history, id)
}

fn monitor_facts(uptime: &Availability<'_>) -> Markup {
    html! {
        @if !uptime.selected.is_empty() {
            p { "Availability uses observed heartbeats only. The 24 bars run from oldest to newest." }
            div class="wd-legend" {
                @for (bin, label) in INTERVALS {
                    span { i data-bin=(bin) aria-hidden="true" {} (label) }
                }
            }
        }
        h3 { "Monitors" }
        @if uptime.missing > 0 {
            p { (uptime.missing) " selected but unavailable." }
        }
        @if uptime.selected.is_empty() {
            p { "No monitor data." }
        } @else {
            dl class="wd-facts" {
                @for monitor in &uptime.selected {
                    div {
                        dt { (s(&monitor["name"])) }
                        dd {
                            span class="wd-badge" data-state=(s(&monitor["state"])) { (s(&monitor["state"])) }
                        }
                    }
                }
            }
        }
    }
}

fn metric_tile(a: &App, card: &Value, feed: &Value, preview: bool) -> Markup {
    let kind = s(&card["type"]);
    let Some((name, symbol, _)) = metric_info(kind) else {
        return html! {};
    };
    let id = s(&card["id"]);
    let title = text_or(&card["name"], name);
    let m = metric(a, card, feed, kind);
    let note = metric_note(&m);
    let caption = m.value.as_ref().map_or_else(
        || "No data".into(),
        |v| m.unit.map_or_else(|| v.clone(), |u| format!("{v} {u}")),
    );
    let description = if note == "No data" || note.is_empty() {
        caption
    } else {
        format!("{caption} · {note}")
    };
    let chart_id = format!("wd-chart-{}-{id}", if preview { "preview" } else { "tile" });
    let graph = if kind == "plex" && insights::has_art(feed) {
        insights::covers(feed)
    } else {
        chart(&m, &chart_id)
    };
    html! {
        div class="wd-tile wd-metric" data-widget=(kind) data-issue=[m.issue.then_some("true")] {
            button type="button" class="wd-body" id=[(!preview).then(|| format!("wd-open-{id}"))]
                aria-label=(format!("View {title}")) aria-description=(description) aria-haspopup="dialog"
                data-act="deck-metric" data-id=(id) {
                span class="wd-cap" { (icon(symbol)) b { (title) } }
                (amount(&m))
                @if m.issue { span class="wd-alert-mark" aria-hidden="true" { "!" } }
                @if !note.is_empty() && note != "No data" { small class="wd-inline-note" { (note) } }
                @if !graph.0.is_empty() { span class="wd-inline-chart" { (graph) } }
            }
            (gear(a, card, title))
        }
    }
}

fn metric_detail(a: &App, card: &Value, feed: &Value) -> Markup {
    let kind = s(&card["type"]);
    let Some((name, _, shortcut)) = metric_info(kind) else {
        return html! {};
    };
    let title = text_or(&card["name"], name);
    let action = match kind {
        "apps" => Some(ModalAction {
            label: "View apps",
            name: "deck-navigate",
            id: kind,
            icon: None,
        }),
        "favorites" => Some(ModalAction {
            label: "View favorites",
            name: "deck-navigate",
            id: kind,
            icon: None,
        }),
        _ => None,
    };
    modal(a, card, title, false, action, saved(a, shortcut), metric_content(a, card, feed, false))
}

fn metric_content(a: &App, card: &Value, feed: &Value, preview: bool) -> Markup {
    let kind = s(&card["type"]);
    let m = metric(a, card, feed, kind);
    html! {
        div class="wd-summary" {
            (amount(&m))
            p { (metric_note(&m)) }
            @if matches!(kind, "favorites" | "uptime") {
                @if let Some(extra) = &m.extra { p { (extra) } }
            }
            @if !matches!(kind, "wan" | "unifi") {
                (chart(&m, &format!("wd-chart-modal-{}", s(&card["id"]))))
            }
        }
        (insights::render(a, card, feed, preview))
        (facts(&m.rows))
        @if let Some(uptime) = &m.uptime { (monitor_facts(uptime)) }
        @if let Some(updated) = metric_updated(feed, kind) { small { (updated) } }
    }
}

fn bar(percent: Option<f64>) -> Markup {
    html! {
        span class="wd-bar" aria-hidden="true" {
            @if let Some(percent) = percent { i style=(format!("width:{percent}%")) {} }
        }
    }
}

fn storage_tile(a: &App, card: &Value, feed: &Value, preview: bool) -> Markup {
    let id = s(&card["id"]);
    let title = text_or(&card["name"], "Storage");
    let disks = drive_readings(card, &a.metrics, arr(&feed["disks"]), a.admin());
    let detail = match &a.deck.detail {
        Some(Detail::Drive { card, drive }) if !preview && card == id => Some(drive),
        _ => None,
    };
    html! {
        div class="wd-tile wd-storage" data-widget="storage" {
            div class="wd-cap" {
                b { (title) }
                button type="button" disabled[a.busy] aria-label=(format!("Select drives for {title}"))
                    data-act="deck-configure" data-id=(id) {
                    span { "Select drives" }
                    (icon("SlidersHorizontal"))
                }
            }
            div class="wd-drives" data-deck-square {
                @for d in &disks {
                    @let label = format!("View {}{}", d.label, if d.low { " · Low space" } else { "" });
                    @let description = if let (Some(free), Some(_)) = (d.free, d.percent) {
                        format!("{} free · {}", capacity(free), d.display)
                    } else { "No data".into() };
                    button type="button" data-disk=[d.name.as_deref()] data-low=[d.low.then_some("true")]
                        aria-label=(label) aria-description=(description) aria-haspopup="dialog"
                        data-act="deck-drive" data-id=(id) data-extra=(d.id) {
                        (drive_summary(d))
                    }
                }
            }
            @if let Some(detail) = detail {
                @let disk = disks.iter().find(|disk| &disk.id == detail);
                (modal(a, card, disk.map_or(title, |d| d.label.as_str()), false, None, None, storage_detail(card, disk)))
            }
        }
    }
}

fn drive_summary(drive: &Drive) -> Markup {
    let (value, status) = if let (Some(free), Some(_)) = (drive.free, drive.percent) {
        let space = capacity(free);
        let (value, unit) = space.rsplit_once(' ').unwrap_or((space.as_str(), ""));
        let status = if drive.low { "· Low space" } else { "free" };
        (value.to_owned(), format!("{unit} {status}"))
    } else {
        ("—".into(), "No data".into())
    };
    html! {
        span class="wd-body wd-drive-summary" {
            span class="wd-cap" { (icon("HardDrive")) b { (&drive.label) } }
            strong {
                span class="wd-value" { (value) }
                " " em { (status) }
            }
            @if let (Some(total), Some(percent)) = (drive.total, drive.percent) {
                span class="wd-inline-drive" {
                    small { (&drive.display) " free · " (capacity(total)) " total" }
                    (bar(Some(percent)))
                }
            }
        }
    }
}

fn storage_detail(card: &Value, disk: Option<&Drive>) -> Markup {
    let disk_name = disk.and_then(|drive| {
        drive
            .name
            .as_deref()
            .filter(|name| !name.is_empty() && *name != drive.label.as_str())
    });
    let rows = vec![
        row("Free space", disk.map_or("—", |d| d.display.as_str())),
        (
            "Capacity".into(),
            disk.and_then(|d| d.total)
                .filter(|n| *n != 0.0)
                .map(capacity),
        ),
        row("Warning below", format!("{}%", threshold(card))),
    ];
    html! {
        @if let Some(name) = disk_name {
            h3 { (name) }
        }
        @if let Some(disk) = disk.filter(|d| d.percent.is_some()) {
            div class="wd-summary" data-low=[disk.low.then_some("true")] {
                span class="wd-badge" data-state=(if disk.low { "low" } else { "up" }) {
                    (if disk.low { "Low space" } else { "Within threshold" })
                }
                strong { (capacity(disk.free.unwrap_or_default())) " " em { "free" } }
                (bar(disk.percent))
            }
        } @else { p { "Waiting for a fresh reading." } }
        (facts(&rows))
        @if let Some(d) = disk.filter(|d| d.percent.is_some()) {
            @if let (Some(free), Some(total)) = (d.free, d.total) {
                @let margin = free - total * threshold(card) / 100.0;
                p { (capacity(total - free)) " used · " (capacity(margin.abs()))
                    (if margin < 0.0 { " below warning threshold" } else { " above warning threshold" }) }
            }
        }
        small { "The bar shows free space, not disk health." }
    }
}

fn state(online: &Value) -> &'static str {
    match online.as_bool() {
        Some(true) => "up",
        Some(false) => "down",
        None => "unknown",
    }
}

fn status(online: &Value) -> &'static str {
    match online.as_bool() {
        Some(true) => "Online",
        Some(false) => "Offline",
        None => "Unknown",
    }
}

fn cluster<'a>(card: &Value, feed: &'a Value) -> Option<&'a Value> {
    let clusters = arr(&feed["clusters"]);
    if let Some(target) = card["target"].as_str().filter(|v| !v.is_empty()) {
        clusters.iter().find(|c| c["id"] == target)
    } else {
        clusters.first()
    }
}

fn guests(summary: &ClusterSummary) -> String {
    let vms = summary.vms.map_or_else(|| "—".into(), raw_number);
    let containers = summary.containers.map_or_else(|| "—".into(), raw_number);
    format!("{vms} VMs · {containers} containers")
}

fn cluster_tile(a: &App, card: &Value, feed: &Value, preview: bool) -> Markup {
    let id = s(&card["id"]);
    let cluster = cluster(card, feed).unwrap_or(&Value::Null);
    let title = text_or(&card["name"], text_or(&cluster["name"], "Proxmox"));
    let nodes = arr(&cluster["nodes"]);
    let usage = cluster_summary(nodes);
    let issue = usage.offline > 0 || cluster["quorum"] == false;
    let quorum = match cluster["quorum"].as_bool() {
        Some(true) => "Quorum OK",
        Some(false) => "No quorum",
        None => "Quorum unknown",
    };
    let summary = if nodes.is_empty() {
        "No data".into()
    } else {
        format!("{}/{} online", usage.online, nodes.len())
    };
    let guests = guests(&usage);
    let mark = crate::glyphs::brand("brand-proxmox").map_or("", |(_, _, path)| path);
    let badge = if issue {
        "down"
    } else if usage.unknown > 0 || nodes.is_empty() {
        "unknown"
    } else {
        "up"
    };
    html! {
        div class="wd-tile wd-cluster" data-widget="cluster" data-issue=[issue.then_some("true")] {
            button type="button" class="wd-body" aria-label=(format!("View {title}"))
                aria-description=(format!("{summary} · {quorum}")) data-act="deck-cluster" data-id=(id) data-extra=(s(&cluster["id"])) {
                span class="wd-cap" {
                    svg viewBox="0 0 24 24" aria-hidden="true" { path fill="currentColor" d=(mark) {} }
                    b { (title) }
                    span class="wd-badge" data-state=(badge) { (summary) }
                }
                @if usage.cpu.is_some() || usage.ram.is_some() {
                    span class="wd-load" {
                        span { "CPU " (bar(usage.cpu)) b { (reading(usage.cpu, "%")) } }
                        span { "RAM " (bar(usage.ram)) b { (reading(usage.ram, "%")) } }
                    }
                }
                @if cluster["quorum"] == false {
                    small { (quorum) }
                }
                span class="wd-nodes" {
                    @for n in nodes.iter().take(5) {
                        @let name = s(&n["name"]);
                        @let online = status(&n["online"]);
                        span data-state=(state(&n["online"])) title=(format!("{name} · {online}")) {
                            span { (name) }
                            small { (online) }
                        }
                    }
                    @if nodes.len() > 5 { span { "+" (nodes.len() - 5) } }
                }
            }
            (gear(a, card, title))
            @if let Some(Detail::Cluster { card: card_id, cluster: selection, node }) = &a.deck.detail {
                @if !preview && card_id == id {
                    @let selected = !cluster.is_null() && cluster["id"] == selection.as_str();
                    @let selected_node = node.as_ref().and_then(|node| nodes.iter().find(|n| selected && n["id"] == node.as_str()));
                    @let app = if node.is_some() {
                        selected_node.and_then(|n| saved(a, n["name"].as_str()))
                    } else if selected {
                        saved(a, cluster["name"].as_str())
                    } else { None };
                    @let action = selected_node.map(|_| {
                        if let Some(app) = app {
                            let favorite = arr(&a.data["favorites"]).contains(&app["id"]);
                            ModalAction { label: if favorite { "Unpin" } else { "Favorite" }, name: "deck-favorite", id: s(&app["id"]), icon: Some("Star") }
                        } else {
                            ModalAction { label: "Discover", name: "deck-discover", id: "", icon: None }
                        }
                    });
                    (modal(a, card, selected_node.map_or(title, |n| s(&n["name"])), node.is_some(), action, app, html! {
                        @if !selected || (node.is_some() && selected_node.is_none()) {
                            p { "Waiting for a fresh reading." }
                        } @else if let Some(n) = selected_node {
                            (node_detail(cluster, n, app.is_some()))
                        } @else {
                            (cluster_detail(id, cluster, &usage, &summary, quorum, &guests))
                        }
                    }))
                }
            }
        }
    }
}

fn node_detail(cluster: &Value, node: &Value, has_app: bool) -> Markup {
    let online = node["online"] == true;
    let rows = vec![
        (
            "CPU".into(),
            online.then(|| reading(num(&node["cpu"]), "%")),
        ),
        (
            "Memory".into(),
            online.then(|| reading(num(&node["ram"]), "%")),
        ),
        (
            "Virtual machines".into(),
            text(&node["vms"]).filter(|_| online),
        ),
        (
            "Containers".into(),
            text(&node["containers"]).filter(|_| online),
        ),
    ];
    html! {
        div class="between" {
            h3 { (s(&cluster["name"])) }
            span class="wd-badge" data-state=(state(&node["online"])) { (status(&node["online"])) }
        }
        @if !online { p { "Live usage is unavailable." } }
        (facts(&rows))
        @if !has_app { p { "To open or favorite this node, import a matching shortcut from Discover." } }
    }
}

fn cluster_detail(
    id: &str,
    cluster: &Value,
    usage: &ClusterSummary,
    summary: &str,
    quorum: &str,
    guests: &str,
) -> Markup {
    html! {
        div class="between" {
            div {
                h3 { (s(&cluster["name"])) }
                p { (guests) }
            }
            span class="wd-badge" data-state=(state(&cluster["quorum"])) { (quorum) }
        }
        p { (summary) " · " (usage.offline) " offline · " (usage.unknown) " unknown" }
        (insights::loads(usage))
        div {
            div class="wd-node" {
                span { "Node" }
                span { "CPU" }
                span { "RAM" }
                span { "Guests" }
            }
            @for n in arr(&cluster["nodes"]) {
                @let name = s(&n["name"]);
                @let online = n["online"] == true;
                @let guests = num(&n["vms"]).zip(num(&n["containers"])).filter(|_| online)
                    .map_or_else(|| "—".into(), |(vms, containers)| raw_number(vms + containers));
                button type="button" class="wd-node" aria-label=(format!("Details for {name}"))
                    data-act="deck-node" data-id=(id) data-extra=(s(&n["id"])) {
                    span data-state=(state(&n["online"])) { (name) }
                    span {
                        @if online { (reading(num(&n["cpu"]), "%")) } @else { (status(&n["online"])) }
                    }
                    span {
                        @if online { (reading(num(&n["ram"]), "%")) } @else { "—" }
                    }
                    span { (guests) }
                    (icon("ChevronRight"))
                }
            }
        }
        small { "CPU and RAM show averages of available readings from online nodes." }
    }
}

fn render_deck<'a>(a: &App, cards: impl IntoIterator<Item = &'a Value>, preview: bool) -> Markup {
    let (pinned, stats): (Vec<_>, Vec<_>) = cards
        .into_iter()
        .filter(|card| visible(a, card))
        .partition(|card| pinned(s(&card["type"])));
    let pages = stats.len().div_ceil(PAGE_CAPACITY);
    let current = if preview { 0 } else { current_page(a, pages) };
    let feed = telemetry(a);
    let detail = match &a.deck.detail {
        Some(Detail::Metric(id)) if !preview => stats
            .iter()
            .copied()
            .find(|card| card["id"] == id.as_str()),
        _ => None,
    };
    html! {
        div class="widget-deck" {
            @if !preview {
                div class="wd-pager" hidden[pages <= 1] {
                    @if pages > 1 {
                        span aria-live="polite" aria-atomic="true" { (current + 1) " / " (pages) }
                        button type="button" aria-label="Previous widgets" data-act="deck-prev" { (icon("ChevronLeft")) }
                        button type="button" aria-label="Next widgets" data-act="deck-next" { (icon("ChevronRight")) }
                    }
                }
            }
            @if pages > 0 {
                div class="wd-cards" data-deck-square data-deck-live[!preview] data-deck-swipe[!preview && pages > 1] {
                    @for card in stats.into_iter().skip(current * PAGE_CAPACITY).take(PAGE_CAPACITY) {
                        (metric_tile(a, card, feed, preview))
                    }
                }
            }
            @if !pinned.is_empty() {
                div class="wd-pinned" data-deck-square data-deck-live[!preview] {
                    @for card in pinned {
                        @if card["type"] == "storage" { (storage_tile(a, card, feed, preview)) }
                        @else { (cluster_tile(a, card, feed, preview)) }
                    }
                }
            }
            @if let Some(card) = detail { (metric_detail(a, card, feed)) }
        }
    }
}

pub fn render(a: &App) -> Markup {
    render_deck(a, arr(&a.data["cards"]), false)
}

pub fn preview(a: &App, card: &Value) -> Markup {
    render_deck(a, std::iter::once(card), true)
}

pub fn preview_detail(a: &App, card: &Value) -> Markup {
    if !visible(a, card) {
        return html! {};
    }
    let feed = telemetry(a);
    html! {
        div class="wd-content" {
            @match s(&card["type"]) {
                "storage" => {
                    @for drive in drive_readings(card, &a.metrics, arr(&feed["disks"]), a.admin()) {
                        h3 { (&drive.label) }
                        (storage_detail(card, Some(&drive)))
                    }
                },
                "cluster" => {
                    @if let Some(c) = cluster(card, feed) {
                        @let nodes = arr(&c["nodes"]);
                        @let summary = cluster_summary(nodes);
                        h3 { (s(&c["name"])) }
                        p { (summary.online) "/" (nodes.len()) " online · " (guests(&summary)) }
                        (insights::loads(&summary))
                    } @else { p { "No cluster data available." } }
                },
                _ => (metric_content(a, card, feed, true)),
            }
        }
    }
}

pub fn handle(a: &mut App, e: &Action) -> Effect {
    match e.name.as_str() {
        "deck-prev" | "deck-next" => {
            if a.deck.detail.is_some() || !a.panel.is_empty() {
                return Effect::None;
            }
            let pages = metric_cards(a).count().div_ceil(PAGE_CAPACITY);
            if pages > 1 {
                let current = current_page(a, pages);
                let step = if e.name == "deck-next" { 1 } else { pages - 1 };
                a.deck.page = (current + step) % pages;
            }
        }
        "deck-close" => a.deck.detail = None,
        "deck-resolver" if a.admin() => {
            if matches!(&a.deck.detail, Some(Detail::Metric(id)) if id == &e.id)
                && metric_cards(a).any(|c| c["id"] == e.id && c["type"] == "dns")
            {
                if e.extra.is_empty() {
                    a.deck.resolvers.remove(&e.id);
                } else if arr(&telemetry(a)["resolvers"]).iter().any(|r| r["id"] == e.extra) {
                    a.deck.resolvers.insert(e.id.clone(), e.extra.clone());
                }
            }
        }
        "deck-configure" if !a.busy => {
            a.deck.detail = None;
            a.show("Widgets", &e.id);
        }
        "deck-metric" => {
            if metric_cards(a).any(|card| card["id"] == e.id.as_str()) {
                a.deck.detail = Some(Detail::Metric(e.id.clone()));
            }
        }
        "deck-drive" => {
            a.deck.detail = Some(Detail::Drive {
                card: e.id.clone(),
                drive: e.extra.clone(),
            })
        }
        "deck-cluster" => {
            a.deck.detail = Some(Detail::Cluster {
                card: e.id.clone(),
                cluster: e.extra.clone(),
                node: None,
            })
        }
        "deck-node" => {
            if let Some(Detail::Cluster { card, node, .. }) = &mut a.deck.detail {
                if *card == e.id {
                    *node = Some(e.extra.clone());
                }
            }
        }
        "deck-back" => {
            let current = arr(&a.data["cards"])
                .iter()
                .find(|c| c["id"] == e.id.as_str())
                .and_then(|c| cluster(c, telemetry(a)))
                .map(|c| s(&c["id"]))
                .unwrap_or_default()
                .to_owned();
            if let Some(Detail::Cluster {
                card,
                cluster,
                node,
            }) = &mut a.deck.detail
            {
                if *card == e.id {
                    *node = None;
                    *cluster = current;
                }
            }
        }
        "deck-discover" if !a.busy => {
            a.deck.detail = None;
            a.show("Discover", "");
        }
        "deck-navigate" if !a.busy && matches!(e.id.as_str(), "apps" | "favorites") => {
            a.deck.detail = None;
            return crate::board::go(a, &e.id);
        }
        "deck-favorite" if !a.busy => {
            a.deck.detail = None;
            return crate::board::favorite(a, &e.id);
        }
        _ => {}
    }
    Effect::None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn availability_uses_observations_and_leaves_missing_monitors_unknown() {
        let monitors = json!([
            {"id":"a","week":{"up":80,"down":0,"bars":"uuuu--------------------"}},
            {"id":"b","week":{"up":10,"down":10,"bars":"ud?---------------------"}},
            {"id":"c","week":{"up":0,"down":40,"bars":"dddd--------------------"}}
        ]);
        let summary = availability(
            &json!({"period":"week","monitors":["a","b"]}),
            arr(&monitors),
        );
        assert_eq!(
            (summary.up, summary.down, summary.percent),
            (90.0, 10.0, Some(90.0))
        );
        assert_eq!(summary.bars, "ud??--------------------");
        let partial = availability(
            &json!({"period":"week","monitors":["a","gone"]}),
            arr(&monitors),
        );
        assert_eq!(partial.bars, "????--------------------");
        assert_eq!(partial.missing, 1);
        assert_eq!(availability(&Value::Null, &[]).percent, None);
    }

    #[test]
    fn uptime_headlines_trim_zeroes_without_rounding_failures_to_full_availability() {
        let a = App::default();
        let card = json!({"type":"uptime"});
        for (up, down, expected) in [(100, 0, "100"), (99, 1, "99"), (1999, 1, "99.95"), (99999, 1, "<100")] {
            let feed = json!({"monitors":[{"id":"fixture","day":{"up":up,"down":down}}]});
            let value = metric(&a, &card, &feed, "uptime");
            assert_eq!(value.value.as_deref(), Some(expected));
            assert_eq!(value.unit, Some("%"));
        }
    }

    #[test]
    fn cluster_uses_only_online_readings_without_partial_guest_totals() {
        let nodes = json!([
            {"online":true,"cpu":0,"ram":80,"vms":1,"containers":0},
            {"online":true,"cpu":30,"ram":null,"vms":3,"containers":null},
            {"online":false,"cpu":60,"ram":1,"vms":0,"containers":3},
            {"online":null,"cpu":70,"ram":1,"vms":1,"containers":3}
        ]);
        let s = cluster_summary(arr(&nodes));
        assert_eq!((s.online, s.offline, s.unknown), (2, 1, 1));
        assert_eq!(
            (s.cpu, s.ram, s.vms, s.containers),
            (Some(15.0), Some(80.0), None, None)
        );
        let s = cluster_summary(&arr(&nodes)[..2]);
        assert_eq!((s.vms, s.containers), (Some(4.0), None));
    }

    #[test]
    fn storage_detail_only_shows_the_disk_name_below_a_distinct_alias() {
        let a = App {
            deck: State {
                detail: Some(Detail::Drive { card: "storage".into(), drive: "local".into() }),
                ..Default::default()
            },
            ..Default::default()
        };
        let render = |drives| {
            let card = json!({"id":"storage","type":"storage","size":"medium","drives":drives});
            storage_tile(&a, &card, &Value::Null, false).into_string()
        };
        let plain = render(json!([{"id":"local"}]));
        assert!(plain.contains("<h2 id=\"wd-heading-storage\">Data volume</h2>"));
        assert!(!plain.contains("<h3>"));

        let aliased = render(json!([{"id":"local","label":"Backups"}]));
        assert!(aliased.contains("<h2 id=\"wd-heading-storage\">Backups</h2>"));
        assert!(aliased.contains("<h3>Data volume</h3>"));
    }

    #[test]
    fn storage_preserves_zero_positive_fractions_thresholds_and_empty_selection() {
        let disks = json!([
            {"id":"a","name":"Near","free":14999,"total":100000},
            {"id":"b","name":"Tiny","free":5,"total":1000000},
            {"id":"c","name":"At limit","free":15000,"total":100000}
        ]);
        let metrics = json!({"free":0,"total":100});
        let auto = drive_readings(&Value::Null, &metrics, arr(&disks), true);
        let view: Vec<_> = auto
            .iter()
            .map(|d| (d.id.as_str(), d.display.as_str(), d.low))
            .collect();
        assert_eq!(
            view,
            [
                ("local", "0%", true),
                ("a", "<15%", true),
                ("b", "<0.01%", true)
            ]
        );
        let custom = drive_readings(
            &json!({"drives":[{"id":"c"},{"id":"gone","label":"Archive"}]}),
            &metrics,
            arr(&disks),
            true,
        );
        assert_eq!((&*custom[0].display, custom[0].low), ("15%", false));
        assert_eq!((&*custom[1].label, custom[1].percent), ("Archive", None));
        assert!(drive_readings(&json!({"drives":[]}), &metrics, arr(&disks), true).is_empty());
    }

    #[test]
    fn download_precision_and_missing_reasons_match_the_deck() {
        let a = App::default();
        for (feed, expected) in [
            (Value::Null, "Source status unknown"),
            (json!({}), "Source not connected"),
            (json!({"stats":{"queued":0}}), "0 queued"),
        ] {
            let m = metric(&a, &Value::Null, &feed, "download");
            assert_eq!(m.empty_hint.as_deref(), Some(expected));
            assert_eq!(m.value, None);
        }
        let feed = json!({"stats":{"downloadMbps":233.456,"uploadMbps":22.225,"latencyMs":0}});
        let m = metric(&a, &Value::Null, &feed, "wan");
        assert_eq!(m.value.as_deref(), Some("233.46"));
        assert_eq!(
            m.rows,
            [
                row("Download", "233.46 Mbit/s"),
                row("Upload", "22.23 Mbit/s"),
                row("Latency", "0 ms")
            ]
        );
        assert_eq!(fixed_two(12.125), "12.13");
        assert_eq!(fixed_two(-12.125), "-12.13");
    }

    #[test]
    fn preview_uses_single_deck_layout_and_widget_navigation_wraps() {
        let mut a = App {
            user: json!({"role":"admin"}),
            data: json!({"cards":[
                {"id":"a","type":"system","size":"small"},
                {"id":"b","type":"apps","size":"medium"},
                {"id":"c","type":"clock","size":"large"},
                {"id":"f","type":"plex","size":"medium"},
                {"id":"g","type":"weather","size":"medium"},
                {"id":"h","type":"wan","size":"medium"},
                {"id":"d","type":"ha","size":"large"},
                {"id":"e","type":"storage","size":"medium"}
            ]}),
            ..Default::default()
        };
        let open = |name| Action {
            name: String::from(name),
            ..Default::default()
        };
        handle(&mut a, &open("deck-prev"));
        let markup = render(&a).into_string();
        assert!(markup.contains("2 / 2") && markup.contains("data-deck-swipe"));
        assert!(
            markup.contains("data-widget=\"ha\"") && markup.contains("data-widget=\"storage\"")
        );
        assert!(!markup.contains("data-widget=\"system\""));
        let markup = preview(&a, &a.data["cards"][0]).into_string();
        assert!(
            markup.contains("data-widget=\"system\"")
                && !markup.contains("wd-pager")
                && !markup.contains("data-deck-swipe")
        );
        handle(&mut a, &open("deck-next"));
        assert!(render(&a).into_string().contains("1 / 2"));
    }

    #[test]
    fn deck_pages_by_six_and_keeps_the_open_metric_in_place() {
        let mut a = App {
            user: json!({"role":"admin"}),
            data: json!({"cards":[
                {"id":"a","type":"system","size":"small"},
                {"id":"b","type":"apps","size":"medium"},
                {"id":"c","type":"favorites","size":"large"},
                {"id":"d","type":"plex","size":"medium"},
                {"id":"e","type":"unifi","size":"medium"},
                {"id":"f","type":"uptime","size":"medium"},
                {"id":"g","type":"clock","size":"medium"},
                {"id":"disk","type":"storage","size":"large"},
                {"id":"cluster","type":"cluster","size":"large"}
            ]}),
            ..Default::default()
        };
        let event = |name: &str, id: &str| Action {
            name: name.into(),
            id: id.into(),
            ..Default::default()
        };
        let count = |markup: &str| markup.matches("class=\"wd-tile wd-metric\"").count();
        let first = render(&a).into_string();
        assert_eq!(count(&first), 6);
        assert!(first.contains("1 / 2") && first.contains("data-deck-swipe"));
        handle(&mut a, &event("deck-next", ""));
        let last = render(&a).into_string();
        assert_eq!(count(&last), 1);
        assert!(last.contains("2 / 2") && last.contains("wd-open-g"));
        assert!(last.contains("data-widget=\"storage\"") && last.contains("data-widget=\"cluster\""));

        handle(&mut a, &event("deck-next", ""));
        handle(&mut a, &event("deck-metric", "e"));
        handle(&mut a, &event("deck-next", ""));
        let open = render(&a).into_string();
        assert_eq!(count(&open), 6);
        assert!(open.contains("1 / 2") && open.contains("wd-open-e"));
        assert!(open.contains("aria-labelledby=\"wd-heading-e\""));
        handle(&mut a, &event("deck-close", ""));
        assert!(!render(&a).into_string().contains("data-deck-modal"));
    }

    #[test]
    fn cluster_details_follow_the_selected_node_and_hide_telemetry_from_members() {
        let mut a = App {
            user: json!({"role":"admin"}),
            data: json!({
                "cards": [
                    {"id":"lab","type":"cluster","size":"large"},
                    {"id":"disks","type":"storage","size":"medium","drives":[{"id":"local"},{"id":"lab-disk"}]}
                ],
                "apps": [{"id":"node-app","name":"East","url":"https://node.example.test"}],
                "favorites":["node-app"]
            }),
            feed: json!({
                "at": now(),
                "state":"fresh",
                "clusters":[{"id":"lab","name":"Example","quorum":false,"nodes":[
                    {"id":"east","name":"East","online":false}
                ]}],
                "disks":[{"id":"lab-disk","name":"Lab disk","free":80,"total":100}]
            }),
            ..Default::default()
        };
        let event = |name: &str, extra: &str| Action {
            name: name.into(),
            id: "lab".into(),
            extra: extra.into(),
            ..Default::default()
        };
        handle(&mut a, &event("deck-cluster", "lab"));
        let markup = render(&a).into_string();
        assert!(
            markup.contains("data-deck-modal")
                && markup.contains("0/1 online · 1 offline · 0 unknown")
        );
        handle(&mut a, &event("deck-node", "east"));
        let markup = render(&a).into_string();
        assert!(markup.contains("Live usage is unavailable."));
        assert!(markup.contains("Unpin") && markup.contains("Open East"));
        handle(&mut a, &event("deck-back", ""));
        assert!(render(&a).into_string().contains("Details for East"));
        handle(&mut a, &event("deck-close", ""));
        assert!(!render(&a).into_string().contains("data-deck-modal"));

        a.user = json!({"role":"user"});
        let markup = render(&a).into_string();
        assert!(markup.contains("Data volume"));
        assert!(!markup.contains("Lab disk") && !markup.contains("data-widget=\"cluster\""));
    }
}
