use crate::discover::{fingerprint, key_for, status_mark, suggested};
use crate::*;
use maud::{Markup, PreEscaped, html};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct State {
    category: Option<String>,
    list: bool,
    pub load_error: String,
}

pub fn handle(a: &mut App, event: &Action) -> Effect {
    if event.kind != "click" {
        return Effect::None;
    }
    reconcile(a);
    match event.name.as_str() {
        "board-go" => go(a, &event.id),
        "board-show" => {
            a.show(&event.id, &event.extra);
            Effect::None
        }
        "board-favorite" => favorite(a, &event.id),
        "board-category" => {
            a.board.category = (!event.id.is_empty()).then(|| event.id.clone());
            Effect::None
        }
        "board-layout" => {
            a.board.list = !a.board.list;
            Effect::None
        }
        "board-reload" => {
            #[cfg(target_arch = "wasm32")]
            if let Some(window) = web_sys::window() {
                let _ = window.location().reload();
            }
            Effect::None
        }
        _ => Effect::None,
    }
}

pub fn go(a: &mut App, page: &str) -> Effect {
    if !matches!(page, "home" | "apps" | "favorites" | "settings") {
        return Effect::None;
    }
    if page != "home" && matches!(a.page.as_str(), "" | "home") {
        a.deck.reset_view();
    }
    if page == "settings" || a.page == "settings" {
        crate::attention::cancel_settings(a);
    }
    if page == "settings" {
        a.settings = Default::default();
    }
    a.page = page.to_owned();
    a.error.clear();
    a.board.category = None;

    #[cfg(target_arch = "wasm32")]
    if let Some(window) = web_sys::window() {
        window.scroll_to_with_x_and_y(0.0, 0.0);
    }
    if page == "settings" {
        Effect::Focus("#settings-heading".to_owned())
    } else {
        Effect::None
    }
}

pub fn reconcile(a: &mut App) {
    if active_category(a).is_none() {
        a.board.category = None;
    }
}

pub fn favorite(a: &mut App, id: &str) -> Effect {
    if a.busy || !arr(&a.data["apps"]).iter().any(|app| s(&app["id"]) == id) {
        return Effect::None;
    }
    let mut favorites = arr(&a.data["favorites"]).to_vec();
    if let Some(index) = favorites.iter().position(|pin| s(pin) == id) {
        favorites.remove(index);
    } else if favorites.len() >= 8 {
        a.error = "Remove a favorite to make room for another.".to_owned();
        return Effect::None;
    } else {
        favorites.push(json!(id));
    }
    Effect::Save(json!({ "favorites": favorites }), false)
}

fn active_category(a: &App) -> Option<&str> {
    a.board.category.as_deref().filter(|category| {
        arr(&a.data["apps"])
            .iter()
            .any(|app| s(&app["category"]) == *category)
    })
}

pub fn categories(apps: &[Value]) -> Vec<&str> {
    let mut seen = HashSet::new();
    let mut categories: Vec<_> = apps
        .iter()
        .map(|app| s(&app["category"]))
        .filter(|category| seen.insert(*category))
        .collect();
    sort_categories(&mut categories);
    categories
}

#[cfg(not(target_arch = "wasm32"))]
fn sort_categories(categories: &mut [&str]) {
    categories.sort_by(|first, second| {
        first
            .to_lowercase()
            .cmp(&second.to_lowercase())
            .then_with(|| second.cmp(first))
    });
}

