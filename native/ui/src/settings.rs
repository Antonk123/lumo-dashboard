use crate::*;
use maud::{Markup, html};
use std::cmp::Ordering;
use std::collections::BTreeSet;

struct Section {
    id: &'static str,
    title: &'static str,
    description: &'static str,
    icon: &'static str,
}

const SECTIONS: &[Section] = &[
    Section {
        id: "apps",
        title: "Apps & groups",
        description: "Shortcuts, categories and favorites",
        icon: "AppWindow",
    },
    Section {
        id: "dashboard",
        title: "Dashboard",
        description: "Widgets, appearance, export and import",
        icon: "Grid2X2",
    },
    Section {
        id: "watchlist",
        title: "Watchlist",
        description: "Checks shown in Needs attention",
        icon: "Activity",
    },
    Section {
        id: "sources",
        title: "Sources",
        description: "Discovery and telemetry status",
        icon: "Database",
    },
    Section {
        id: "account",
        title: "Account",
        description: "Profile and sign-in options",
        icon: "CircleUserRound",
    },
];

const THEMES: &[(&str, &str, &str)] = &[
    ("dark", "Dark", "Moon"),
    ("light", "Light", "Sun"),
    ("system", "System", "Monitor"),
];

#[derive(Default)]
pub struct State {
    picked: Option<&'static str>,
    query: String,
    filter: String,
}

fn sections(admin: bool) -> impl Iterator<Item = &'static Section> {
    SECTIONS
        .iter()
        .filter(move |section| admin || section.id != "watchlist")
}

fn select_section(a: &mut App, next: Option<&'static str>) -> Effect {
    if a.settings.picked == Some("watchlist") && next != Some("watchlist") {
        crate::attention::cancel_settings(a);
    }
    a.settings.picked = next;
    let heading = if next.is_some() {
        "#settings-title"
    } else {
        "#settings-heading"
    };
    if next == Some("account") {
        return Effect::Account(heading.into());
    }
    Effect::Focus(heading.into())
}

/// Returns from an account dialog to where it was opened.
#[cfg(target_arch = "wasm32")]
pub fn done(a: &mut App, notice: &str) {
    a.show(if a.page == "settings" { "" } else { "Account" }, "");
    a.notice = notice.into();
}

