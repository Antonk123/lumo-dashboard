//! Detail views consume the same role-checked, fresh snapshot as the overview.
use super::*;

fn selection<'a>(a: &'a App, card: &Value) -> Option<&'a str> {
    a.deck.resolvers.get(s(&card["id"])).map(String::as_str)
}

fn counts(resolver: &Value) -> Option<(u64, u64)> {
    let queries = resolver["queries"].as_u64()?;
    let blocked = resolver["blocked"].as_u64()?;
    (blocked <= queries).then_some((queries, blocked))
}

fn percent((total, part): (u64, u64)) -> Option<f64> {
    (total > 0).then(|| (part as f64) * 100.0 / total as f64)
}

pub(super) fn dns(a: &App, card: &Value, feed: &Value) -> Metric<'static> {
    let sources = arr(&feed["resolvers"]);
    let active = selection(a, card);
    if active.is_none() && feed.get("resolvers").is_none() {
        let value = num(&feed["stats"]["blockedPercent"]);
        return Metric {
            value: value.map(rounded),
            unit: Some("%"),
            hint: "Queries blocked".into(),
            rows: vec![row("Blocked", reading(value, "%"))],
            ..Metric::default()
        };
    }
    let chosen: Vec<_> = sources.iter().filter(|v| active.is_none_or(|id| v["id"] == id)).collect();
    let totals = chosen.iter().try_fold((0u64, 0u64), |(queries, blocked), v| {
        let (q, b) = counts(v)?;
        Some((queries.checked_add(q)?, blocked.checked_add(b)?))
    });
    let title = match chosen.as_slice() {
        [v] => s(&v["name"]),
        [] => "Resolver unavailable",
        _ => "All resolvers",
    };
    let mut rows = vec![];
    if let Some((q, b)) = totals.filter(|_| !chosen.is_empty()) {
        rows.push(row("Queries", q.to_string()));
        rows.push(row("Blocked", b.to_string()));
        rows.push(row("Not blocked", (q - b).to_string()));
    }
    Metric {
        value: totals.and_then(percent).map(rounded),
        unit: Some("%"),
        hint: format!("{title} · blocked"),
        empty_hint: Some(match (chosen.is_empty(), totals) {
            (true, _) => title.into(),
            (_, None) => format!("{title} · incomplete data"),
            _ => format!("{title} · no queries"),
        }),
        rows,
        ..Metric::default()
    }
}

fn sources(a: &App, card: &Value, feed: &Value, preview: bool) -> Markup {
    let sources = arr(&feed["resolvers"]);
    let active = selection(a, card);
    let id = s(&card["id"]);
    html! {
        @if !preview && (!sources.is_empty() || active.is_some()) {
            div class="wi-sources" role="group" aria-label="Pi-hole source" {
                button type="button" data-act="deck-resolver" data-id=(id) aria-pressed=(active.is_none()) { "All" }
                @for r in sources {
                    button type="button" data-act="deck-resolver" data-id=(id) data-extra=(s(&r["id"]))
                        aria-pressed=(active == Some(s(&r["id"]))) { (s(&r["name"])) }
                }
            }
            small { "This card only · resets on reload" }
        }
        @for r in sources {
            div class="wi-panel" {
                div class="between" { b { (s(&r["name"])) } b { (reading(counts(r).and_then(percent), "%")) } }
                @if let Some((q,b)) = counts(r) {
                    small { (b) " blocked · " (q) " queries" }
                    @if q > 0 { (bar(percent((q,b)))) }
                } @else { small { "Waiting for query counts" } }
            }
        }
        @if sources.is_empty() && num(&feed["stats"]["blockedPercent"]).is_some() {
            small { "Only a percentage was reported. Per-resolver counts are unavailable." }
        }
    }
}

fn art(v: &Value) -> Option<&str> {
    v["poster"].as_str().filter(|p| p.starts_with("data:image/webp;base64,"))
}

pub(super) fn has_art(feed: &Value) -> bool {
    arr(&feed["playback"]).iter().any(|v| art(v).is_some())
}

pub(super) fn covers(feed: &Value) -> Markup {
    html! {
        span class="wi-covers" aria-hidden="true" {
            @for src in arr(&feed["playback"]).iter().filter_map(art).take(3) {
                img src=(src) alt="";
            }
        }
    }
}

