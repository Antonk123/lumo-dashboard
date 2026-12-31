use crate::*;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use yaml_rust2::{
    Yaml, YamlLoader,
    parser::{Event, MarkedEventReceiver, Parser},
    scanner::Marker,
};

const FILE_LIMIT: usize = 512 * 1024;
const KEY_DEPTH_LIMIT: usize = 6;
const FILE_ERROR: &str =
    "Could not read this file. Use services.yaml under 512 KB without aliases.";
const EMPTY_FILE: &str = "No importable links found. Check the file format and links.";
const ALL: &str = "All";

#[derive(Default)]
pub struct State {
    homepage: bool,
    hidden: bool,
    draft: Option<Value>,
    files: Vec<Value>,
    message: String,
    loading: bool,
    query: String,
    filter: String,
    selected: Vec<Value>,
}

pub fn key_for(url: &str) -> String {
    let url = safe_url(url).unwrap_or_default();
    url.strip_suffix('/').unwrap_or(&url).to_owned()
}

// Match only the normalized endpoint. Names and source labels can change,
// and two services on the same host may differ only by port or path.
pub fn fingerprint(key: &str) -> String {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(key.as_bytes()) {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn known_urls(apps: &Value) -> HashSet<String> {
    let mut known = HashSet::new();
    for app in arr(apps) {
        known.insert(fingerprint(&key_for(s(&app["url"]))));
        if let Some(key) = app["discoveryKey"].as_str() {
            known.insert(key.to_owned());
        }
    }
    known
}

pub fn origin_on_edit(a: &App, app: &Value, next_url: &str) -> Option<String> {
    if let Some(key) = app["discoveryKey"].as_str() {
        return Some(key.to_owned());
    }
    let old = key_for(s(&app["url"]));
    if !a.admin() || old.is_empty() || old.contains(['?', '#']) || old == key_for(next_url) {
        return None;
    }
    // Login can expose the editor before discovery arrives. Only a confirmed
    // catalogue can rule out a legacy import before we replace its URL.
    if confirmed(a)
        && a.feed["state"] != "invalid"
        && let Some(apps) = a.feed["apps"].as_array()
        && apps.iter().all(|row| key_for(s(&row["url"])) != old)
    {
        return None;
    }
    Some(fingerprint(&old))
}

pub fn suggested(feed: &Value, data: &Value) -> Vec<Value> {
    let mut known = known_urls(&data["apps"]);
    known.extend(
        arr(&data["hiddenDiscovery"])
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned),
    );
    arr(&feed["apps"])
        .iter()
        .filter(|app| !known.contains(&fingerprint(&key_for(s(&app["url"])))))
        .cloned()
        .collect()
}

pub(super) fn description(status: &str) -> &'static str {
    match status {
        "up" => "Responding",
        "down" => "Not responding",
        "tls" => "TLS check failed",
        "protected" => "Sign-in required",
        "running" => "Container running",
        "stopped" => "Container stopped",
        "unknown" => "No check configured",
        _ => "Status unavailable",
    }
}

pub fn status_mark(status: &str, show_label: bool, source: bool) -> Markup {
    let label = description(status);
    if show_label {
        html! {
            small.app-status {
                span.signal data-status=(status) aria-hidden="true" {}
                @if source { "Source: " } (label)
            }
        }
    } else {
        html! {
            span.signal data-status=(status) aria-label=(label) title=(label) role="img" {}
        }
    }
}

fn source_name(source: &str) -> &str {
    match source {
        "Proxy" => "NPM",
        "Homepage" => "Homepage links",
        _ => source,
    }
}

fn whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000d}' | '\u{0020}' | '\u{00a0}' | '\u{1680}' |
        '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' |
        '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

fn homepage_url(raw: &str) -> Option<String> {
    let (scheme, address) = raw.split_once("://")?;
    let authority = address.split('/').next()?;
    if raw.encode_utf16().count() > 1024
        || !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || authority.is_empty()
        || authority.contains('@')
        || raw.contains(|c| matches!(c, '?' | '#' | '\\' | '{' | '}') || whitespace(c))
    {
        return None;
    }
    safe_url(raw)
}

#[derive(Default)]
struct FileCheck {
    documents: usize,
    aliases: bool,
}

impl MarkedEventReceiver for FileCheck {
    fn on_event(&mut self, event: Event, _: Marker) {
        match event {
            Event::DocumentStart => self.documents += 1,
            Event::Alias(_) => self.aliases = true,
            _ => {}
        }
    }
}

fn read_homepage(text: &str) -> Result<Vec<Value>, ()> {
    if text.len() > FILE_LIMIT {
        return Err(());
    }

    // Reject aliases before constructing a value tree. Quoted and commented
    // asterisks are ordinary text and unused anchors remain valid.
    let mut check = FileCheck::default();
    Parser::new_from_str(text)
        .load(&mut check, true)
        .map_err(|_| ())?;
    if check.aliases || check.documents > 1 {
        return Err(());
    }
    let documents = YamlLoader::load_from_str(text).map_err(|_| ())?;
    let mut apps = Vec::new();
    if let Some(root) = documents.first() {
        homepage_rows(root, "Imported", 0, &mut apps);
    }
    Ok(apps)
}