pub fn handle(a: &mut App, e: &Action) -> Effect {
    match (e.kind.as_str(), e.name.as_str()) {
        ("click", "settings-section") => {
            if let Some(section) = sections(a.admin()).find(|section| section.id == e.id) {
                return select_section(a, Some(section.id));
            }
        }
        ("click", "settings-back") => return select_section(a, None),
        ("input", "settings-query") => a.settings.query.clone_from(&e.value),
        ("change", "settings-filter") => a.settings.filter.clone_from(&e.value),
        ("click", "settings-theme")
            if !a.busy
                && a.data.is_object()
                && THEMES.iter().any(|(theme, _, _)| *theme == e.id) =>
        {
            return Effect::Save(json!({ "theme": &e.id }), false);
        }
        ("click", "settings-logout") if !a.busy => return Effect::Logout,
        ("click", "settings-export") if !a.busy && a.data.is_object() => return Effect::Export,
        ("submit", "settings-login") if !a.busy => return Effect::Login(e.fields.clone()),
        ("submit", "settings-create-user") if !a.busy && a.admin() && a.panel == "New user" => {
            return Effect::Create(e.fields.clone());
        }
        ("submit", "settings-change-password") if !a.busy => {
            if e.fields["password"] != e.fields["repeat"] {
                a.error = "The new passwords do not match.".into();
                return Effect::Focus("dialog [name=repeat]".into());
            }
            return Effect::AccountChange(
                "account/password",
                json!({
                    "currentPassword": &e.fields["currentPassword"],
                    "password": &e.fields["password"],
                }),
                "Password changed. Other browsers have been signed out.",
            );
        }
        ("submit", "settings-reset-password") if !a.busy && a.admin() => {
            return Effect::AccountChange(
                "users/password",
                json!({ "username": &a.selected, "password": &e.fields["password"] }),
                "Password reset. Share the new password with them privately.",
            );
        }
        ("click", "settings-delete-user-confirm")
            if !a.busy && a.admin() && a.panel == "Delete user" =>
        {
            return Effect::AccountChange(
                "users/delete",
                json!({ "username": &a.selected }),
                "Account deleted.",
            );
        }
        ("click", "settings-revoke-sessions") if !a.busy => {
            return Effect::AccountChange(
                "account/sessions/revoke",
                json!({}),
                "Other browsers have been signed out.",
            );
        }
        ("click", action) => {
            let target = match action {
                "settings-add-app" if !a.busy => ("New app", ""),
                "settings-new-group"
                    if !a.busy
                        && !arr(&a.data["apps"]).is_empty()
                        && arr(&a.data["groups"]).len() < 32 =>
                {
                    ("New group", "")
                }
                "settings-edit-group" if !a.busy => ("Edit group", e.id.as_str()),
                "settings-favorites" if !a.busy && !arr(&a.data["apps"]).is_empty() => {
                    ("Favorites", "")
                }
                "settings-app-order" if !a.busy && arr(&a.data["apps"]).len() > 1 => {
                    ("App order", "")
                }
                "settings-widgets" if !a.busy => ("Widgets", ""),
                "settings-import" if !a.busy && a.data.is_object() => ("Import dashboard", ""),
                "settings-discover" if !a.busy => ("Discover", ""),
                "settings-system" if !a.busy || a.panel == "Account" => ("System", ""),
                "settings-change-password" if !a.busy => ("Change password", ""),
                "settings-reset-password" if !a.busy && a.admin() => {
                    ("Reset password", e.id.as_str())
                }
                "settings-delete-user" if !a.busy && a.admin() => ("Delete user", e.id.as_str()),
                "settings-new-user" if a.admin() && (!a.busy || a.panel == "Account") => {
                    ("New user", "")
                }
                _ => return Effect::None,
            };
            a.show(target.0, target.1);
        }
        _ => {}
    }
    Effect::None
}

fn row(title: &str, description: &str, control: Markup) -> Markup {
    html! {
        div class="settings-row" {
            div { strong { (title) } small { (description) } }
            (control)
        }
    }
}

fn state_pill(label: &str) -> Markup {
    html! { span class="settings-state" { (label) } }
}

fn foot(text: &str) -> Markup {
    html! { p class="settings-foot" { (icon("Info")) (text) } }
}

pub fn render(a: &App) -> Markup {
    let section = sections(a.admin())
        .find(|section| Some(section.id) == a.settings.picked)
        .unwrap_or(&SECTIONS[0]);

    html! {
        div class="settings-page" data-detail=(a.settings.picked.is_some()) {
            div class="settings-intro" {
                p { "Your workspace" }
                h1 id="settings-heading" tabindex="-1" { "Settings" }
                p { "Manage your shortcuts, dashboard and data sources in one place." }
            }
            div class="settings-layout" {
                div class="settings-rail" role="navigation" aria-label="Settings sections" {
                    @for item in sections(a.admin()) {
                        button type="button" class="settings-navitem" data-act="settings-section" data-id=(item.id)
                            aria-current=[(section.id == item.id).then_some("page")] {
                            (icon(item.icon))
                            span { strong { (item.title) } small { (item.description) } }
                            (icon("ChevronRight"))
                        }
                    }
                }
                div class="settings-detail" {
                    button type="button" class="settings-mobile-back" data-act="settings-back" {
                        (icon("ChevronLeft")) "All settings"
                    }
                    section class="settings-box" aria-labelledby="settings-title" {
                        div class="settings-head" {
                            div {
                                h2 id="settings-title" tabindex="-1" { (section.title) }
                                p { (section.description) }
                            }
                            @if section.id == "apps" {
                                button class="primary" data-act="settings-add-app" disabled[a.busy] {
                                    (icon("Plus")) "Add app"
                                }
                            }
                            @if section.id == "watchlist" {
                                (crate::attention::settings(a))
                            }
                        }
                        @match section.id {
                            "dashboard" => { (dashboard(a)) }
                            "watchlist" => { (watchlist(a)) }
                            "sources" => { (sources(a)) }
                            "account" => { (account(a)) }
                            _ => { (apps(a)) }
                        }
                    }
                }
            }
        }
    }
}