fn elapsed(ms: f64) -> String {
    let seconds = (ms / 1000.0) as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn playback(feed: &Value) -> Markup {
    let sessions = arr(&feed["playback"]);
    html! {
        h3 { "Current sessions" }
        @if sessions.is_empty() {
            @if num(&feed["metrics"]["streams"]) == Some(0.0) {
                p { "Nothing playing right now." }
            } @else { p { "Session details unavailable." } }
        }
        @for item in sessions {
            article class="wi-panel wi-session" {
                @if let Some(src) = art(item) { img src=(src) alt=""; }
                div {
                    div class="between" { b { (s(&item["viewer"])) } small { (s(&item["state"])) } }
                    h3 { (s(&item["title"])) }
                    small { (["player", "quality", "decision"].iter().filter_map(|&k| item[k].as_str()).collect::<Vec<_>>().join(" · ")) }
                    @if let Some((position, duration)) = num(&item["positionMs"]).zip(num(&item["durationMs"]))
                        .filter(|(p, d)| *d > 0.0 && *p >= 0.0 && p <= d) {
                        progress value=(position) max=(duration) aria-label="Playback progress" {}
                        small { (elapsed(position)) " / " (elapsed(duration)) }
                    }
                }
            }
        }
    }
}

fn network(feed: &Value, clients: bool) -> Markup {
    html! {
        @for (key, label, unit) in [("downloadMbps", "Download trend", " Mbit/s"), ("uploadMbps", "Upload trend", " Mbit/s"), ("clients", "Connected clients", "")] {
            @let samples = arr(&feed["history"][key]);
            @if samples.len() >= 2 && (clients || key != "clients") {
                @let peak = samples.iter().filter_map(num).reduce(f64::max);
                div class="wi-panel wi-trend" {
                    div class="between" { b { (label) } small { "Peak " (reading(peak, unit)) } }
                    (history(samples, &format!("wi-{key}")))
                    small { (samples.len()) " samples · oldest to newest" }
                }
            }
        }
        @if let Some((down, up)) = num(&feed["stats"]["downloadMbps"]).zip(num(&feed["stats"]["uploadMbps"])) {
            div class="wi-panel" {
                div class="between" { b { "↓ " (rounded(down)) } b { "↑ " (rounded(up)) } }
                @if down + up > 0.0 { (bar(Some(down / (down + up) * 100.0))) }
                small { "Download / upload · traffic in Mbit/s, not link capacity" }
            }
        }
    }
}

pub(super) fn loads(usage: &ClusterSummary) -> Markup {
    html! {
        @for (name, value) in [("CPU", usage.cpu), ("RAM", usage.ram)] {
            @if value.is_some() {
                div class="wi-panel" { b { (name) " · " (reading(value,"%")) } (bar(value)) }
            }
        }
    }
}

fn split(stats: &Value, first: &str, second: &str, label: &str) -> Markup {
    html! {
        @if let Some((n, other)) = num(&stats[first]).zip(num(&stats[second])) {
            @if n + other > 0.0 {
                @let share = n / (n + other) * 100.0;
                div class="wi-panel" {
                    b { (label) " · " (rounded(share)) "%" }
                    (bar(Some(share)))
                    small { (raw_number(n)) " of " (raw_number(n + other)) " reported" }
                }
            } @else { p { "No results in the current sample." } }
        }
    }
}

pub(super) fn render(a: &App, card: &Value, feed: &Value, preview: bool) -> Markup {
    let stats = &feed["stats"];
    let kind = s(&card["type"]);
    if !base(kind) && feed.is_null() {
        return html! { small { (if a.feed["state"] == "stale" { "Readings out of date" } else { "Waiting for fresh data" }) } };
    }
    html! {
        @match kind {
            "unifi" | "wan" => (network(feed, kind == "unifi")),
            "plex" => (playback(feed)),
            "dns" => (sources(a, card, feed, preview)),
            "containers" => (split(stats, "running", "stopped", "Running share")),
            "backup" => {
                (split(stats, "backupOk", "backupFailed", "Success rate"))
                @if num(&stats["backupFailed"]).is_some_and(|n| n > 0.0) { p { "Review failed jobs in the backup server." } }
            },
            "download" => {
                @if let Some(rate) = num(&stats["downloadBps"]) {
                    div class="wi-panel" { b { (rounded(rate / 125_000.0)) " Mbit/s" } br;
                        small { (capacity(rate * 60.0)) " per minute at this rate" } }
                }
            },
            "weather" => {
                @if let Some(t) = num(&stats["temperatureC"]) { p { (rounded(t * 1.8 + 32.0)) " °F" } }
                @for sensor in arr(&feed["sensors"]).iter().filter(|v| matches!(s(&v["unit"]), "hPa" | "m/s" | "km/h" | "°C" | "%")) {
                    div class="between" { span { (s(&sensor["name"])) } b { (reading(num(&sensor["value"]), s(&sensor["unit"]))) } }
                }
            },
            "ha" => {
                @if !arr(&feed["sensors"]).is_empty() { h3 { "Home overview · " (arr(&feed["sensors"]).len()) " sensor readings" } }
            },
            "uptime" => {
                @let uptime = availability(card, arr(&feed["monitors"]));
                @for monitor in uptime.selected.iter().filter(|m| m["state"] == "down") {
                    div class="wi-panel" { b { (s(&monitor["name"])) " · Down" } }
                }
            },
            "apps" => {
                @let mut categories = std::collections::BTreeMap::new();
                @for app in arr(&a.data["apps"]) {
                    @let _ = categories.entry(text_or(&app["category"], "Uncategorized")).and_modify(|n| *n += 1).or_insert(1usize);
                }
                @for (name, count) in categories { div class="between" { span { (name) } b { (count) } } }
            },
            "favorites" => { p { (arr(&a.data["apps"]).len()) " saved apps · favorites in dashboard order" } },
            "clock" => { p { "Local date and time · " (timestamp(now())) } },
            "system" => {
                @if a.admin() && !a.no_sources() {
                    div class="wi-panel" { b { "Discovery · " (if feed.is_null() { "Unavailable" } else { "Fresh" }) }
                        @if let Some(at) = num(&feed["at"]) { br; small { (timestamp(at)) } }
                    }
                }
            },
            _ => {},
        }
    }
}