fn key_name(key: &Yaml) -> Option<String> {
    match key {
        Yaml::String(name) => Some(name.clone()),
        Yaml::Integer(number) => Some(number.to_string()),
        Yaml::Real(number) => key
            .as_f64()
            .filter(|n| n.is_finite())
            .map(|n| if n == 0.0 { "0".into() } else { n.to_string() })
            .or_else(|| Some(number.clone())),
        Yaml::Boolean(flag) => Some(flag.to_string()),
        Yaml::Null => Some(String::new()),
        Yaml::Array(_) | Yaml::Hash(_) => flow_key(key, KEY_DEPTH_LIMIT),
        _ => None,
    }
}

fn flow_key(node: &Yaml, remaining: usize) -> Option<String> {
    let (open, close, parts) = match node {
        Yaml::Array(items) => {
            let depth = remaining.checked_sub(1)?;
            let parts = items
                .iter()
                .map(|item| flow_key(item, depth))
                .collect::<Option<Vec<_>>>()?;
            ('[', ']', parts)
        }
        Yaml::Hash(fields) => {
            let depth = remaining.checked_sub(1)?;
            let parts = fields
                .iter()
                .map(|(key, value)| {
                    Some(format!(
                        "{}: {}",
                        flow_key(key, depth)?,
                        flow_key(value, depth)?
                    ))
                })
                .collect::<Option<Vec<_>>>()?;
            ('{', '}', parts)
        }
        Yaml::Null => return Some("null".into()),
        Yaml::Real(number) => return Some(number.clone()),
        Yaml::String(value) => {
            let quote = !matches!(Yaml::from_str(value), Yaml::String(_))
                || value.trim_matches(whitespace) != value.as_str()
                || value.starts_with(['#', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`'])
                || value.ends_with(':')
                || value.contains(": ")
                || value.contains(" #")
                || value.contains(['[', ']', '{', '}', ',', '\n', '\r', '\t'])
                || matches!(value.as_str(), "?" | "-")
                || value.starts_with("? ")
                || value.starts_with("- ");
            return Some(if quote {
                json!(value).to_string()
            } else {
                value.clone()
            });
        }
        _ => return key_name(node),
    };
    Some(if parts.is_empty() {
        format!("{open}{close}")
    } else {
        format!("{open} {} {close}", parts.join(", "))
    })
}

fn property_index(name: &str) -> Option<u32> {
    name.parse::<u32>()
        .ok()
        .filter(|index| *index != u32::MAX && index.to_string() == name)
}

fn homepage_rows(root: &Yaml, category: &str, depth: usize, apps: &mut Vec<Value>) {
    if depth > 6 {
        return;
    }
    let Some(groups) = root.as_vec() else {
        return;
    };
    for row in groups {
        let Some(fields) = row.as_hash() else {
            continue;
        };
        let mut entries = Vec::new();
        let mut positions = HashMap::new();
        for (key, body) in fields {
            if let Some(name) = key_name(key) {
                let position = *positions.entry(name.clone()).or_insert(entries.len());
                if position == entries.len() {
                    entries.push((name, body));
                } else {
                    entries[position].1 = body;
                }
            }
        }
        // JavaScript enumerates array-index property names ahead of other keys.
        entries.sort_by_key(|(name, _)| property_index(name).unwrap_or(u32::MAX));
        for (name, body) in entries {
            if apps.len() >= 500 {
                return;
            }
            if body.as_vec().is_some() {
                homepage_rows(body, &name, depth + 1, apps);
                continue;
            }
            let Some(url) = body["href"].as_str().and_then(homepage_url) else {
                continue;
            };
            let name_trimmed = name.trim_matches(whitespace);
            let category_trimmed = category.trim_matches(whitespace);
            if name_trimmed.is_empty()
                || name.encode_utf16().count() > 48
                || category_trimmed.is_empty()
                || category.encode_utf16().count() > 36
            {
                continue;
            }
            apps.push(json!({
                "name": name_trimmed, "url": url, "category": category_trimmed,
                "sources": ["Homepage"], "status": "unknown"
            }));
        }
    }
}

/// The server confirmed that no feed exists. One that has not loaded yet may still arrive.
fn no_feed(a: &App) -> bool {
    a.no_sources() && !a.feed.is_null()
}

/// Without a feed there is nothing to suggest, so open on the import, which works by itself.
pub fn init(a: &mut App) {
    a.discover.homepage = no_feed(a);
}

fn homepage(a: &App) -> bool {
    !a.admin() || a.discover.homepage
}

fn confirmed(a: &App) -> bool {
    !a.feed_pending && !a.feed_failed
}

fn locked(a: &App) -> bool {
    a.busy || a.discover.loading || (!homepage(a) && !confirmed(a))
}

type Row<'a> = (String, &'a Value);

struct Review<'a> {
    all: Vec<Row<'a>>,
    chosen: Vec<Row<'a>>,
    sources: Vec<&'a str>,
    filter: &'a str,
}

fn review(a: &App) -> Review<'_> {
    let mut known = known_urls(&a.data["apps"]);
    if !homepage(a) {
        known.extend(
            arr(&a.data["hiddenDiscovery"])
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned),
        );
    }
    let pool = if homepage(a) {
        &a.discover.files
    } else {
        arr(&a.feed["apps"])
    };
    let mut unique = HashMap::new();
    let mut all = Vec::new();
    let mut sources = vec![ALL];
    for app in pool {
        let key = key_for(s(&app["url"]));
        if key.is_empty() || known.contains(&fingerprint(&key)) || unique.contains_key(&key) {
            continue;
        }
        for source in arr(&app["sources"]).iter().filter_map(Value::as_str) {
            if !sources.contains(&source) {
                sources.push(source);
            }
        }
        unique.insert(key.clone(), app);
        all.push((key, app));
    }

    let mut chosen = Vec::new();
    for before in &a.discover.selected {
        let key = key_for(s(&before["url"]));
        if let Some(&app) = unique.get(&key)
            && ["url", "name", "category"]
                .into_iter()
                .all(|field| app[field] == before[field])
        {
            chosen.push((key, app));
        }
    }
    let filter = a.discover.filter.as_str();
    let filter = if sources.contains(&filter) {
        filter
    } else {
        ALL
    };
    Review {
        all,
        chosen,
        sources,
        filter,
    }
}

fn reconcile(a: &mut App) {
    let review = review(a);
    let selected = review
        .chosen
        .into_iter()
        .map(|(_, app)| app.clone())
        .collect();
    let filter = review.filter.to_owned();
    a.discover.selected = selected;
    a.discover.filter = filter;
}

pub fn refreshed(a: &mut App) {
    // Failed and pending polls leave the last confirmed review available.
    if confirmed(a) && !homepage(a) {
        reconcile(a);
    }
}

fn clear_file_review(state: &mut State) {
    state.files.clear();
    state.message.clear();
    state.query.clear();
    state.selected.clear();
    state.filter.clear();
}

pub(super) fn guessed_icon(name: &str) -> String {
    let key = crate::library::guess(name);
    if key.is_empty() { "globe".into() } else { key }
}

pub(super) fn draft(a: &App) -> Option<&Value> {
    a.discover.draft.as_ref()
}

// Revalidate the exact reviewed row, not just its name, after every refresh.
pub(super) fn current_draft(a: &App) -> Option<&Value> {
    let row = draft(a)?;
    if locked(a) {
        return None;
    }
    review(a)
        .all
        .into_iter()
        .map(|(_, item)| item)
        .find(|item| {
            ["url", "name", "category"]
                .iter()
                .all(|field| item[*field] == row[*field])
        })
}

pub(super) fn from_feed(a: &App) -> bool {
    a.admin() && !homepage(a) && draft(a).is_some()
}

fn hidden(a: &App) -> Markup {
    let rows = arr(&a.data["hiddenDiscovery"]);
    let catalogue: HashMap<_, _> = arr(&a.feed["apps"])
        .iter()
        .map(|row| (fingerprint(&key_for(s(&row["url"]))), row))
        .collect();
    html! {
        p { "Hidden only on your dashboard. Restoring a suggestion does not add an app." }
        @if rows.is_empty() { p { "No hidden suggestions." } }
        div.candidates {
            @for key in rows.iter().filter_map(Value::as_str) {
                @let row = catalogue.get(key);
                @let name = row.map_or("Unavailable suggestion", |app| s(&app["name"]));
                div.discover-row {
                    span.details { b { (name) } @if let Some(row) = row { small { (s(&row["url"])) } } }
                    button type="button" data-act="discover-restore" data-id=(key) disabled[a.busy]
                        aria-label=(format!("Restore {name}")) { "Restore" }
                }
            }
        }
    }
}

fn review_action(a: &mut App, e: &Action) -> Effect {
    if e.kind != "click" || a.busy {
        return Effect::None;
    }
    match e.name.as_str() {
        "discover-back" => {
            a.panel = "Discover".into();
            a.discover.draft = None;
            a.error.clear();
            a.editors = Default::default();
        }
        "discover-hide" if from_feed(a) => {
            if let Some(row) = current_draft(a) {
                let mut keys = arr(&a.data["hiddenDiscovery"]).to_vec();
                if keys.len() >= 512 {
                    a.error = "Restore a hidden suggestion before hiding another.".into();
                    return Effect::None;
                }
                keys.push(json!(fingerprint(&key_for(s(&row["url"])))));
                return Effect::Save(json!({"hiddenDiscovery": keys}), true);
            }
        }
        "discover-link" if from_feed(a) && current_draft(a).is_some() => {
            a.panel = "Link existing app".into();
            a.error.clear();
        }
        "discover-cancel-link" => a.panel = "Review app".into(),
        "discover-connect" if from_feed(a) && a.panel == "Link existing app" => {
            if let Some(row) = current_draft(a) {
                let mut apps = arr(&a.data["apps"]).to_vec();
                if let Some(app) = apps.iter_mut().find(|app| app["id"] == e.id) {
                    app["discoveryKey"] = json!(fingerprint(&key_for(s(&row["url"]))));
                    return Effect::Save(json!({"apps": apps}), true);
                }
            }
        }
        _ => {}
    }
    Effect::None
}

pub(super) fn link_panel(a: &App) -> Markup {
    html! {
        @if a.busy {
            p role="status" { "Saving…" }
        } @else if let Some(row) = current_draft(a) {
            p { "Use " b { (s(&row["name"])) } " as the discovery source. This replaces any previous link, not the saved URL, group or favorites." }
            small { (s(&row["url"])) }
            @for app in arr(&a.data["apps"]) {
                @let name = s(&app["name"]);
                div.discover-row {
                    span.details { b { (name) } small { (s(&app["url"])) } }
                    button type="button" data-act="discover-connect" data-id=(s(&app["id"]))
                        aria-label=(format!("Link {name}")) disabled[a.busy] { "Link" }
                }
            }
        } @else { p { "Refresh and review the suggestion again." } }
        button disabled[a.busy] data-act="discover-cancel-link" { "Back to review" }
    }
}

pub fn handle(a: &mut App, e: &Action) -> Effect {
    if matches!(a.panel.as_str(), "Review app" | "Link existing app") {
        return review_action(a, e);
    }
    if a.panel != "Discover" {
        return Effect::None;
    }
    match (e.name.as_str(), e.kind.as_str()) {
        ("discover-tab", "click") if a.admin() && !a.busy && !a.discover.loading => {
            let home = match e.id.as_str() {
                "Suggested" | "Hidden" => false,
                "Homepage" => true,
                _ => return Effect::None,
            };
            if a.discover.homepage != home || a.discover.hidden != (e.id == "Hidden") {
                a.discover.hidden = e.id == "Hidden";
                a.discover.homepage = home;
                a.discover.selected.clear();
                a.discover.query.clear();
                a.discover.filter.clear();
            }
        }
        ("discover-restore", "click") if a.admin() && a.discover.hidden && !a.busy => {
            let mut keys = arr(&a.data["hiddenDiscovery"]).to_vec();
            if keys.iter().any(|key| key == &e.id) {
                keys.retain(|key| key != &e.id);
                return Effect::Save(json!({"hiddenDiscovery":keys}), false);
            }
        }
        ("discover-edit", "click") if !locked(a) && !a.discover.hidden => {
            if let Some((_, app)) = review(a).all.into_iter().find(|(key, _)| key == &e.id) {
                a.discover.draft = Some(app.clone());
                a.panel = "Review app".into();
                a.error.clear();
                editors::init(a);
            }
        }
        ("discover-file-start", "change") if homepage(a) && !a.busy && !a.discover.loading => {
            clear_file_review(&mut a.discover);
            a.discover.loading = true;
        }
        ("discover-file-error", "change") if homepage(a) && !a.busy => {
            clear_file_review(&mut a.discover);
            a.discover.loading = false;
            a.discover.message = FILE_ERROR.into();
        }
        ("discover-file", "change") if homepage(a) && !a.busy && !e.extra.is_empty() => {
            clear_file_review(&mut a.discover);
            a.discover.loading = false;
            match read_homepage(&e.value) {
                Ok(files) if files.is_empty() => a.discover.message = EMPTY_FILE.into(),
                Ok(files) => a.discover.files = files,
                Err(()) => a.discover.message = FILE_ERROR.into(),
            }
        }
        ("discover-refresh", "click")
            if !homepage(a) && !a.feed_pending && !a.discover.loading && !a.busy =>
        {
            return Effect::Feed;
        }
        ("discover-query", "input") => a.discover.query.clone_from(&e.value),
        ("discover-filter", "click") if !homepage(a) => {
            if review(a).sources.contains(&e.id.as_str()) {
                a.discover.filter.clone_from(&e.id);
            }
        }
        ("discover-clear", "click") if !a.busy => a.discover.selected.clear(),
        ("discover-toggle", "click") if !locked(a) => {
            reconcile(a);
            let review = review(a);
            if let Some((_, app)) = review.all.iter().find(|(key, _)| key == &e.id) {
                if let Some(position) = review.chosen.iter().position(|(key, _)| key == &e.id) {
                    a.discover.selected.remove(position);
                } else {
                    let app = (*app).clone();
                    a.discover.selected.push(app);
                }
            }
        }
        ("discover-add", "click") if !locked(a) => {
            reconcile(a);
            if !a.discover.selected.is_empty() {
                let mut apps = arr(&a.data["apps"]).to_vec();
                apps.extend(a.discover.selected.iter().map(|app| {
                    let name = s(&app["name"]);
                    json!({
                        "name": name, "category": app["category"], "url": app["url"],
                        "icon": guessed_icon(name), "description": "", "id": uid(),
                        "discoveryKey": fingerprint(&key_for(s(&app["url"])))
                    })
                }));
                return Effect::Save(json!({"apps": apps}), true);
            }
        }
        _ => {}
    }
    Effect::None
}

fn matches_row(app: &Value, source: &str, query: &str) -> bool {
    (source == ALL || arr(&app["sources"]).iter().any(|entry| entry == source))
        && [s(&app["name"]), s(&app["category"]), s(&app["url"])]
            .join(" ")
            .to_lowercase()
            .contains(query)
}

fn feed_time(at: f64) -> String {
    chrono::DateTime::from_timestamp_millis(at as i64)
        .map(|date| {
            date.with_timezone(&chrono::Local)
                .format("%H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| "Invalid Date".into())
}

fn refresh_icon(pending: bool) -> Markup {
    let icon = icon("RefreshCw");
    if !pending {
        return icon;
    }
    let svg = icon.into_string();
    let svg = if svg.contains(" class=\"") {
        svg.replacen(" class=\"", " class=\"spin ", 1)
    } else {
        svg.replacen("<svg", "<svg class=\"spin\"", 1)
    };
    maud::PreEscaped(svg)
}

fn homepage_intro(a: &App, count: usize) -> Markup {
    let state = &a.discover;
    let status = if state.loading {
        "Reading file…".into()
    } else if !state.message.is_empty() {
        state.message.clone()
    } else if state.files.is_empty() {
        String::new()
    } else if count == 0 {
        "All importable links are already on your dashboard.".into()
    } else {
        let noun = if count == 1 { "link" } else { "links" };
        format!("{count} new {noun}. Existing URLs and duplicates are hidden.")
    };
    html! {
        p { "Moving from the Homepage dashboard? Choose its services.yaml. Parsing stays in this browser. Widgets, credentials, query strings and fragments are excluded. Review each address before adding it." }
        label.file {
            (icon("FileUp"))
            "Choose services.yaml"
            input aria-label="Homepage file" type="file" accept=".yaml,.yml" disabled[a.busy || state.loading] data-act="discover-file";
        }
        small role="status" { (status) }
    }
}

fn suggestions_intro(a: &App, review: &Review<'_>, current_feed: bool) -> Markup {
    if no_feed(a) {
        return html! {
            p { "Suggestions need an optional data source, which is not set up. Lumo never scans your network. " (sources_guide()) }
            button.primary type="button" disabled[a.busy] data-act="discover-tab" data-id="Homepage" {
                (icon("FileUp")) "Import from Homepage"
            }
        };
    }
    let count = review.all.len();
    let at = a.feed["at"].as_f64().filter(|at| *at != 0.0);
    let confirmed = confirmed(a);
    let status = if let Some(at) = at {
        let label = if !confirmed {
            "Last confirmed"
        } else if current_feed {
            "Updated"
        } else {
            "Stale"
        };
        format!("{label} · {}", feed_time(at))
    } else if confirmed {
        "No connected feed".into()
    } else {
        "No confirmed suggestions".into()
    };
    html! {
        div.feed-info {
            div {
                b { (count) " new " @if count == 1 { "app" } @else { "apps" } }
                small { (status) }
            }
            button type="button" aria-label=(if a.feed_failed && !a.feed_pending { "Retry suggestions" } else { "Refresh suggestions" })
                disabled[a.feed_pending || a.discover.loading || a.busy] data-act="discover-refresh" {
                (refresh_icon(a.feed_pending))
                @if a.feed_failed && !a.feed_pending { "Retry" }
            }
        }
        @if a.feed_pending {
            p role="status" { "Refreshing suggestions…" }
        } @else if a.feed_failed {
            p role="alert" { "Could not refresh suggestions. Retry before adding suggested apps." }
        } @else if at.is_none() {
            p { "Connect an operator feed or import a Homepage file. Nothing is scanned from your browser." }
        } @else if count == 0 {
            p { "All caught up. New services will appear here." }
        } @else {
            p { "Edit before adding, link an existing app or select with +." }
        }
        @if count > 0 {
            div.source-filter {
                @for source in &review.sources {
                    button type="button" aria-label=(format!("Filter: {}", source_name(source))) aria-pressed=(*source == review.filter)
                        data-act="discover-filter" data-id=(source) {
                        (source_name(source))
                    }
                }
            }
        }
    }
}

fn candidate(row: &Row<'_>, chosen: &[Row<'_>], is_locked: bool, status: Option<&str>) -> Markup {
    let (key, app) = row;
    let name = s(&app["name"]);
    let url = s(&app["url"]);
    let sources = arr(&app["sources"])
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    let on = chosen.iter().any(|(id, _)| id == key);
    let aria_description = [s(&app["category"]), url]
        .into_iter()
        .chain(status.map(description))
        .chain(sources.iter().copied())
        .collect::<Vec<_>>()
        .join(" · ");
    html! {
        div.discover-row {
        button.candidate type="button" aria-label=(format!("Select {name}")) aria-description=(aria_description)
            aria-pressed=(on) disabled[is_locked] data-act="discover-toggle" data-id=(key) {
            (symbol(&guessed_icon(name)))
            span.details {
                b { (name) }
                small { (url) }
                small {
                    @if let Some(status) = status { (status_mark(status, false, false)) (description(status)) " · " }
                    (sources.join(" + "))
                }
            }
            span.pick { (icon(if on { "Check" } else { "Plus" })) }
        }
        button.review-edit type="button" disabled[is_locked] aria-label=(format!("Edit {name}"))
            data-act="discover-edit" data-id=(key) { "Edit" }
        }
    }
}

pub fn render(a: &App) -> Markup {
    let is_homepage = homepage(a);
    let is_hidden = a.admin() && a.discover.hidden;
    let current_feed = !is_homepage && confirmed(a) && fresh(&a.feed);
    let is_locked = locked(a);
    let review = review(a);
    let search = a.discover.query.trim_matches(whitespace).to_lowercase();
    let filtered = review
        .all
        .iter()
        .filter(|(_, app)| matches_row(app, review.filter, &search))
        .collect::<Vec<_>>();
    let outside = review
        .chosen
        .iter()
        .filter(|(_, app)| !matches_row(app, review.filter, &search))
        .collect::<Vec<_>>();
    let count = review.chosen.len();
    html! {
        div.discover {
            @if a.admin() {
                div.tabs {
                    button type="button" disabled[a.discover.loading || a.busy] aria-pressed=(!is_homepage && !is_hidden)
                        data-act="discover-tab" data-id="Suggested" { "Suggested" }
                    button type="button" disabled[a.discover.loading || a.busy] aria-pressed=(is_hidden)
                        data-act="discover-tab" data-id="Hidden" { "Hidden" }
                    button type="button" disabled[a.discover.loading || a.busy] aria-pressed=(is_homepage)
                        data-act="discover-tab" data-id="Homepage" { "Import Homepage" }
                }
            }
            @if is_hidden { (hidden(a)) } @else {
            @if is_homepage {
                (homepage_intro(a, review.all.len()))
            } @else {
                (suggestions_intro(a, &review, current_feed))
            }
            @if !review.all.is_empty() {
                div.find {
                    (icon("Search"))
                    input aria-label="Filter suggestions" placeholder="Filter by app or address"
                        value=(a.discover.query) data-act="discover-query";
                }
            }
            @if !outside.is_empty() {
                p { "Selected apps outside the filter are still included." }
            }
            div.candidates {
                @for row in outside.iter().chain(&filtered) {
                    // Links from a file are never checked, so they have no status to report.
                    @let status = (!is_homepage).then(|| if current_feed { s(&row.1["status"]) } else { "unavailable" });
                    (candidate(row, &review.chosen, is_locked, status))
                }
                @if !review.all.is_empty() && filtered.is_empty() {
                    p { "No results. Try a different filter." }
                }
            }
            @if !review.all.is_empty() {
                div.selection {
                    button type="button" disabled[a.busy || count == 0] data-act="discover-clear" { "Clear" }
                    button.primary type="button" disabled[is_locked || count == 0] data-act="discover-add" {
                        "Add " (count) " " @if count == 1 { "app" } @else { "apps" }
                    }
                }
            }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, host: &str, source: &str) -> Value {
        json!({
            "name": name, "url": format!("https://{host}.example.test/"), "category": "Tools",
            "sources": [source], "status": "up"
        })
    }

    fn panel() -> App {
        let mut a = App {
            user: json!({"role": "admin"}),
            data: json!({"apps": []}),
            feed: json!({
                "at": now(), "state": "fresh",
                "apps": [app("Plex", "plex", "Proxy"), app("Build Queue", "queue", "Portainer")]
            }),
            ..App::default()
        };
        a.show("Discover", "");
        a
    }

    fn event(a: &mut App, name: &str, kind: &str, id: &str, value: &str) -> Effect {
        handle(
            a,
            &Action {
                name: format!("discover-{name}"),
                kind: kind.into(),
                id: id.into(),
                extra: "services.yaml".into(),
                value: value.into(),
                ..Action::default()
            },
        )
    }

    fn click(a: &mut App, name: &str, id: &str) -> Effect {
        event(a, name, "click", id, "")
    }

    fn choose(a: &mut App, host: &str) {
        click(a, "toggle", &format!("https://{host}.example.test"));
    }

    #[test]
    fn homepage_reads_nested_and_flat_formats_and_projects_safe_fields() {
        let yaml = r#"
- " Media ":
    - " Jellyfin ":
        href: HTTPS://TV.EXAMPLE.TEST:443
        widget: { key: ignored }
    - Gallery:
        - Photos: &photos { href: "https://photos.example.test/a@b" }
        - Bad: { href: "https://example.test/?q=1" }
        - Bad fragment: { href: "https://example.test/#x" }
        - Bad credentials: { href: "https://name:pass@example.test/" }
        - Bad braces: { href: "https://example.test/{zone}" }
        - Bad spacing: { href: "https://example.test/a b" }
        - Bad slash: { href: 'https://example.test/a\b' }
        - Bad scheme: { href: "ftp://example.test" }
        - Bad relative: { href: "/help" }
        - Bad type: { href: 3 }
- "Wiki * examples": { href: https://wiki.example.test }
"#;
        let apps = read_homepage(yaml).unwrap();
        assert_eq!(
            apps,
            [
                json!({"name":"Jellyfin","url":"https://tv.example.test/","category":"Media","sources":["Homepage"],"status":"unknown"}),
                json!({"name":"Photos","url":"https://photos.example.test/a@b","category":"Gallery","sources":["Homepage"],"status":"unknown"}),
                json!({"name":"Wiki * examples","url":"https://wiki.example.test/","category":"Imported","sources":["Homepage"],"status":"unknown"}),
            ]
        );
    }

    #[test]
    fn homepage_rejects_bad_yaml_aliases_duplicate_keys_and_large_files() {
        for text in [
            "- { Base: &base {href: https://example.test}, Clone: *base }",
            "- { Example: {href: https://example.test}, Example: {href: https://another.example.test} }",
            "---\n[]\n---\n[]",
            "- Something: [",
        ] {
            assert!(read_homepage(text).is_err(), "{text}");
        }
        let mut text = "[] #".to_owned();
        text.push_str(&" ".repeat(FILE_LIMIT - text.len()));
        assert!(read_homepage(&text).unwrap().is_empty());
        text.push(' ');
        assert!(read_homepage(&text).is_err());
        assert!(read_homepage("").unwrap().is_empty());
        assert!(read_homepage("title: Services").unwrap().is_empty());
    }

    #[test]
    fn homepage_formats_collection_keys_and_skips_overdeep_keys() {
        let yaml = r#"
- ? [a, b]
  : {href: https://list.example.test}
- ? {a: 2, b: 3}
  : {href: https://map.example.test}
- ? {tools: [tabs, true, null, "4"]}
  : [{Portal: {href: https://portal.example.test}}]
- ? [[[[[[ok]]]]]]
  : {href: https://limit.example.test}
- ? [[[[[[[too-deep]]]]]]]
  : {href: https://deep.example.test}
"#;
        let apps = read_homepage(yaml).unwrap();
        let labels = apps
            .iter()
            .map(|app| (s(&app["name"]), s(&app["category"])))
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            [
                ("[ a, b ]", "Imported"),
                ("{ a: 2, b: 3 }", "Imported"),
                ("Portal", r#"{ tools: [ tabs, true, null, "4" ] }"#),
                ("[ [ [ [ [ [ ok ] ] ] ] ] ]", "Imported"),
            ]
        );
    }

    #[test]
    fn homepage_caps_import_depth_and_count_and_orders_numeric_keys() {
        let text = "- {123: {href: https://one.example.test}, 6: {href: https://six.example.test}}";
        let result = read_homepage(text).unwrap();
        assert_eq!(result[0]["name"], "6");
        assert_eq!(result[1]["name"], "123");

        let mut text = "- Inside: { href: https://inside.example.test }\n- Deeper:\n    - Outside: { href: https://outside.example.test }\n".to_owned();
        for level in 0..6 {
            text = format!(
                "- Group {level}:\n    {}\n",
                text.lines().collect::<Vec<_>>().join("\n    ")
            );
        }
        let result = read_homepage(&text).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0]["name"], "Inside");

        let mut text = String::new();
        for i in 0..501 {
            text.push_str(&format!(
                "- Example {i}: {{href: https://example.test/{i}}}\n"
            ));
        }
        let apps = read_homepage(&text).unwrap();
        assert_eq!(apps.len(), 500);
        assert_eq!(apps[499]["name"], "Example 499");
    }

    #[test]
    fn existing_shortcuts_keep_the_original_feed_key_across_multiple_edits() {
        let mut a = panel();
        a.data["apps"] = json!([{
            "id":"one", "url":"HTTPS://PLEX.example.test:443", "name":"Old",
            "icon":"globe", "category":"Tools", "description":""
        }]);
        for url in ["https://new.example.test/", "https://next.example.test/"] {
            a.show("Edit app", "one");
            let Effect::Save(change, true) = a.handle(&Action {
                name: "edit-app-save".into(),
                kind: "submit".into(),
                fields: json!({"url": url, "name": "Renamed"}),
                ..Action::default()
            }) else {
                panic!("expected app update");
            };
            a.data = change;
            assert_eq!(a.data["apps"][0]["id"], "one");
            assert_eq!(a.data["apps"][0]["url"], url);
            assert_eq!(suggested(&a.feed, &a.data), [a.feed["apps"][1].clone()]);
        }
        a.show("Discover", "");
        a.discover.homepage = true;
        a.discover.files = arr(&a.feed["apps"]).to_vec();
        assert_eq!(review(&a).all.len(), 1);
        assert_eq!(review(&a).all[0].1["name"], "Build Queue");
        let manual = json!({"url":"https://unrelated.example.test/", "name":"Plex"});
        assert_eq!(
            origin_on_edit(&a, &manual, "https://new.example.test/"),
            None
        );
    }

    #[test]
    fn catalogue_compares_normalized_urls_and_keeps_first_candidate() {
        let mut a = panel();
        a.data["apps"] = json!([{"url":"HTTPS://PLEX.EXAMPLE.TEST:443"}]);
        a.feed["apps"]
            .as_array_mut()
            .unwrap()
            .push(app("Duplicate", "queue", "Manual"));
        assert_eq!(
            key_for("HTTPS://PLEX.EXAMPLE.TEST:443"),
            "https://plex.example.test"
        );
        assert_eq!(suggested(&a.feed, &a.data).len(), 2);
        let review = review(&a);
        assert_eq!(review.all.len(), 1);
        assert_eq!(review.all[0].1["name"], "Build Queue");
        let body = render(&a).into_string();
        assert!(body.contains("aria-label=\"Select Build Queue\""));
        assert!(!body.contains("aria-label=\"Select Duplicate\""));
    }

    #[test]
    fn changing_tabs_resets_review_and_member_only_sees_homepage() {
        let mut a = panel();
        choose(&mut a, "plex");
        assert_eq!(review(&a).chosen.len(), 1);
        click(&mut a, "tab", "Homepage");
        assert!(matches!(click(&mut a, "add", ""), Effect::None));
        let input = "- Media:\n    - Imported Plex: { href: https://plex.example.test }\n";
        event(&mut a, "file-start", "change", "", "");
        assert!(render(&a).into_string().contains("Reading file…"));
        event(&mut a, "file", "change", "", input);
        choose(&mut a, "plex");
        click(&mut a, "tab", "Suggested");
        assert!(review(&a).chosen.is_empty());
        click(&mut a, "tab", "Homepage");
        assert_eq!(review(&a).all.len(), 1);
        assert!(review(&a).chosen.is_empty());

        a.user = json!({"role": "member"});
        a.show("Discover", "");
        let body = render(&a).into_string();
        assert!(body.contains("aria-label=\"Homepage file\""));
        assert!(!body.contains("data-act=\"discover-tab\""));
        assert!(!body.contains("Refresh suggestions"));
        event(&mut a, "file", "change", "", input);
        choose(&mut a, "plex");
        match click(&mut a, "add", "") {
            Effect::Save(change, true) => {
                assert_eq!(change["apps"][0]["name"], "Imported Plex");
                assert_eq!(change["apps"][0]["description"], "");
            }
            effect => panic!("unexpected effect: {effect:?}"),
        }
    }

    #[test]
    fn pending_and_failed_refreshes_keep_review_locked_until_success() {
        let mut a = panel();
        click(&mut a, "filter", "Portainer");
        choose(&mut a, "queue");
        for pending in [true, false] {
            a.feed_pending = pending;
            a.feed_failed = !pending;
            refreshed(&mut a);
            let body = render(&a).into_string();
            assert!(body.contains("Last confirmed"));
            assert!(body.contains(if pending {
                "Refreshing suggestions…"
            } else {
                "Retry suggestions"
            }));
            assert!(body.contains("aria-pressed=\"true\" disabled"));
            assert_eq!(review(&a).chosen.len(), 1);
            assert!(matches!(click(&mut a, "add", ""), Effect::None));
        }
        assert!(matches!(click(&mut a, "refresh", ""), Effect::Feed));
        a.feed_failed = false;
        refreshed(&mut a);
        assert!(matches!(click(&mut a, "add", ""), Effect::Save(_, true)));
    }

    #[test]
    fn refresh_removes_changed_and_vanished_shortcuts_and_resets_disappeared_source() {
        let mut a = panel();
        choose(&mut a, "plex");
        choose(&mut a, "queue");
        click(&mut a, "filter", "Portainer");

        a.feed["apps"] = json!([
            app("Plex", "plex", "Manual"),
            app("Fresh Portal", "portal", "Manual")
        ]);
        a.feed["apps"][0]["status"] = json!("down");
        refreshed(&mut a);
        let view = review(&a);
        assert_eq!(view.filter, ALL);
        assert_eq!(view.chosen.len(), 1);
        assert_eq!(view.chosen[0].1["status"], "down");

        a.feed["apps"] = json!([
            app("New Plex title", "plex", "Manual"),
            app("Build Queue", "queue", "Portainer")
        ]);
        refreshed(&mut a);
        assert!(review(&a).chosen.is_empty());
        assert!(matches!(click(&mut a, "add", ""), Effect::None));
    }

    #[test]
    fn search_keeps_outside_choices_reviewable_and_adds_in_selection_order() {
        let mut a = panel();
        choose(&mut a, "queue");
        choose(&mut a, "plex");
        click(&mut a, "filter", "Portainer");
        event(&mut a, "query", "input", "", "nothing matches");
        let body = render(&a).into_string();
        assert!(body.contains("No results. Try a different filter."));
        assert!(body.contains("Selected apps outside the filter are still included."));
        assert!(body.contains("aria-label=\"Select Build Queue\""));
        assert!(body.contains("aria-label=\"Select Plex\""));
        assert!(
            matches!(click(&mut a, "add", ""), Effect::Save(change, true)
            if change["apps"][0]["name"] == "Build Queue" && change["apps"][1]["name"] == "Plex")
        );
    }
}