fn apps(a: &App) -> Markup {
    let apps = arr(&a.data["apps"]);
    let groups = arr(&a.data["groups"]);
    let favorites = arr(&a.data["favorites"]);

    let mut seen = BTreeSet::new();
    let mut categories: Vec<_> = apps
        .iter()
        .map(|app| s(&app["category"]))
        .filter(|category| seen.insert(*category))
        .collect();
    categories.sort_by(|left, right| category_order(left, right));
    let filter = a.settings.filter.as_str();
    let filter = if categories.contains(&filter) {
        filter
    } else {
        ""
    };
    let query = a
        .settings
        .query
        .trim_matches(|c: char| (c.is_whitespace() && c != '\u{0085}') || c == '\u{feff}')
        .to_lowercase();
    let displayed: Vec<_> = apps
        .iter()
        .filter(|app| {
            (filter.is_empty() || s(&app["category"]) == filter)
                && ["name", "category", "url", "description"]
                    .iter()
                    .any(|field| s(&app[*field]).to_lowercase().contains(&query))
        })
        .collect();

    html! {
        div class="settings-filter" {
            label {
                (icon("Search"))
                input aria-label="Find an app" placeholder="Find an app" value=(&a.settings.query) data-act="settings-query";
            }
            label {
                select aria-label="Category" data-act="settings-filter" {
                    option value="" selected[filter.is_empty()] { "All categories" }
                    @for category in categories {
                        option value=(category) selected[category == filter] { (category) }
                    }
                }
            }
        }
        div class="settings-apps" {
            @if displayed.is_empty() {
                p {
                    @if apps.is_empty() {
                        "No apps yet. Add a shortcut to get started."
                    } @else {
                        "No apps match your search."
                    }
                }
            } @else {
                @for app in displayed {
                    (crate::board::settings_app_row(a, app))
                }
            }
        }
        div class="settings-rows" {
            (row("Groups", &count(groups.len(), "shortcut group", "shortcut groups"), html! {
                button data-act="settings-new-group" disabled[a.busy || apps.is_empty() || groups.len() >= 32] { "New group" }
            }))
            @for group in groups {
                @let name = s(&group["name"]);
                (row(name, &count(arr(&group["items"]).len(), "app", "apps"), html! {
                    button aria-label=(format!("Edit group {name}")) data-act="settings-edit-group"
                        data-id=(s(&group["id"])) disabled[a.busy] { "Edit" }
                }))
            }
            (row("Favorites", &format!("{} of 8 pinned", favorites.len()), html! {
                button data-act="settings-favorites" disabled[a.busy || apps.is_empty()] { "Edit favorites" }
            }))
            (row("App order", "Used on Home, in category filters and in search. Groups keep their own order.", html! {
                button data-act="settings-app-order" disabled[a.busy || apps.len() < 2] { "Reorder apps" }
            }))
        }
        (foot("These changes affect your Lumo shortcuts, not the services they open."))
    }
}

pub(crate) fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

#[cfg(target_arch = "wasm32")]
fn category_order(left: &str, right: &str) -> Ordering {
    use js_sys::{Array, JsString, Object};
    JsString::from(left)
        .locale_compare(right, &Array::new(), &Object::new())
        .cmp(&0)
}

#[cfg(not(target_arch = "wasm32"))]
fn category_order(left: &str, right: &str) -> Ordering {
    left.to_lowercase()
        .cmp(&right.to_lowercase())
        .then_with(|| right.cmp(left))
}

fn dashboard(a: &App) -> Markup {
    html! {
        div class="settings-rows" {
            (row("Widget Studio", "Add, resize and arrange dashboard cards.", html! {
                button aria-label="Open Widget Studio" data-act="settings-widgets" disabled[a.busy] { "Open" }
            }))
            div class="settings-theme" {
                strong { "Appearance" }
                small { "Applies to this profile." }
                (appearance(a))
            }
            (row("Export", "Download your apps, groups, favorites, cards and theme as a file.", html! {
                button data-act="settings-export" disabled[a.busy || !a.data.is_object()] { "Export dashboard" }
            }))
            (row("Import", "Replace your dashboard with an exported file.", html! {
                button data-act="settings-import" disabled[a.busy || !a.data.is_object()] { "Import dashboard" }
            }))
        }
    }
}