#[cfg(target_arch = "wasm32")]
fn sort_categories(categories: &mut [&str]) {
    use js_sys::{Array, Intl::Collator, Object};
    use wasm_bindgen::JsValue;

    let compare = Collator::new(&Array::new(), &Object::new()).compare();
    categories.sort_by(|first, second| {
        let result = compare
            .call2(
                &JsValue::UNDEFINED,
                &JsValue::from_str(first),
                &JsValue::from_str(second),
            )
            .ok()
            .and_then(|value| value.as_f64())
            .unwrap_or_default();
        result
            .partial_cmp(&0.0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

fn app_statuses(a: &App) -> HashMap<String, &str> {
    if a.admin() && !a.feed_failed && fresh(&a.feed) {
        arr(&a.feed["apps"])
            .iter()
            .map(|app| (fingerprint(&key_for(s(&app["url"]))), s(&app["status"])))
            .collect()
    } else {
        HashMap::new()
    }
}

fn is_pinned(a: &App, id: &str) -> bool {
    arr(&a.data["favorites"]).iter().any(|pin| s(pin) == id)
}

pub fn app_row(a: &App, app: &Value) -> Markup {
    row(a, app, &app_statuses(a))
}

pub fn settings_app_row(a: &App, app: &Value) -> Markup {
    let id = s(&app["id"]);
    let name = s(&app["name"]);
    let pinned = is_pinned(a, id);
    let star_label = format!("{} {name}", if pinned { "Unfavorite" } else { "Favorite" });
    html! {
        div class="settings-app" {
            div class="settings-app-summary" {
                (symbol(library::app_icon(app)))
                div {
                    strong { (name) }
                    small { (url_hostname(s(&app["url"]))) " · " (s(&app["category"])) }
                }
            }
            button class=(if pinned { "bare starred" } else { "bare " }) aria-label=(star_label)
                aria-pressed=(pinned) disabled[a.busy] data-act="board-favorite" data-id=(id) {
                (icon("Star"))
            }
            button aria-label=(format!("Edit {name}")) disabled[a.busy]
                data-act="board-show" data-id="Edit app" data-extra=(id) {
                "Edit"
            }
        }
    }
}

fn row(a: &App, app: &Value, statuses: &HashMap<String, &str>) -> Markup {
    let id = s(&app["id"]);
    let name = s(&app["name"]);
    let raw_url = s(&app["url"]);
    let description = s(&app["description"]);
    let pinned = is_pinned(a, id);
    let star_label = format!("{} {name}", if pinned { "Unfavorite" } else { "Favorite" });
    html! {
        article {
            a href=[safe_url(raw_url)] target="_blank" rel="noopener noreferrer" {
                (symbol(library::app_icon(app)))
                div {
                    b { (name) }
                    small {
                        @if description.is_empty() {
                            (url_hostname(raw_url))
                        } @else {
                            (description)
                        }
                    }
                    @if a.admin() && !a.no_sources() {
                        @let target = fingerprint(&key_for(raw_url));
                        @let direct = statuses.get(&target).copied();
                        @let key = s(&app["discoveryKey"]);
                        @let linked = statuses.get(key).copied().filter(|_| key != target);
                        @let checked = direct.filter(|status| *status != "unknown");
                        @let fallback = if a.feed_failed || !fresh(&a.feed) { "unavailable" } else { "unknown" };
                        (status_mark(checked.or(linked).unwrap_or(fallback), true, checked.is_none() && linked.is_some()))
                    }
                }
            }
            button aria-label=(star_label) disabled[a.busy] class=(if pinned { "starred" } else { "" })
                data-act="board-favorite" data-id=(id) {
                (icon("Star"))
            }
            button aria-label=(format!("Edit {name}")) data-act="board-show" data-id="Edit app" data-extra=(id) {
                (icon("Pencil"))
            }
        }
    }
}

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn clock_labels(timestamp: f64) -> (String, String) {
    #[cfg(target_arch = "wasm32")]
    let (hour, minute, weekday, day, month) = {
        let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(timestamp));
        (
            date.get_hours(),
            date.get_minutes(),
            date.get_day(),
            date.get_date(),
            date.get_month(),
        )
    };

    #[cfg(not(target_arch = "wasm32"))]
    let (hour, minute, weekday, day, month) = {
        use chrono::{DateTime, Datelike, Local, Timelike};
        let date = DateTime::from_timestamp_millis(timestamp as i64)
            .unwrap_or_default()
            .with_timezone(&Local);
        (
            date.hour(),
            date.minute(),
            date.weekday().num_days_from_sunday(),
            date.day(),
            date.month0(),
        )
    };

    (
        format!("{hour:02}:{minute:02}"),
        format!(
            "{} {day} {}",
            WEEKDAYS[weekday as usize], MONTHS[month as usize]
        ),
    )
}

fn header(username: &str, loaded: bool, settings: bool) -> Markup {
    let initials: String = username
        .chars()
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    html! {
        header {
            button class="brand" data-act="board-go" data-id="home" {
                img class="logo" src="/fold-dark.svg" alt="Lumo";
            }
            @if loaded {
                button class="search" data-act="board-show" data-id="Search" {
                    (icon("Search"))
                    span { "Search apps and services…" } " " kbd { "⌘ K" }
                }
            }
            div class="actions" {
                @if loaded {
                    button class="widgetBtn" data-act="board-show" data-id="Widgets" {
                        (icon("Grid2X2")) "Widgets"
                    }
                    button class="settings-trigger" aria-label="Settings"
                        aria-current=[settings.then_some("page")] data-act="board-go" data-id="settings" {
                        (icon("Settings")) span { "Settings" }
                    }
                }
                button class="user" aria-label="Account" aria-description=(username)
                    data-act="board-show" data-id="Account" {
                    span { (initials) }
                    b { (username) }
                    (icon("ChevronDown"))
                }
            }
        }
    }
}

fn spinner() -> Markup {
    let mut svg = icon("LoaderCircle").into_string();
    if let Some(end) = svg.find('>') {
        if let Some(class) = svg[..end].find("class=\"") {
            svg.insert_str(class + "class=\"".len(), "spin ");
        } else {
            svg.insert_str(end, " class=\"spin\"");
        }
    }
    PreEscaped(svg)
}

fn nav(page: &str) -> Markup {
    html! {
        nav {
            @for (id, label, glyph) in [
                ("home", "Home", "House"),
                ("apps", "Apps", "LayoutGrid"),
                ("favorites", "Favorites", "Star"),
                ("search", "Search", "Search"),
            ] {
                @if id == "search" {
                    button class="" data-act="board-show" data-id="Search" { (icon(glyph)) (label) }
                } @else {
                    button class=(if page == id { "on" } else { "" }) data-act="board-go" data-id=(id) {
                        (icon(glyph)) (label)
                    }
                }
            }
        }
    }
}

fn favorites_dock(pins: &[&Value]) -> Markup {
    html! {
        section {
            div class="between" {
                h2 { "Favorites" }
                button data-act="board-show" data-id="Favorites" { (icon("Settings2")) "Edit" }
            }
            div class="dock" {
                @for app in pins {
                    a href=[safe_url(s(&app["url"]))] target="_blank" rel="noopener noreferrer" {
                        (symbol(library::app_icon(app))) span { (s(&app["name"])) }
                    }
                }
            }
        }
    }
}

fn empty_catalog(favorites: bool) -> Markup {
    html! {
        div class="empty" {
            div class="stack" { (symbol("photos")) (symbol("home")) (symbol("film")) }
            @if favorites {
                h3 { "No favorites yet" }
                p { "Use the star beside an app to pin it here." }
                button class="primary" data-act="board-go" data-id="apps" {
                    "Browse apps" (icon("ChevronRight"))
                }
            } @else {
                h3 { "Add your first app" }
                p { "Start with a service you use every day. Add its address, then pin it with the star." }
                button class="primary" data-act="board-show" data-id="New app" {
                    "Add a shortcut" (icon("ChevronRight"))
                }
            }
        }
    }
}

/// A group's apps, in the dashboard's app order.
pub fn members<'a>(apps: &'a [Value], group: &'a Value) -> impl Iterator<Item = &'a Value> {
    let ids = arr(&group["items"]);
    apps.iter().filter(move |app| ids.contains(&app["id"]))
}

fn group_tile(group: &Value, apps: &[Value]) -> Markup {
    let items = arr(&group["items"]);
    let name = s(&group["name"]);
    html! {
        button class="appGroup" aria-label=(format!("Open group {name}"))
            data-act="board-show" data-id="App group" data-extra=(s(&group["id"])) {
            span class="groupMosaic" {
                @for app in members(apps, group).take(4) {
                    (symbol(library::app_icon(app)))
                }
            }
            span {
                b { (name) }
                small { (items.len()) " " (if items.len() == 1 { "app" } else { "apps" }) }
            }
            (icon("ChevronRight"))
        }
    }
}

fn catalog(a: &App, apps: &[Value], pins: &[&Value]) -> Markup {
    let favorites = a.page == "favorites";
    let active = active_category(a);
    let categories = categories(apps);
    let groups = arr(&a.data["groups"]);
    let overview = active.is_none() && !favorites;
    let entries: Vec<_> = if favorites {
        pins.to_vec()
    } else {
        apps.iter()
            .filter(|app| active.is_none_or(|category| s(&app["category"]) == category))
            .collect()
    };
    html! {
        section class="catalog" {
            div class="between" {
                h2 { (if favorites { "Favorites" } else { "All apps" }) " " em { (entries.len()) } }
                div class="controls" {
                    @if !favorites && !apps.is_empty() && groups.len() < 32 {
                        button class="groupAdd" aria-label="New group" title="New group"
                            data-act="board-show" data-id="New group" {
                            (icon("FolderPlus")) span { "Group" }
                        }
                    }
                    button class="discover-btn" aria-label="Discover" data-act="board-show" data-id="Discover" {
                        (icon("Compass")) span { "Discover" }
                    }
                    button class="bare" aria-label=(if a.board.list { "Grid view" } else { "List view" })
                        data-act="board-layout" {
                        (icon(if a.board.list { "LayoutGrid" } else { "List" }))
                    }
                    button class="add" aria-label="Add app" data-act="board-show" data-id="New app" {
                        (icon("Plus")) span { "Add app" }
                    }
                }
            }
            @if !favorites && !categories.is_empty() {
                div class="filters" {
                    button aria-pressed=(active.is_none()) data-act="board-category" { "All" }
                    @for category in categories {
                        button aria-pressed=(active == Some(category)) data-act="board-category" data-id=(category) {
                            (category)
                        }
                    }
                }
            }
            @if entries.is_empty() {
                (empty_catalog(favorites))
            } @else {
                @let statuses = app_statuses(a);
                @let grouped: HashSet<_> = groups.iter().flat_map(|group| arr(&group["items"])).map(s).collect();
                div class=(if a.board.list { "grid list" } else { "grid " }) {
                    @if overview {
                        @for group in groups {
                            (group_tile(group, apps))
                        }
                    }
                    @for app in entries {
                        @if !overview || !grouped.contains(s(&app["id"])) {
                            (row(a, app, &statuses))
                        }
                    }
                }
            }
        }
    }
}

pub fn render(a: &App) -> Markup {
    let page = if a.page.is_empty() { "home" } else { &a.page };
    let home = page == "home";
    let settings = page == "settings";
    let loaded = a.data.is_object();
    let username = s(&a.user["username"]);
    html! {
        div class=(if home { "sky " } else { "sky short" }) {}
        main class="wrap" {
            @if !settings {
                h1 class="visually-hidden" {
                    (match page { "home" => "Dashboard", "favorites" => "Favorites", _ => "All apps" })
                }
            }
            (header(username, loaded, settings))
            @if a.panel.is_empty() && !a.error.is_empty() {
                p role="alert" { (a.error) }
            }
            @if loaded {
                @if a.admin() && (home || settings) {
                    div class=(if settings { "attention-host settings-attention" } else { "attention-host" }) {
                        (crate::attention::render(a))
                    }
                }
                @if settings {
                    (crate::settings::render(a))
                } @else {
                    @let apps = arr(&a.data["apps"]);
                    @let by_id: HashMap<_, _> = apps.iter().map(|app| (s(&app["id"]), app)).collect();
                    @let pins: Vec<_> = arr(&a.data["favorites"]).iter().filter_map(|id| by_id.get(s(id)).copied()).collect();
                    @if home {
                        @let (time, date) = clock_labels(now());
                        div class="clock" { div { (time) } p { (date) } }
                        (crate::deck::render(a))
                        @let waiting = if a.admin() && !a.feed_failed {
                            suggested(&a.feed, &a.data).len()
                        } else { 0 };
                        @if waiting > 0 {
                            button class="inbox" data-act="board-show" data-id="Discover" {
                                (icon("Compass"))
                                b { (waiting) " new " (if waiting == 1 { "app" } else { "apps" }) }
                                span { "Review suggestions" }
                                (icon("ChevronRight"))
                            }
                        }
                        @if !pins.is_empty() {
                            (favorites_dock(&pins))
                        }
                    }
                    (catalog(a, apps, &pins))
                }
            } @else if !a.board.load_error.is_empty() {
                p role="alert" { (a.board.load_error) }
                button data-act="board-reload" { "Reload" }
            } @else {
                (spinner())
            }
            footer { "Lumo " (s(&a.metrics["version"])) " · " (username) }
        }
        (nav(page))
    }
}
