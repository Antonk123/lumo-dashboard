//! One view tree for first paint on the server and interactive updates in WASM.
pub mod attention;
mod board;
#[cfg(target_arch = "wasm32")]
mod browser;
mod deck;
pub mod discover;
#[cfg(target_arch = "wasm32")]
mod dom;
mod editors;
mod glyphs;
mod library;
mod settings;
mod studio;
mod transfer;

use lumo_core::url_hostname;

pub use library::{icon, symbol};
pub use lumo_core::{Initial, safe_url};
pub use maud::{Markup, html};
pub use serde_json::{Value, json};

#[derive(Default)]
pub struct App {
    pub needs_setup: bool,
    pub user: Value,
    /// Loaded when Settings → Account opens.
    pub account: Value,
    pub data: Value,
    pub feed: Value,
    pub metrics: Value,
    pub busy: bool,
    pub feed_pending: bool,
    pub feed_failed: bool,
    pub page: String,
    pub panel: String,
    pub selected: String,
    pub query: String,
    pub error: String,
    pub notice: String,
    pub board: board::State,
    pub attention: attention::State,
    pub deck: deck::State,
    pub discover: discover::State,
    pub editors: editors::State,
    pub settings: settings::State,
    pub studio: studio::State,
    pub transfer: transfer::State,
    pub etag: String,
}
#[derive(Default, Debug)]
pub struct Action {
    pub name: String,
    pub kind: String,
    pub id: String,
    pub extra: String,
    pub value: String,
    pub key: String,
    pub checked: bool,
    pub fields: Value,
}
#[derive(Debug)]
pub enum Effect {
    None,
    Save(Value, bool),
    Feed,
    /// Download the dashboard as a file.
    Export,
    Focus(String),
    Logout,
    Create(Value),
    /// Load the account details, then focus this selector.
    Account(String),
    /// Send a change to an account endpoint and show the notice when it succeeds.
    AccountChange(&'static str, Value, &'static str),
    Open(String),
    Login(Value),
    Attention(u64, String, String, Value, String),
}
impl App {
    pub fn from_initial(i: Initial) -> Self {
        Self {
            needs_setup: i.session.needs_setup,
            user: json!(i.session.user),
            data: i.dashboard,
            feed: i.feed,
            metrics: i.metrics,
            etag: i.etag,
            page: "home".into(),
            ..Default::default()
        }
    }
    pub fn admin(&self) -> bool {
        self.user["role"] == "admin"
    }
    /// No operator feed exists, or none has arrived yet. A failed or invalid feed is a
    /// problem to report instead, so it does not count.
    pub fn no_sources(&self) -> bool {
        !self.feed_failed && (self.feed.is_null() || self.feed["state"] == "missing")
    }
    pub fn show(&mut self, title: &str, id: &str) {
        self.error.clear();
        self.notice.clear();
        self.query.clear();
        self.panel = title.into();
        self.selected = id.into();
        self.discover = Default::default();
        self.editors = Default::default();
        self.studio = Default::default();
        self.transfer = Default::default();
        match title {
            "Widgets" => studio::init(self),
            "Discover" => discover::init(self),
            "New app" | "Edit app" | "New group" | "Edit group" | "Favorites" | "Search"
            | "App group" => editors::init(self),
            _ => {}
        }
    }
    pub fn handle(&mut self, e: &Action) -> Effect {
        match e.name.split('-').next().unwrap_or_default() {
            "board" => board::handle(self, e),
            "deck" => deck::handle(self, e),
            "attention" => attention::handle(self, e),
            "settings" => settings::handle(self, e),
            "discover" => discover::handle(self, e),
            "edit" => editors::handle(self, e),
            "studio" => studio::handle(self, e),
            "transfer" => transfer::handle(self, e),
            "close" if !self.busy => {
                self.show("", "");
                Effect::None
            }
            _ => Effect::None,
        }
    }
    fn render(&self) -> Markup {
        if self.user.is_null() {
            return settings::welcome(self);
        }
        html! {
            (board::render(self))
            @if !self.panel.is_empty(){
                dialog aria-labelledby="dialog-title" data-panel=(&self.panel) {
                    div class=(if matches!(self.panel.as_str(),"Search"|"Favorites"|"App order"){"sheet list-sheet"}else{"sheet"}){
                        div.between {
                            h2 id="dialog-title"{(&self.panel)}
                            button.bare aria-label="Close" data-act="close" disabled[self.busy]{(icon("X"))}
                        }
                        // Always present, so that an error does not make the reconciler replace the form.
                        div.dialog-error {
                            @if !self.error.is_empty(){p role="alert"{(&self.error)}}
                        }
                        @match self.panel.as_str(){
                            "Widgets" => (studio::render(self)),
                            "Discover" => (discover::render(self)),
                            "Link existing app" => (discover::link_panel(self)),
                            "Import dashboard" => (transfer::render(self)),
                            "Account"|"New user"|"Change password"|"Reset password"|"Delete user"|"System" => (settings::panel(self)),
                            _ => (editors::render(self)),
                        }
                    }
                }
            }
        }
    }
}
/// Points an administrator to the setup guide for optional operator data.
pub fn sources_guide() -> Markup {
    html! {
        a class="guide-link" href="https://github.com/Antonk123/lumo-dashboard/blob/main/docs/DISCOVERY.md" target="_blank" rel="noopener noreferrer" {
            "Read the setup guide"
        }
    }
}
/// The body of a dashboard save: the saved document with `changes` applied.
fn merged(data: &Value, changes: &Value) -> Value {
    let mut data = data.clone();
    if let Some(fields) = changes.as_object() {
        for (key, value) in fields {
            data[key] = value.clone()
        }
    }
    data
}
pub fn arr(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
pub fn s(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
pub fn now() -> f64 {
    chrono::Utc::now().timestamp_millis() as f64
}
pub fn fresh(feed: &Value) -> bool {
    feed["state"] == "fresh"
        && feed["at"]
            .as_f64()
            .is_some_and(|at| at > 0.0 && now() - at <= 300_000.0)
}
pub fn uid() -> String {
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window().unwrap().crypto().unwrap().random_uuid()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        format!("local-{}", N.fetch_add(1, Ordering::Relaxed))
    }
}
pub fn matching(app: &Value, q: &str) -> bool {
    let hostname = url_hostname(s(&app["url"]));
    let text = [
        s(&app["name"]),
        s(&app["description"]),
        s(&app["category"]),
        &hostname,
    ]
    .join(" ")
    .to_lowercase();
    q.to_lowercase()
        .split_whitespace()
        .all(|t| text.contains(t))
}
pub fn capacity(bytes: f64) -> String {
    let (n, unit) = if bytes >= 1e12 {
        (bytes / 1e12, "TB")
    } else if bytes == 0.0 || bytes >= 5e7 {
        (bytes / 1e9, "GB")
    } else if bytes >= 1e6 {
        (bytes / 1e6, "MB")
    } else if bytes >= 1e3 {
        (bytes / 1e3, "KB")
    } else if bytes < 1.0 {
        return "<1 B".into();
    } else {
        (bytes, "B")
    };
    let n = (n * 10.).round() as u64;
    let digits = (n / 10).to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',')
        }
        out.push(c)
    }
    if !n.is_multiple_of(10) {
        out.push('.');
        out.push_str(&(n % 10).to_string())
    }
    format!("{out} {unit}")
}

#[cfg(feature = "ssr")]
pub fn render(initial: Initial) -> String {
    use leptos::prelude::*;
    let html = App::from_initial(initial).render().into_string();
    view! {<div id="root" inert=true inner_html=html></div>}.to_html()
}