pub fn appearance(a: &App) -> Markup {
    let theme = a.data["theme"].as_str().unwrap_or("dark");
    html! {
        div class="themes" {
            @for &(id, label, glyph) in THEMES {
                button aria-pressed=(theme == id) data-act="settings-theme" data-id=(id)
                    disabled[a.busy || !a.data.is_object()] {
                    (icon(glyph)) (label)
                }
            }
        }
    }
}

fn watchlist(a: &App) -> Markup {
    html! {
        div class="settings-rows" {
            (crate::attention::settings_error(a))
            (crate::attention::settings_summary(a))
        }
    }
}

fn sources(a: &App) -> Markup {
    let admin = a.admin();
    html! {
        div class="settings-rows" {
            (row("Discovery", if admin {
                "Review suggestions or import a Homepage file."
            } else {
                "Import shortcuts from a Homepage file."
            }, html! {
                button aria-label="Review Discovery" data-act="settings-discover" disabled[a.busy] { "Review" }
            }))
            @if admin {
                (collector(a))
            }
            (row("Lumo system", "Version and app health information.", html! {
                button data-act="settings-system" disabled[a.busy] { "View" }
            }))
        }
        (foot("Source access is managed outside Lumo."))
    }
}

fn collector(a: &App) -> Markup {
    if a.no_sources() {
        return html! {
            div class="settings-row" {
                div {
                    strong { "Collector" }
                    small { "Optional. Adds app suggestions and live readings from services you run. " (sources_guide()) }
                }
                (state_pill("Not set up"))
            }
        };
    }
    let current = fresh(&a.feed);
    let at = a.feed["at"].as_f64();
    let (collector_state, collector_description) = if a.feed_failed {
        (
            "Unavailable",
            "Could not read the collector feed.".to_owned(),
        )
    } else if let Some(at) = at {
        (
            if current { "Fresh" } else { "Stale" },
            format!("Last received {}", date(at)),
        )
    } else {
        ("No snapshot", "No snapshot received.".to_owned())
    };

    let stats = &a.feed["stats"];
    let (downloads_state, downloads_description) = match (
        current,
        stats["downloadBps"].is_number(),
        stats["queued"].is_number(),
    ) {
        (true, true, true) => (
            "Connected",
            "Aggregate download speed and queued downloads.",
        ),
        (true, true, false) => (
            "Partial data",
            "Download speed only; queued downloads are unavailable.",
        ),
        (true, false, true) => (
            "Partial data",
            "Queued downloads only; download speed is unavailable.",
        ),
        (true, false, false) => (
            "Not connected",
            "The shortcut and the Downloads data source are separate.",
        ),
        (false, _, _) => (
            "Unavailable",
            "The shortcut and the Downloads data source are separate.",
        ),
    };
    let kuma = if current && !arr(&a.feed["monitors"]).is_empty() {
        "Connected"
    } else {
        "Unavailable"
    };

    html! {
        (row("Collector", &collector_description, state_pill(collector_state)))
        (row("Uptime Kuma", "Service checks for Uptime and Watchlist.", state_pill(kuma)))
        (row("qBittorrent", downloads_description, state_pill(downloads_state)))
    }
}

#[cfg(target_arch = "wasm32")]
fn date(at: f64) -> String {
    use js_sys::{Date, Function, Reflect};
    use wasm_bindgen::{JsCast, JsValue};

    let date = Date::new(&JsValue::from_f64(at));
    Reflect::get(&date, &JsValue::from_str("toLocaleString"))
        .and_then(|method| method.dyn_into::<Function>())
        .and_then(|method| method.call0(&date))
        .ok()
        .and_then(|formatted| formatted.as_string())
        .unwrap_or_else(|| "Invalid Date".into())
}

#[cfg(not(target_arch = "wasm32"))]
fn date(at: f64) -> String {
    use chrono::{DateTime, Local};

    if at.abs() > 8.64e15 {
        return "Invalid Date".into();
    }
    DateTime::from_timestamp_millis(at as i64)
        .map(|date| {
            date.with_timezone(&Local)
                .format("%-m/%-d/%Y, %-I:%M:%S %p")
                .to_string()
        })
        .unwrap_or_else(|| "Invalid Date".into())
}

fn account(a: &App) -> Markup {
    let admin = a.admin();
    html! {
        div class="settings-rows" {
            (row(s(&a.user["username"]), if admin { "Owner" } else { "Member" }, html! {}))
            (notice(a))
            (row("Password", "Changing it signs out your other browsers.", html! {
                button data-act="settings-change-password" disabled[a.busy] { "Change password" }
            }))
            @if admin {
                (row("Users", "Create a standard account with its own private dashboard.", html! {
                    button data-act="settings-new-user" disabled[a.busy] { (icon("UserPlus")) "Create user" }
                }))
                @for user in arr(&a.account["users"]).iter().filter(|user| user["username"] != a.user["username"]) {
                    @let name = s(&user["username"]);
                    @if user["role"] == "admin" {
                        (row(name, "Administrator. Password reset is a server command.", html! {}))
                    } @else {
                        (row(name, "Standard account", html! {
                            button aria-label=(format!("Reset password for {name}"))
                                data-act="settings-reset-password" data-id=(name) disabled[a.busy] { "Reset password" }
                            button aria-label=(format!("Delete {name}"))
                                data-act="settings-delete-user" data-id=(name) disabled[a.busy] { "Delete" }
                        }))
                    }
                }
            }
            (row("Other browsers", &other_sessions(&a.account), html! {
                button aria-label="Sign out other browsers" data-act="settings-revoke-sessions"
                    disabled[a.busy || a.account["otherSessions"] == 0] { "Sign out" }
            }))
            (row("Session", "End your current browser session.", html! {
                button data-act="settings-logout" disabled[a.busy] { (icon("LogOut")) "Sign out" }
            }))
        }
    }
}

fn other_sessions(account: &Value) -> String {
    match account["otherSessions"].as_u64() {
        Some(0) => "You are not signed in anywhere else.".into(),
        Some(n) => format!(
            "You are signed in to {}.",
            count(n as usize, "other browser", "other browsers")
        ),
        None => "End your sessions on other devices.".into(),
    }
}

fn notice(a: &App) -> Markup {
    html! {
        @if !a.notice.is_empty() {
            p role="status" { (&a.notice) }
        }
    }
}

fn credentials(create: bool) -> Markup {
    html! {
        label {
            "Username"
            input name="username" autocapitalize="none" autocorrect="off" required minlength="3"
                maxlength="32" pattern=(r"[A-Za-z0-9._\-]+") autocomplete="username";
        }
        label {
            "Password"
            input name="password" type="password" minlength="12" maxlength="128" required
                autocomplete=(if create { "new-password" } else { "current-password" })
                placeholder=[create.then_some("At least 12 characters")];
        }
    }
}

fn new_password(label: &str, name: &str) -> Markup {
    html! {
        label {
            (label)
            input name=(name) type="password" minlength="12" maxlength="128" required
                autocomplete="new-password" placeholder="At least 12 characters";
        }
    }
}

pub fn panel(a: &App) -> Markup {
    html! {
        @match a.panel.as_str() {
            "Account" => {
                p { "Signed in as " b { (s(&a.user["username"])) } " · " (s(&a.user["role"])) }
                (notice(a))
                (appearance(a))
                button class="result" data-act="settings-change-password" disabled[a.busy] { (icon("Pencil")) "Change password" }
                @if a.admin() {
                    button class="result" data-act="settings-new-user" { (icon("UserPlus")) "Create user" }
                }
                button class="result" data-act="settings-system" { (icon("Activity")) "System" }
                button class="result" data-act="settings-logout" disabled[a.busy] { (icon("LogOut")) "Sign out" }
            }
            "New user" => {
                form data-act="settings-create-user" {
                    p { "Create a standard account with its own private dashboard." }
                    (credentials(true))
                    button type="submit" class="primary" disabled[a.busy] { "Create user" }
                }
            }
            "Change password" => {
                form data-act="settings-change-password" {
                    p { "This signs out your other browsers." }
                    // Lets password managers update the right entry.
                    input type="hidden" name="username" autocomplete="username" value=(s(&a.user["username"]));
                    label {
                        "Current password"
                        input name="currentPassword" type="password" minlength="12" maxlength="128" required autocomplete="current-password";
                    }
                    (new_password("New password", "password"))
                    (new_password("Repeat new password", "repeat"))
                    button type="submit" class="primary" disabled[a.busy] { "Save password" }
                }
            }
            "Reset password" => {
                form data-act="settings-reset-password" {
                    p { "Choose a temporary password for " b { (&a.selected) } ". They are signed out everywhere and can change it after signing in." }
                    label {
                        "Temporary password"
                        input name="password" required minlength="12" maxlength="128" autocomplete="off"
                            autocapitalize="none" autocorrect="off" spellcheck="false" placeholder="At least 12 characters";
                    }
                    button type="submit" class="primary" disabled[a.busy] { "Reset password" }
                }
            }
            "Delete user" => {
                p { "Delete " b { (&a.selected) } " and their dashboard? They are signed out everywhere. Only a backup can bring the account back." }
                div class="actions" {
                    button data-act="close" disabled[a.busy] { "Cancel" }
                    button.danger data-act="settings-delete-user-confirm" disabled[a.busy] { "Delete user" }
                }
            }
            "System" => {
                @if a.admin() && !a.no_sources() {
                    p {
                        "Collector: "
                        @if let Some(at) = a.feed["at"].as_f64().filter(|at| *at != 0.0) {
                            (if fresh(&a.feed) { "Updated" } else { "Stale" }) " · " (date(at))
                        } @else {
                            "No feed"
                        }
                    }
                    p { "Plex counts sessions. Home Assistant counts light entities on. UniFi counts connected clients. Storage is free space, not used space." }
                    p { "Green: HTTP response · Blue: sign-in required · Teal: container running · Amber: TLS check failed · Red: not responding or stopped · Gray: no check configured or status unavailable." }
                }
                p { "Lumo " (a.metrics["version"].as_str().unwrap_or("· Status unavailable")) }
                p {
                    "Build: "
                    @if let Some(revision) = a.metrics["revision"].as_str() {
                        (revision.chars().take(12).collect::<String>())
                    } @else {
                        "Unknown"
                    }
                }
                p {
                    "Data volume shows the filesystem backing Lumo."
                    @if !a.no_sources() { " Additional volumes come from your operator." }
                }
            }
            _ => {}
        }
    }
}

pub fn welcome(a: &App) -> Markup {
    let setup = a.needs_setup;
    html! {
        main class="welcome" {
            div class="welcome-photo" {}
            div class="intro" {
                img class="logo" src="/fold-dark.svg" alt="Lumo";
                div {
                    p class="eyebrow" { (if setup { "First launch" } else { "Welcome back" }) }
                    h1 { (if setup { "Make Lumo yours." } else { "Sign in to Lumo." }) }
                    p {
                        @if setup {
                            "Create the first administrator. Your apps and preferences stay on your server."
                        } @else {
                            "Open your personal dashboard."
                        }
                    }
                }
                form data-act="settings-login" {
                    @if setup {
                        label {
                            "Setup code"
                            input name="code" required maxlength="160" autocomplete="off" autocapitalize="none" spellcheck="false";
                        }
                        small { "Use the one-time code from the setup-code file in your server’s data directory." }
                    }
                    (credentials(setup))
                    @if !a.error.is_empty() {
                        p role="alert" { (&a.error) }
                    }
                    button type="submit" disabled[a.busy] class="primary" {
                        (if setup { "Create account" } else { "Sign in" })
                        (icon("ChevronRight"))
                    }
                    @if !setup {
                        small { "Forgot your password? Ask an administrator to reset it. Administrators can run " code { "lumo admin reset-password" } " on the server." }
                    }
                }
            }
        }
    }
}
