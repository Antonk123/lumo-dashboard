use crate::*;
use maud::{Markup, PreEscaped, html};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

const QUESTION_FRAME: &str = "\n\nQuestion:\n";
const MAX_QUESTION_BYTES: usize = 600;
const DEFAULT_MAX_CHECKS: usize = 24;
const HEADING: &str = "attention-heading";
const SUMMARY_ID: &str = "attention-summary";
const COUNT_ID: &str = "attention-count";
const AGENT_HINT: &str = "attention-agent-hint";
const QUESTION_ID: &str = "attention-question";
const QUESTION_HINT: &str = "attention-question-hint";
const CONTEXT_HEADING: &str = "attention-context-heading";
const SETTINGS_BUTTON: &str = "attention-settings-button";

static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
struct Snapshot {
    body: Value,
    tag: String,
}

#[derive(Clone)]
struct Draft {
    selected: Vec<String>,
    available: Vec<Value>,
    tag: String,
    max_checks: usize,
}

impl From<&Snapshot> for Draft {
    fn from(snapshot: &Snapshot) -> Self {
        Self {
            selected: arr(&snapshot.body["selected"])
                .iter()
                .map(|key| s(key).to_owned())
                .collect(),
            available: arr(&snapshot.body["available"]).to_vec(),
            tag: snapshot.tag.clone(),
            max_checks: snapshot.body["maxChecks"]
                .as_u64()
                .unwrap_or(DEFAULT_MAX_CHECKS as u64) as usize,
        }
    }
}

#[derive(Clone)]
enum Panel {
    List,
    Edit,
    Detail(String),
    Confirm(String),
    Result,
}

impl Panel {
    fn check_key(&self) -> Option<&str> {
        match self {
            Self::Detail(key) | Self::Confirm(key) => Some(key),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Opener {
    Watchlist,
    Gear,
    Settings,
}

impl Opener {
    fn selector(self) -> &'static str {
        match self {
            Self::Watchlist => ".attention-open",
            Self::Gear => ".attention-gear",
            Self::Settings => "#attention-settings-button",
        }
    }
}

#[derive(Clone)]
enum Request {
    Poll,
    Save,
    ReloadSelection,
    ReloadAlert(String),
    Send(String),
}

#[derive(Clone)]
struct Flight {
    id: u64,
    request: Request,
}

#[derive(Clone, Default)]
pub struct State {
    active: bool,
    loaded: bool,
    view: Option<Snapshot>,
    error: String,
    settings_error: String,
    settings_pending: bool,
    flight: Option<Flight>,
    panel: Option<Panel>,
    opener: Option<Opener>,
    draft: Option<Draft>,
    question: String,
    question_malformed: bool,
    composer: Option<Value>,
    alert_changed: bool,
    conflict: bool,
    write_error: String,
}

impl State {
    fn writing(&self) -> bool {
        self.flight
            .as_ref()
            .is_some_and(|flight| !matches!(flight.request, Request::Poll))
    }

    fn set_panel(&mut self, panel: Panel) -> Effect {
        self.panel = Some(panel);
        self.write_error.clear();
        Effect::Focus(format!("#{HEADING}"))
    }

    fn open_editor(&mut self) -> Effect {
        let Some(view) = &self.view else {
            return Effect::None;
        };
        self.draft = Some(Draft::from(view));
        self.conflict = false;
        self.set_panel(Panel::Edit)
    }

    fn close(&mut self) -> Effect {
        self.panel = None;
        self.draft = None;
        self.composer = None;
        self.question.clear();
        self.question_malformed = false;
        self.opener.take().map_or(Effect::None, |opener| {
            Effect::Focus(opener.selector().into())
        })
    }

    fn start(&mut self, request: Request, body: Value, tag: String) -> Effect {
        let (path, method) = match &request {
            Request::Save => ("attention", "PUT"),
            Request::Send(_) => ("attention/hermes", "POST"),
            _ => ("attention", "GET"),
        };
        let id = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
        if !matches!(request, Request::Poll) {
            self.write_error.clear();
        }
        // Replacing a poll here prevents its response from publishing after a write began.
        self.flight = Some(Flight { id, request });
        Effect::Attention(id, path.into(), method.into(), body, tag)
    }

    fn poll(&mut self) -> Effect {
        if self.flight.is_some() {
            Effect::None
        } else {
            self.start(Request::Poll, Value::Null, String::new())
        }
    }

    fn apply_snapshot(&mut self, body: Value, tag: String) {
        self.loaded = true;
        self.error.clear();
        self.settings_error.clear();
        self.view = Some(Snapshot { body, tag });
    }

    fn body(&self) -> &Value {
        self.view.as_ref().map_or(&Value::Null, |view| &view.body)
    }

    fn list_visible(&self) -> bool {
        match &self.panel {
            None => false,
            Some(Panel::List) => true,
            Some(Panel::Edit) => self.draft.is_none(),
            Some(Panel::Detail(key) | Panel::Confirm(key)) => {
                selected_check(self.body(), key).is_none()
            }
            Some(Panel::Result) => self.body()["job"].is_null(),
        }
    }

    fn agent_problem(&self) -> &'static str {
        if !self.error.is_empty() {
            "Cannot refresh the watchlist. Wait for a current reading before asking Hermes."
        } else if self.body()["agentAvailable"] != true {
            "Hermes integration is unavailable. The fixed agent is not connected."
        } else if s(&self.body()["job"]["state"]) == "queued" {
            "A Hermes request is already queued."
        } else {
            ""
        }
    }

    // An installation without the handoff has nothing to repair, so it shows no agent controls.
    fn agent_configured(&self) -> bool {
        self.body()["agentConfigured"] != false
    }

    fn composer_key(&self) -> Option<&str> {
        self.composer.as_ref().map(|composer| s(&composer["key"]))
    }

    fn reviewed(&self) -> Option<(&str, &str)> {
        let composer = self.composer.as_ref()?;
        let (preview, tag) = (s(&composer["shareContext"]), s(&composer["contextTag"]));
        (!preview.is_empty() && !tag.is_empty()).then_some((preview, tag))
    }

    fn question_too_long(&self) -> bool {
        let preview = self
            .composer
            .as_ref()
            .map_or("", |composer| s(&composer["shareContext"]));
        preview.len() + QUESTION_FRAME.len() + self.question.len() > MAX_QUESTION_BYTES
    }

    fn question_invalid(&self) -> bool {
        self.question_malformed || invalid_question(&self.question)
    }

    fn can_send(&self) -> bool {
        self.reviewed().is_some()
            && !self.alert_changed
            && self
                .question
                .chars()
                .any(|c| !js_space(c) && !matches!(c, '\u{200c}' | '\u{200d}'))
            && !self.question_too_long()
            && !self.question_invalid()
    }
}

fn mounted(a: &App) -> bool {
    a.admin() && matches!(a.page.as_str(), "" | "home" | "settings")
}

/// Without an operator feed there is nothing to choose. Saved checks, requests and errors
/// still need the strip.
fn idle(a: &App) -> bool {
    let state = &a.attention;
    a.no_sources()
        && state.error.is_empty()
        && arr(&state.body()["selected"]).is_empty()
        && state.body()["job"].is_null()
}

fn active(a: &App) -> bool {
    mounted(a) && a.panel.is_empty()
}

/// Call after changing the page or the dashboard's outer dialog.
pub fn sync(a: &mut App) -> Effect {
    if !mounted(a) {
        a.attention = State::default();
        return Effect::None;
    }
    let is_active = active(a);
    if a.page != "settings" {
        cancel_settings(a);
    }
    let state = &mut a.attention;
    if is_active == state.active {
        return Effect::None;
    }
    state.active = is_active;
    state.loaded = false;
    state.flight = None;
    state.write_error.clear();
    if is_active {
        state.settings_error.clear();
        state.poll()
    } else {
        state.settings_pending = false;
        let _ = state.close();
        Effect::None
    }
}

/// Call when leaving the Watchlist section, including the mobile Settings back button.
pub fn cancel_settings(a: &mut App) {
    let state = &mut a.attention;
    state.settings_pending = false;
    if state.opener == Some(Opener::Settings) {
        let _ = state.close();
    }
}

pub fn refresh(a: &mut App) -> Effect {
    if !a.attention.active || !active(a) {
        return sync(a);
    }
    a.attention.poll()
}

fn selected_check<'a>(body: &'a Value, key: &str) -> Option<&'a Value> {
    if !arr(&body["selected"])
        .iter()
        .any(|selected| s(selected) == key)
    {
        return None;
    }
    arr(&body["checks"])
        .iter()
        .find(|check| s(&check["key"]) == key)
}

fn failure(status: u16, body: &Value) -> &str {
    if status == 0 {
        "Cannot reach Lumo. Check your connection and try again."
    } else {
        body["error"]
            .as_str()
            .filter(|reason| !reason.is_empty())
            .unwrap_or("Request failed. Please try again.")
    }
}

pub fn response(a: &mut App, request: u64, status: u16, body: Value, etag: String) -> Effect {
    if !active(a) {
        return sync(a);
    }
    let state = &mut a.attention;
    if state
        .flight
        .as_ref()
        .is_none_or(|flight| flight.id != request)
    {
        return Effect::None;
    }
    let Some(Flight { request, .. }) = state.flight.take() else {
        return Effect::None;
    };

    if !(200..300).contains(&status) {
        let reason = failure(status, &body).to_owned();
        if matches!(request, Request::Poll) {
            state.error.clone_from(&reason);
            if !state.loaded {
                state.settings_pending = false;
                state.settings_error = reason;
            }
        } else {
            state.write_error = reason;
            if status == 412 {
                match request {
                    Request::Save => state.conflict = true,
                    Request::Send(_) => state.alert_changed = true,
                    _ => {}
                }
            }
        }
        return Effect::None;
    }

    match request {
        Request::Poll => {
            state.apply_snapshot(body, etag);
            if std::mem::take(&mut state.settings_pending)
                && a.page == "settings"
                && state.panel.is_none()
            {
                state.opener = Some(Opener::Settings);
                return state.open_editor();
            }
        }
        Request::Save => {
            state.apply_snapshot(body, etag);
            if matches!(state.panel, Some(Panel::Edit)) {
                return state.set_panel(Panel::List);
            }
        }
        Request::ReloadSelection => {
            state.apply_snapshot(body, etag);
            if matches!(state.panel, Some(Panel::Edit)) {
                state.draft = state.view.as_ref().map(Draft::from);
                state.conflict = false;
            }
        }
        Request::ReloadAlert(key) => {
            let current = selected_check(&body, &key).cloned();
            state.apply_snapshot(body, etag);
            if matches!(&state.panel, Some(Panel::Confirm(open)) if *open == key) {
                if let Some(check) = current {
                    state.composer = Some(check);
                    state.alert_changed = false;
                } else {
                    return state.set_panel(Panel::List);
                }
            }
        }
        Request::Send(key) => {
            if let Some(view) = &mut state.view {
                view.body["job"] = body["job"].clone();
            }
            state.question.clear();
            state.question_malformed = false;
            state.composer = None;
            if matches!(&state.panel, Some(Panel::Confirm(open)) if *open == key) {
                return state.set_panel(Panel::Detail(key));
            }
        }
    }

    Effect::None
}

pub fn handle(a: &mut App, e: &Action) -> Effect {
    if e.name == "attention-cancel-settings" {
        cancel_settings(a);
        return Effect::None;
    }
    if !active(a) {
        return sync(a);
    }
    let state = &mut a.attention;
    if state.writing() {
        return Effect::None;
    }
    match (e.name.as_str(), e.kind.as_str()) {
        ("attention-open", "click") => {
            state.settings_pending = false;
            state.opener = Some(Opener::Watchlist);
            state.set_panel(Panel::List)
        }
        ("attention-gear", "click") if state.view.is_some() => {
            state.settings_pending = false;
            state.opener = Some(Opener::Gear);
            state.open_editor()
        }
        ("attention-settings", "click")
            if a.page == "settings" && !a.busy && state.panel.is_none() =>
        {
            if state.loaded && state.view.is_some() {
                state.settings_pending = false;
                state.opener = Some(Opener::Settings);
                state.open_editor()
            } else {
                state.settings_pending = true;
                state.active = true;
                state.poll()
            }
        }
        ("attention-close", _) if state.panel.is_some() => state.close(),
        ("attention-list", "click") if state.panel.is_some() => state.set_panel(Panel::List),
        ("attention-edit", "click") if state.panel.is_some() => state.open_editor(),
        ("attention-detail", "click") if state.list_visible() => {
            if selected_check(state.body(), &e.id).is_some() {
                state.set_panel(Panel::Detail(e.id.clone()))
            } else {
                Effect::None
            }
        }
        ("attention-result", "click") if state.list_visible() => {
            let job = &state.body()["job"];
            if job.is_null() {
                return Effect::None;
            }
            let key = s(&job["key"]);
            let panel = if selected_check(state.body(), key).is_some() {
                Panel::Detail(key.to_owned())
            } else {
                Panel::Result
            };
            state.set_panel(panel)
        }
        ("attention-toggle", "change") if matches!(state.panel, Some(Panel::Edit)) => {
            if let Some(draft) = &mut state.draft
                && draft.available.iter().any(|item| s(&item["key"]) == e.id)
            {
                if !e.checked {
                    draft.selected.retain(|key| *key != e.id);
                } else if draft.selected.len() < draft.max_checks && !draft.selected.contains(&e.id)
                {
                    draft.selected.push(e.id.clone());
                }
            }
            Effect::None
        }
        ("attention-save", "click") if matches!(state.panel, Some(Panel::Edit)) => {
            let Some(draft) = state
                .draft
                .as_ref()
                .filter(|draft| !state.conflict && !draft.tag.is_empty())
            else {
                return Effect::None;
            };
            let (body, tag) = (json!({ "selected": draft.selected }), draft.tag.clone());
            state.start(Request::Save, body, tag)
        }
        ("attention-reload-selection", "click") if matches!(state.panel, Some(Panel::Edit)) => {
            state.start(Request::ReloadSelection, Value::Null, String::new())
        }
        ("attention-compose", "click") if state.agent_problem().is_empty() => {
            let Some(Panel::Detail(key)) = &state.panel else {
                return Effect::None;
            };
            let Some(check) = selected_check(state.body(), key).cloned() else {
                return Effect::None;
            };
            let key = key.clone();
            state.question.clear();
            state.question_malformed = false;
            state.composer = Some(check);
            state.alert_changed = false;
            state.set_panel(Panel::Confirm(key))
        }
        ("attention-back-check", "click") => {
            let Some(Panel::Confirm(key)) = &state.panel else {
                return Effect::None;
            };
            state.set_panel(Panel::Detail(key.clone()))
        }
        ("attention-question", "input") if matches!(state.panel, Some(Panel::Confirm(_))) => {
            state.question.clone_from(&e.value);
            state.question_malformed = malformed_question(e);
            Effect::None
        }
        ("attention-suggestion", "click") if matches!(state.panel, Some(Panel::Confirm(_))) => {
            if let Some(composer) = &state.composer
                && let Ok(index) = e.id.parse::<usize>()
                && let Some((_, text)) = question_suggestions(composer).get(index)
            {
                state.question.clone_from(text);
                state.question_malformed = false;
            }
            Effect::None
        }
        ("attention-refresh-alert", "click") => {
            let Some(Panel::Confirm(key)) = &state.panel else {
                return Effect::None;
            };
            if selected_check(state.body(), key).is_none() {
                return Effect::None;
            }
            state.start(
                Request::ReloadAlert(key.clone()),
                Value::Null,
                String::new(),
            )
        }
        ("attention-send", "click") if state.agent_problem().is_empty() && state.can_send() => {
            let Some(Panel::Confirm(key)) = &state.panel else {
                return Effect::None;
            };
            let Some((preview, tag)) = state.reviewed() else {
                return Effect::None;
            };
            if state.composer_key() != Some(key) || selected_check(state.body(), key).is_none() {
                return Effect::None;
            }
            let body = json!({
                "key": key, "message": state.question, "context": preview, "contextTag": tag,
            });
            state.start(Request::Send(key.clone()), body, String::new())
        }
        _ => Effect::None,
    }
}

fn js_space(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000d}' | '\u{0020}' | '\u{00a0}' | '\u{1680}' |
        '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' |
        '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

fn malformed_question(action: &Action) -> bool {
    // Rust strings are well formed. When the WASM bridge replaced an unpaired surrogate,
    // the original UTF-16 is still in the textarea during the input event.
    #[cfg(target_arch = "wasm32")]
    if action.value.contains('\u{fffd}') {
        use wasm_bindgen::{JsCast, JsValue};
        if let Some(field) = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|doc| doc.get_element_by_id(QUESTION_ID))
            && let Ok(raw) = js_sys::Reflect::get(&field, &JsValue::from_str("value"))
            && let Some(text) = raw.dyn_ref::<js_sys::JsString>()
        {
            return !text.is_valid_utf16();
        }
    }
    action.extra == "ill-formed"
}

fn invalid_question(question: &str) -> bool {
    question.trim_start_matches(js_space).starts_with('/') || unsafe_question_text(question)
}

#[cfg(not(target_arch = "wasm32"))]
fn unsafe_question_text(question: &str) -> bool {
    static UNSAFE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"[\x00-\x08\x0b-\x1f\x7f-\x9f\u{2028}\u{2029}]|[\p{Cf}&&[^\u{200c}\u{200d}]]",
            r"|@(?:(?:file|folder|git|url):|(?:diff|staged)(?-u:\b))"
        ))
        .expect("valid question pattern")
    });
    UNSAFE.is_match(question)
}

#[cfg(target_arch = "wasm32")]
fn unsafe_question_text(question: &str) -> bool {
    // Unicode mode handles supplementary format controls. Without the i flag,
    // JS word boundaries are ASCII, matching the server's directive pattern.
    thread_local! {
        static UNSAFE: js_sys::RegExp = js_sys::RegExp::new(concat!(
            r"[\x00-\x08\x0b-\x1f\x7f-\x9f\u2028\u2029]|(?![\u200c\u200d])\p{Cf}",
            r"|@(?:(?:file|folder|git|url):|(?:diff|staged)\b)"
        ), "u");
    }
    UNSAFE.with(|pattern| pattern.test(question))
}

fn question_suggestions(check: &Value) -> Vec<(String, String)> {
    if s(&check["state"]) == "down" {
        let diagnostic = &check["diagnostic"];
        if s(&diagnostic["kind"]) == "http_status"
            && let Some(code) = diagnostic["status"]
                .as_u64()
                .filter(|code| (400..=599).contains(code))
        {
            let advice = match code {
                401 | 403 => "Could the monitor need different access?",
                404 => "Could the monitor be checking the wrong path?",
                429 => "Could the monitor be hitting a rate limit?",
                502..=504 => "Could the proxy or upstream be involved?",
                _ => "How do I narrow down where it failed?",
            };
            return vec![
                (
                    format!("What does HTTP {code} mean?"),
                    format!("What does HTTP {code} mean for this check?"),
                ),
                (
                    format!("What should I check after HTTP {code}?"),
                    format!("What should I check first after this HTTP {code} response?"),
                ),
                (advice.into(), advice.into()),
            ];
        }
    }
    let prompts: &[&str] = match (
        s(&check["state"]),
        s(&check["source"]),
        s(&check["diagnostic"]["kind"]),
    ) {
        ("down", _, "timeout") => &[
            "What should I check when it times out?",
            "How do I tell a slow reply from no reply?",
        ],
        ("down", _, "dns") => &[
            "What should I check for a DNS error?",
            "How can I verify that the monitor resolves the name?",
        ],
        ("down", _, "tls") => &[
            "What should I check for a TLS error?",
            "How can I tell if the certificate is involved?",
        ],
        ("down", _, "refused") => &[
            "What does connection refused mean?",
            "How can I tell if the service is listening?",
        ],
        ("down", _, _) => &[
            "What should I check first?",
            "How can I find the error in the monitor history?",
        ],
        ("warning", "Storage collector", _) => &[
            "Is this urgent?",
            "What’s a safe first check?",
            "When should I free up space?",
        ],
        ("warning", "Proxmox Backup Server", _) => &[
            "What should I check first?",
            "Can I tell if a recent backup succeeded?",
            "Is this urgent?",
        ],
        ("warning", _, _) => &[
            "Is this urgent?",
            "What should I check first?",
            "What does this warning mean?",
        ],
        ("stale", _, _) => &[
            "How can I check if it’s still a problem?",
            "Why might the reading be old?",
        ],
        ("ok", _, _) => &[
            "What does this check tell me?",
            "What would be a sign of trouble?",
        ],
        _ => &[
            "How can I check it myself?",
            "Why might the reading be missing?",
        ],
    };
    prompts
        .iter()
        .map(|prompt| ((*prompt).into(), (*prompt).into()))
        .collect()
}

fn state_name(check: &Value) -> &str {
    match s(&check["state"]) {
        state @ ("down" | "warning" | "stale" | "ok") => state,
        _ => "unknown",
    }
}

fn state_label(state: &str) -> &'static str {
    match state {
        "down" => "Down",
        "warning" => "Warning",
        "stale" => "Stale data",
        "ok" => "OK",
        _ => "Unknown",
    }
}

fn state_rank(check: &Value) -> u8 {
    match state_name(check) {
        "down" => 0,
        "warning" => 1,
        "stale" => 2,
        "ok" => 4,
        _ => 3,
    }
}

fn count_label(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

fn millis(value: &Value) -> Option<i64> {
    let n = value.as_f64()?;
    (n.abs() <= 8_640_000_000_000_000.0).then_some(n as i64)
}

fn time_format(at: i64, full: bool) -> String {
    #[cfg(target_arch = "wasm32")]
    {
        use js_sys::{Array, Intl::DateTimeFormat, Object, Reflect};
        use wasm_bindgen::JsValue;
        let options = Object::new();
        let fields = [
            ("hour", "2-digit"),
            ("minute", "2-digit"),
            ("hourCycle", "h23"),
        ];
        let date_fields = [
            ("day", "numeric"),
            ("month", "short"),
            ("year", "numeric"),
            ("timeZoneName", "short"),
        ];
        for (key, value) in fields
            .into_iter()
            .chain(full.then_some(date_fields).into_iter().flatten())
        {
            let _ = Reflect::set(&options, &JsValue::from_str(key), &JsValue::from_str(value));
        }
        let locales = Array::of1(&JsValue::from_str("en-GB"));
        if let Ok(value) = DateTimeFormat::new(&locales, &options)
            .format()
            .call1(&JsValue::UNDEFINED, &JsValue::from_f64(at as f64))
            && let Some(text) = value.as_string()
        {
            return text;
        }
    }

    chrono::DateTime::from_timestamp_millis(at).map_or_else(String::new, |time| {
        time.format(if full {
            "%-d %b %Y, %H:%M UTC"
        } else {
            "%H:%M"
        })
        .to_string()
    })
}

fn check_time(at: Option<i64>, full: bool) -> Markup {
    let Some(at) = at else {
        return html! { "Unavailable" };
    };
    let Some(date) = chrono::DateTime::from_timestamp_millis(at) else {
        return html! { "Unavailable" };
    };
    let minutes = ((now() - at as f64) / 60_000.0).floor() as i64;
    let age = match minutes {
        ..=0 => "just now".into(),
        1..=59 => format!("{minutes} min ago"),
        60..=1439 => format!("{} hr ago", minutes / 60),
        _ => format!("{} d ago", minutes / 1440),
    };
    html! {
        time datetime=(date.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)) {
            (age)
            @if full { " · " (time_format(at, true)) }
        }
    }
}

struct Headline {
    title: &'static str,
    summary: String,
    state: &'static str,
    count: Option<String>,
}

fn headline(view: Option<&Snapshot>, rows: &[&Value], error: &str) -> Headline {
    let unknown = |title, summary| Headline {
        title,
        summary,
        state: "unknown",
        count: None,
    };
    let Some(view) = view else {
        return if error.is_empty() {
            unknown(
                "Checking watchlist",
                "Loading status".into(),
            )
        } else {
            unknown("Watchlist unavailable", error.into())
        };
    };
    if !error.is_empty() {
        return unknown(
            "Watchlist refresh failed",
            "Showing last received checks".into(),
        );
    }
    let selected = arr(&view.body["selected"]).len();
    if selected == 0 {
        return unknown("No checks selected", "Choose what to watch".into());
    }
    let mut issues = rows
        .iter()
        .filter(|check| matches!(state_name(check), "down" | "warning"));
    if let Some(top) = issues.next() {
        let state = if state_name(top) == "down" {
            "down"
        } else {
            "warning"
        };
        let label = s(&top["label"]);
        let summary = s(&top["summary"]);
        return Headline {
            title: "Needs attention",
            state,
            summary: if state == "down" && summary == "Monitor did not get a response" {
                format!("{label} not responding")
            } else {
                format!("{label} · {summary}")
            },
            count: Some(count_label(1 + issues.count(), "issue")),
        };
    }
    let unconfirmed = selected.saturating_sub(
        rows.iter()
            .filter(|check| state_name(check) == "ok")
            .count(),
    );
    if unconfirmed > 0 {
        return Headline {
            title: "Status unconfirmed",
            summary: "Some readings are unavailable or stale".into(),
            state: if rows
                .first()
                .is_some_and(|check| state_name(check) == "stale")
            {
                "stale"
            } else {
                "unknown"
            },
            count: Some(format!("{unconfirmed} unconfirmed")),
        };
    }
    let latest = rows.iter().filter_map(|check| millis(&check["at"])).max();
    let mut summary = format!("{} checked", rows.len());
    if let Some(latest) = latest.filter(|latest| *latest != 0) {
        summary.push_str(" · latest snapshot ");
        summary.push_str(&time_format(latest, false));
    }
    Headline {
        title: "All selected checks OK",
        summary,
        state: "ok",
        count: None,
    }
}

fn mark(state: &str) -> Markup {
    html! { span.attention-mark data-state=(state) { (icon("Activity")) } }
}

fn badge(state: &str) -> Markup {
    html! { span.attention-badge data-state=(state) { (state_label(state)) } }
}

// Lucide supplies trusted SVG. Put sizing classes on the SVG so the shared stylesheet applies.
fn styled_icon(name: &str, class: &str) -> Markup {
    let svg = icon(name).into_string();
    if let Some((start, attr)) = svg.split_once("class=\"")
        && let Some((classes, tail)) = attr.split_once('"')
    {
        PreEscaped(format!("{start}class=\"{classes} {class}\"{tail}"))
    } else {
        PreEscaped(svg.replacen("<svg", &format!("<svg class=\"{class}\""), 1))
    }
}

fn check_icon(source: &str) -> Markup {
    let name = match source {
        "Storage collector" => "HardDrive",
        "Proxmox Backup Server" => "Database",
        _ => "Activity",
    };
    styled_icon(name, "attention-check-icon")
}

fn check_row(check: &Value, snapshot_at: Option<i64>) -> Markup {
    let state = state_name(check);
    let label = s(&check["label"]);
    let key = s(&check["key"]);
    let source = s(&check["source"]);
    let observed = millis(&check["observedAt"]);
    let at = observed.or_else(|| millis(&check["at"])).or(snapshot_at);
    let description = format!("attention-check-{key}");
    html! {
        li {
            button.attention-row type="button" aria-label=(format!("Inspect {label}"))
                aria-describedby=(&description) data-act="attention-detail" data-id=(key) {
                (check_icon(source))
                span.attention-row-info {
                    strong { (label) }
                    span.attention-row-description id=(description) {
                        small { (s(&check["summary"])) }
                        small {
                            (source) " · "
                            @if at.is_some() {
                                (if observed.is_some_and(|at| at != 0) { "Observed " } else { "Snapshot " })
                                (check_time(at, false))
                            } @else { "No snapshot" }
                        }
                        span.visually-hidden { (state_label(state)) }
                    }
                }
                span aria-hidden="true" { (badge(state)) }
                (styled_icon("ChevronRight", "attention-chevron"))
            }
        }
    }
}

fn hermes_result(job: &Value, name: Option<&str>, inspect: bool) -> Markup {
    let (title, note) = match s(&job["state"]) {
        "queued" => (
            "Hermes request queued",
            if inspect {
                "Queued in Lumo. Open this request to read the analysis when it is ready."
            } else {
                "Queued in Lumo. Not yet confirmed by Hermes. The analysis will appear here. Reopen it from Watchlist → View Hermes request."
            },
        ),
        "completed" => (
            "Previous Hermes analysis",
            "This earlier reply does not confirm current status.",
        ),
        _ => (
            "Hermes analysis failed",
            "No analysis was returned. You can try again when Hermes is available.",
        ),
    };
    let answer = s(&job["answer"]);
    html! {
        aside.attention-job aria-label="Hermes request" {
            div role="status" {
                strong { (title) }
                @if let Some(name) = name.filter(|name| !name.is_empty()) { p { (name) } }
                @if let Some(at) = millis(&job["queuedAt"]).filter(|at| *at != 0) {
                    p { "Requested " (check_time(Some(at), true)) }
                }
                p { (note) }
            }
            @if inspect {
                button.attention-result-link type="button" data-act="attention-result" {
                    "View Hermes request" (icon("ChevronRight"))
                }
            } @else if !answer.is_empty() && job["state"] == "completed" {
                p.attention-reply { (answer) }
            }
        }
    }
}

fn watchlist_body(
    state: &State,
    head: &Headline,
    rows: &[&Value],
    snapshot_at: Option<i64>,
) -> Markup {
    let view = state.body();
    let selected = arr(&view["selected"]).len();
    let job = &view["job"];
    let job_key = s(&job["key"]);
    let job_name = selected_check(view, job_key)
        .or_else(|| {
            arr(&view["available"])
                .iter()
                .find(|item| s(&item["key"]) == job_key)
        })
        .and_then(|item| item["label"].as_str());
    html! {
        div.attention-intro {
            (mark(head.state))
            div {
                h3 { (head.title) }
                p {
                    @if state.view.is_some() { (count_label(selected, "selected check")) }
                    @else { (&head.summary) }
                }
            }
        }
        @if state.view.is_some() && !state.error.is_empty() {
            p.attention-error role="status" { (&head.summary) ". " (&state.error) }
        }
        @if !job.is_null() { (hermes_result(job, job_name, true)) }
        @if !rows.is_empty() {
            ul.attention-rows {
                @for check in rows { (check_row(check, snapshot_at)) }
            }
        } @else if state.view.is_some() {
            p {
                (if selected != 0 { "No readings are available yet." } else { "Your dashboard stays quiet until you choose a check." })
            }
        }
    }
}

fn editor_body(draft: &Draft, busy: bool) -> Markup {
    let at_limit = draft.selected.len() >= draft.max_checks;
    html! {
        p { "Only selected checks can appear in Needs attention. This does not change monitors, widget settings or notifications." }
        @if draft.available.is_empty() {
            p { "No checks are available to add." }
        } @else {
            ul.attention-rows {
                @for item in &draft.available {
                    @let key = s(&item["key"]);
                    @let source = s(&item["source"]);
                    @let checked = draft.selected.iter().any(|id| id == key);
                    li {
                        label class="attention-row attention-option" {
                            (check_icon(source))
                            span.attention-row-info {
                                strong { (s(&item["label"])) }
                                small {
                                    @if item["retainOnly"] == true { "Kuma group · keep or remove" }
                                    @else {
                                        (source) @if item["missing"] == true { " · missing from snapshot" }
                                    }
                                }
                            }
                            input type="checkbox" checked[checked] disabled[busy || (at_limit && !checked)]
                                data-act="attention-toggle" data-id=(key);
                        }
                    }
                }
            }
        }
    }
}

fn editor_footer(state: &State, draft: &Draft) -> Markup {
    let busy = state.writing();
    html! {
        p.attention-editor-status role="status" {
            (draft.selected.len()) " / " (draft.max_checks) " selected."
            @if draft.selected.len() >= draft.max_checks {
                " " span { "Limit reached. Deselect a check to add another." }
            }
        }
        @if !state.write_error.is_empty() || draft.tag.is_empty() {
            p class="attention-editor-status attention-error" role="alert" {
                (if state.write_error.is_empty() { "Reload the saved selection before saving." } else { &state.write_error })
                @if state.conflict { " Reloading discards this draft." }
            }
        }
        button type="button" data-act="attention-list" disabled[busy] { "Cancel" }
        @if state.conflict || draft.tag.is_empty() {
            button type="button" data-act="attention-reload-selection" disabled[busy] { "Reload saved selection" }
        }
        button class="primary attention-primary" type="button" data-act="attention-save" disabled[busy || state.conflict || draft.tag.is_empty()] {
            (if busy { "Working…" } else { "Save watchlist" })
        }
    }
}

fn detail_body(
    state: &State,
    check: &Value,
    snapshot_at: Option<i64>,
    agent_problem: &str,
) -> Markup {
    let condition = state_name(check);
    let source = s(&check["source"]);
    let key = s(&check["key"]);
    let view = state.body();
    let observed = millis(&check["observedAt"]);
    let missing_monitor = source == "Uptime Kuma"
        && condition == "unknown"
        && arr(&view["available"])
            .iter()
            .any(|item| s(&item["key"]) == key && item["missing"] == true);
    let job = &view["job"];
    html! {
        div.attention-intro {
            (mark(condition))
            h3 { (s(&check["summary"])) }
            (badge(condition))
        }
        @if !state.error.is_empty() { p role="alert" { "Refresh failed. Showing the last received status." } }
        dl.attention-facts {
            div { dt { "Source" } dd { (source) } }
            @if source == "Uptime Kuma" {
                div {
                    dt { "Observation" }
                    dd {
                        @if observed.is_some() { (check_time(observed, true)) }
                        @else if check["at"].is_null() || condition == "stale" { "No current reading" }
                        @else { "Time unavailable" }
                    }
                }
            }
            div { dt { "Snapshot time" } dd { (check_time(snapshot_at, true)) } }
        }
        @if missing_monitor {
            p { "Check whether the monitor is paused in Uptime Kuma. If the monitor was removed, Lumo will clear it when a complete inventory arrives." }
            button.attention-link type="button" data-act="attention-edit" {
                (icon("Settings2")) "Edit watchlist"
            }
        } @else if condition == "stale" || snapshot_at.is_none() {
            p { "Check the discovery collector and wait for a fresh snapshot." }
        } @else if condition == "unknown" {
            p { "Check the latest readings in " (source) " or review your watchlist selection." }
        }
        @if let Some(url) = safe_url(s(&check["url"])) {
            a.attention-link href=(url) target="_blank" rel="noopener noreferrer" {
                "Open " (source) (icon("ArrowUpRight"))
            }
        }
        @if !job.is_null() && s(&job["key"]) == key { (hermes_result(job, None, false)) }
        @if state.agent_configured() && !agent_problem.is_empty() { p.attention-agent-hint id=(AGENT_HINT) { (agent_problem) } }
    }
}

fn composer_body(state: &State, composer: &Value, agent_problem: &str) -> Markup {
    let busy = state.writing();
    let reviewed = state.reviewed();
    let too_long = state.question_too_long();
    let invalid = state.question_invalid();
    html! {
        div class="attention-intro attention-question-context" {
            strong { (s(&composer["label"])) }
            (badge(state_name(composer)))
        }
        section.attention-shared-context aria-labelledby=(CONTEXT_HEADING) {
            h3 id=(CONTEXT_HEADING) { "Included with your question" }
            p { (reviewed.map_or("The alert details are unavailable. Refresh the alert before sending.", |(text, _)| text)) }
            @if state.alert_changed || reviewed.is_none() {
                button type="button" data-act="attention-refresh-alert" disabled[busy] { "Refresh alert" }
            }
        }
        div.attention-suggestions role="group" aria-label="Suggested questions" {
            @for (i, (label, _)) in question_suggestions(composer).into_iter().enumerate() {
                button type="button" data-act="attention-suggestion" data-id=(i) disabled[busy] { (label) }
            }
        }
        div.attention-question {
            label for=(QUESTION_ID) { "Your question" }
            textarea id=(QUESTION_ID) data-act="attention-question" placeholder="Pick a suggestion or write your own…"
                rows="3" disabled[busy] aria-describedby=(QUESTION_HINT) aria-invalid=[(too_long || invalid).then_some("true")] {
                @if state.question.starts_with('\n') { "\n" }
                (&state.question)
            }
            p id=(QUESTION_HINT) class=(if too_long || invalid { "attention-error" } else { "" }) {
                @if too_long { "Try a shorter question." }
                @else if invalid { "Use plain text without commands or attachment references." }
                @else { "The alert details above and your question go to Hermes and its model provider. Leave out passwords and private links." }
            }
        }
        @if !agent_problem.is_empty() { p.attention-error id=(AGENT_HINT) role="status" { (agent_problem) } }
        @if !state.write_error.is_empty() { p.attention-error role="alert" { (&state.write_error) } }
    }
}

fn composer_footer(state: &State, agent_problem: &str) -> Markup {
    let busy = state.writing();
    html! {
        button type="button" data-act="attention-back-check" disabled[busy] { "Cancel" }
        button class="primary attention-primary" type="button" data-act="attention-send"
            disabled[busy || !agent_problem.is_empty() || !state.can_send()]
            aria-describedby=[(!agent_problem.is_empty()).then_some(AGENT_HINT)] {
            (if busy { "Sending…" } else { "Send to Hermes" })
        }
    }
}

pub fn render(a: &App) -> Markup {
    if !active(a) {
        return html! {};
    }
    let state = &a.attention;
    let view = state.body();
    let selected = arr(&view["selected"]);
    let mut rows: Vec<_> = arr(&view["checks"])
        .iter()
        .filter(|item| selected.contains(&item["key"]))
        .collect();
    rows.sort_by_key(|check| state_rank(check));
    let head = headline(state.view.as_ref(), &rows, &state.error);
    let check = state
        .panel
        .as_ref()
        .and_then(Panel::check_key)
        .and_then(|key| selected_check(view, key));
    let snapshot_at =
        millis(&view["snapshotAt"]).or_else(|| check.and_then(|check| millis(&check["at"])));
    let agent_problem = state.agent_problem();
    html! {
        @if !idle(a) { (strip(state, &head)) }
        @if let Some(panel) = &state.panel {
            (dialog(state, panel, &head, &rows, check, snapshot_at, agent_problem))
        }
    }
}

fn strip(state: &State, head: &Headline) -> Markup {
    let described_by = if head.count.is_some() {
        format!("{SUMMARY_ID} {COUNT_ID}")
    } else {
        SUMMARY_ID.into()
    };
    html! {
        section.attention-strip aria-label="Selected service status" data-state=(head.state) {
            button.attention-open type="button" aria-label="Open watchlist" aria-describedby=(described_by)
                aria-haspopup="dialog" data-act="attention-open" {
                (mark(head.state))
                span.attention-strip-copy id=(SUMMARY_ID) {
                    strong aria-live="polite" { (head.title) }
                    small { (&head.summary) }
                }
                @if let Some(count) = &head.count { span.attention-count id=(COUNT_ID) { (count) } }
                (styled_icon("ChevronRight", "attention-chevron"))
            }
            button class="bare attention-gear" type="button" aria-label="Edit watchlist" aria-haspopup="dialog"
                data-act="attention-gear" disabled[state.view.is_none()] {
                (icon("Settings2"))
            }
        }
    }
}

fn dialog(
    state: &State,
    panel: &Panel,
    head: &Headline,
    rows: &[&Value],
    check: Option<&Value>,
    snapshot_at: Option<i64>,
    agent_problem: &str,
) -> Markup {
    let draft = state
        .draft
        .as_ref()
        .filter(|_| matches!(panel, Panel::Edit));
    let confirming = check.is_some() && matches!(panel, Panel::Confirm(_));
    let job = &state.body()["job"];
    let result = !job.is_null() && matches!(panel, Panel::Result);
    let title = if draft.is_some() {
        "Edit watchlist"
    } else if confirming {
        "Ask Hermes"
    } else if result {
        "Hermes request"
    } else {
        check.map_or("Watchlist", |check| s(&check["label"]))
    };
    let busy = state.writing();
    let (back, back_label) = if confirming {
        ("attention-back-check", "Back to check details")
    } else {
        ("attention-list", "Back to watchlist")
    };
    html! {
        dialog.attention-dialog data-modal="" aria-labelledby=(HEADING) {
            div class="sheet attention-sheet" {
                div.attention-sheet-head {
                    @if check.is_some() || result {
                        button.bare type="button" aria-label=(back_label) data-act=(back) disabled[busy] { (icon("ChevronLeft")) }
                    }
                    h2 id=(HEADING) tabindex="-1" { (title) }
                    button.bare type="button" aria-label="Close" data-act="attention-close" disabled[busy] { (icon("X")) }
                }
                div.attention-sheet-body {
                    @if let Some(draft) = draft {
                        (editor_body(draft, busy))
                    } @else if let Some(composer) = state.composer.as_ref().filter(|_| confirming) {
                        (composer_body(state, composer, agent_problem))
                    } @else if let Some(check) = check {
                        (detail_body(state, check, snapshot_at, agent_problem))
                    } @else if result {
                        @let key = s(&job["key"]);
                        @let name = arr(&state.body()["available"]).iter().find(|item| s(&item["key"]) == key)
                            .and_then(|item| item["label"].as_str());
                        (hermes_result(job, name, false))
                    } @else {
                        (watchlist_body(state, head, rows, snapshot_at))
                    }
                }
                div.attention-sheet-foot {
                    @if let Some(draft) = draft {
                        (editor_footer(state, draft))
                    } @else if confirming {
                        (composer_footer(state, agent_problem))
                    } @else {
                        @if check.is_some() {
                            @if state.agent_configured() {
                                button type="button" data-act="attention-compose" disabled[!agent_problem.is_empty()]
                                    aria-describedby=[(!agent_problem.is_empty()).then_some(AGENT_HINT)] { "Ask Hermes" }
                            }
                        } @else if !result {
                            button type="button" data-act="attention-edit" disabled[state.view.is_none()] {
                                (icon("Settings2")) "Edit watchlist"
                            }
                        }
                        button class="primary attention-primary" type="button" data-act="attention-close" { "Done" }
                    }
                }
            }
        }
    }
}

pub fn settings(a: &App) -> Markup {
    html! {
        @if a.admin() && !idle(a) {
            button.primary id=(SETTINGS_BUTTON) type="button" aria-haspopup="dialog" data-act="attention-settings" disabled[a.busy] {
                (if a.attention.settings_error.is_empty() { "Edit watchlist" } else { "Retry watchlist" })
            }
        }
    }
}

pub fn settings_summary(a: &App) -> Markup {
    html! {
        div.settings-row {
            div {
                strong { "Needs attention" }
                @if idle(a) {
                    small { "Optional. Connect a data source to choose service, storage and backup checks. " (sources_guide()) }
                } @else {
                    small {
                        "Choose individual service, storage and backup checks."
                        @if a.attention.view.is_some() && a.attention.agent_configured() {
                            " Send a check to Hermes from its status detail on Home."
                        }
                    }
                }
            }
        }
    }
}

pub fn settings_error(a: &App) -> Markup {
    html! {
        @if a.admin() && !a.attention.settings_error.is_empty() {
            p.settings-watchlist-error role="alert" { (&a.attention.settings_error) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(page: &str) -> App {
        App {
            page: page.into(),
            user: json!({"username": "demo", "role": "admin"}),
            ..Default::default()
        }
    }

    fn view(selected: &[&str], preview: &str, tag: &str) -> Value {
        json!({
            "snapshotAt": 1_798_396_860_000_i64,
            "selected": selected,
            "available": [
                {"key":"monitor:a","label":"Example monitor","source":"Uptime Kuma"},
                {"key":"disk:b","label":"Example disk","source":"Storage collector"},
            ],
            "checks": [
                {"key":"monitor:a","label":"Example monitor","source":"Uptime Kuma","state":"down",
                 "summary":"Monitor did not get a response","url":"javascript:alert(1)",
                 "diagnostic":{"kind":"http_status","status":503},"shareContext":preview,"contextTag":tag},
                {"key":"disk:b","label":"Example disk","source":"Storage collector","state":"warning",
                 "summary":"7% free","shareContext":"Example preview","contextTag":"tag-for-disk"},
            ],
            "maxChecks": 24, "agentAvailable": true, "job": null
        })
    }

    fn action(a: &mut App, name: &str) -> Effect {
        handle(
            a,
            &Action {
                name: name.into(),
                kind: "click".into(),
                ..Default::default()
            },
        )
    }

    fn event(a: &mut App, name: &str, kind: &str, id: &str, value: &str, checked: bool) -> Effect {
        handle(
            a,
            &Action {
                name: name.into(),
                kind: kind.into(),
                id: id.into(),
                value: value.into(),
                checked,
                ..Default::default()
            },
        )
    }

    fn request(effect: Effect, expected_path: &str, expected_method: &str) -> (u64, Value, String) {
        let Effect::Attention(id, path, method, body, tag) = effect else {
            panic!("expected Attention request, got {effect:?}");
        };
        assert_eq!(path, expected_path);
        assert_eq!(method, expected_method);
        (id, body, tag)
    }

    fn load(a: &mut App) {
        let (id, _, _) = request(refresh(a), "attention", "GET");
        response(
            a,
            id,
            200,
            view(&["monitor:a"], "Alert: Example", "preview-tag"),
            "\"original\"".into(),
        );
    }

    #[test]
    fn editor_owns_its_tag_and_ignores_a_poll_abandoned_by_a_save() {
        let mut a = app("home");
        load(&mut a);
        action(&mut a, "attention-gear");
        event(&mut a, "attention-toggle", "change", "disk:b", "", true);
        let (poll, _, _) = request(refresh(&mut a), "attention", "GET");
        response(
            &mut a,
            poll,
            200,
            view(&[], "Alert: Example", "preview-tag"),
            "\"newer\"".into(),
        );
        let (abandoned, _, _) = request(refresh(&mut a), "attention", "GET");
        let (save, payload, etag) = request(action(&mut a, "attention-save"), "attention", "PUT");
        assert_eq!(etag, "\"original\"");
        assert_eq!(payload, json!({"selected":["monitor:a","disk:b"]}));
        response(
            &mut a,
            save,
            412,
            json!({"error":"The saved watchlist changed."}),
            String::new(),
        );
        assert!(a.attention.conflict);
        response(
            &mut a,
            abandoned,
            200,
            view(&[], "", ""),
            "\"ignored\"".into(),
        );
        assert_eq!(a.attention.view.as_ref().unwrap().tag, "\"newer\"");

        let (poll, _, _) = request(refresh(&mut a), "attention", "GET");
        response(
            &mut a,
            poll,
            200,
            view(&[], "Alert: Example", "preview-tag"),
            "\"newer\"".into(),
        );
        assert!(
            render(&a)
                .into_string()
                .contains("The saved watchlist changed. Reloading discards this draft.")
        );
        let (reload, _, _) = request(
            action(&mut a, "attention-reload-selection"),
            "attention",
            "GET",
        );
        response(
            &mut a,
            reload,
            200,
            view(&["disk:b"], "", ""),
            "\"latest\"".into(),
        );
        let (save, payload, tag) = request(action(&mut a, "attention-save"), "attention", "PUT");
        assert_eq!(tag, "\"latest\"");
        assert_eq!(payload["selected"], json!(["disk:b"]));
        response(
            &mut a,
            save,
            200,
            view(&["disk:b"], "", ""),
            "\"saved\"".into(),
        );
        assert!(matches!(a.attention.panel, Some(Panel::List)));
    }

    #[test]
    fn a_plain_installation_shows_no_strip_or_hermes_controls() {
        let mut a = app("home");
        a.feed = json!({"state": "missing", "at": null});
        assert!(render(&a).into_string().is_empty());
        let mut empty = view(&[], "", "");
        empty["available"] = json!([]);
        empty["agentAvailable"] = json!(false);
        empty["agentConfigured"] = json!(false);
        let (id, _, _) = request(refresh(&mut a), "attention", "GET");
        response(&mut a, id, 200, empty, "\"v1\"".into());
        assert!(render(&a).into_string().is_empty());
        assert!(settings(&a).into_string().is_empty());
        assert!(!settings_summary(&a).into_string().contains("Hermes"));

        // An unreadable watchlist or feed is a problem to report, not a clean start.
        a.attention.error = "Unable to read watchlist.".into();
        assert!(render(&a).into_string().contains("attention-strip"));
        a.attention.error.clear();
        a.feed_failed = true;
        assert!(render(&a).into_string().contains("attention-strip"));
    }

    #[test]
    fn hermes_controls_need_a_configured_handoff_and_explain_an_outage() {
        for (configured, shown) in [(false, false), (true, true)] {
            let mut a = app("home");
            a.feed = json!({"state": "missing"});
            let mut body = view(&["monitor:a"], "Alert: Example", "preview-tag");
            body["agentAvailable"] = json!(false);
            body["agentConfigured"] = json!(configured);
            let (id, _, _) = request(refresh(&mut a), "attention", "GET");
            response(&mut a, id, 200, body, "\"v1\"".into());
            action(&mut a, "attention-open");
            event(&mut a, "attention-detail", "click", "monitor:a", "", false);
            let page = render(&a).into_string();
            assert!(page.contains("attention-strip"), "saved checks keep the strip");
            assert_eq!(page.contains("Ask Hermes"), shown);
            assert_eq!(page.contains("Hermes integration is unavailable"), shown);
            assert!(matches!(action(&mut a, "attention-compose"), Effect::None));
        }
    }

    #[test]
    fn settings_cancels_pending_edits_and_retries_an_initial_failure() {
        let mut a = app("settings");
        let (id, _, _) = request(refresh(&mut a), "attention", "GET");
        assert!(matches!(action(&mut a, "attention-settings"), Effect::None));
        assert!(a.attention.panel.is_none());
        cancel_settings(&mut a);
        response(
            &mut a,
            id,
            200,
            view(&["monitor:a"], "", ""),
            "\"v1\"".into(),
        );
        assert!(a.attention.panel.is_none());
        action(&mut a, "attention-settings");
        assert!(matches!(a.attention.panel, Some(Panel::Edit)));
        assert!(
            matches!(action(&mut a, "attention-close"), Effect::Focus(selector) if selector == "#attention-settings-button")
        );

        let mut a = app("settings");
        let (id, _, _) = request(action(&mut a, "attention-settings"), "attention", "GET");
        response(
            &mut a,
            id,
            503,
            json!({"error":"Watchlist data could not be read."}),
            String::new(),
        );
        assert!(settings(&a).into_string().contains("Retry watchlist"));
        assert!(
            settings_error(&a)
                .into_string()
                .contains("Watchlist data could not be read.")
        );

        let (retry, _, _) = request(action(&mut a, "attention-settings"), "attention", "GET");
        a.panel = "Search".into();
        assert!(matches!(sync(&mut a), Effect::None));
        a.panel.clear();
        let (replacement, _, _) = request(sync(&mut a), "attention", "GET");
        response(
            &mut a,
            retry,
            503,
            json!({"error":"Obsolete error"}),
            String::new(),
        );
        response(
            &mut a,
            replacement,
            200,
            view(&["monitor:a"], "", ""),
            "\"v2\"".into(),
        );
        assert!(a.attention.panel.is_none());
        assert!(settings_error(&a).into_string().is_empty());
    }

    #[test]
    fn composer_keeps_the_reviewed_preview_until_explicit_reload_and_send() {
        let mut a = app("home");
        load(&mut a);
        action(&mut a, "attention-open");
        event(&mut a, "attention-detail", "click", "monitor:a", "", false);
        assert!(!render(&a).into_string().contains("href=\"javascript:"));
        action(&mut a, "attention-compose");
        event(&mut a, "attention-suggestion", "click", "0", "", false);
        assert_eq!(
            a.attention.question,
            "What does HTTP 503 mean for this check?"
        );
        let question = "\nWhat should I check? 🔧 ";
        event(&mut a, "attention-question", "input", "", question, false);

        let (poll, _, _) = request(refresh(&mut a), "attention", "GET");
        let latest = view(&["monitor:a"], "Alert: Updated", "updated-tag");
        response(&mut a, poll, 200, latest.clone(), "\"v2\"".into());
        let (send, payload, etag) =
            request(action(&mut a, "attention-send"), "attention/hermes", "POST");
        assert!(etag.is_empty());
        assert_eq!(
            payload,
            json!({
                "key":"monitor:a", "message":question, "context":"Alert: Example", "contextTag":"preview-tag"
            })
        );
        response(
            &mut a,
            send,
            412,
            json!({"error":"The alert changed."}),
            String::new(),
        );
        assert!(matches!(action(&mut a, "attention-send"), Effect::None));
        let (reload, _, _) = request(
            action(&mut a, "attention-refresh-alert"),
            "attention",
            "GET",
        );
        assert!(matches!(
            response(&mut a, reload, 200, latest, "\"v2\"".into()),
            Effect::None
        ));
        let (send, payload, _) =
            request(action(&mut a, "attention-send"), "attention/hermes", "POST");
        assert_eq!(
            payload,
            json!({
                "key":"monitor:a", "message":question, "context":"Alert: Updated", "contextTag":"updated-tag"
            })
        );
        response(
            &mut a,
            send,
            202,
            json!({"job":{"id":"fixture","key":"monitor:a","state":"queued"}}),
            String::new(),
        );
        assert!(matches!(a.attention.panel, Some(Panel::Detail(_))));
        assert!(
            render(&a)
                .into_string()
                .contains("Not yet confirmed by Hermes.")
        );
        assert!(matches!(action(&mut a, "attention-compose"), Effect::None));

        let (poll, _, _) = request(refresh(&mut a), "attention", "GET");
        let mut no_longer_selected = view(&[], "", "");
        no_longer_selected["job"] = json!({
            "id":"fixture","key":"monitor:a","state":"completed","answer":"<strong>Plain text</strong>"
        });
        response(&mut a, poll, 200, no_longer_selected, "\"v3\"".into());
        action(&mut a, "attention-result");
        assert!(matches!(a.attention.panel, Some(Panel::Result)));
        assert!(
            render(&a)
                .into_string()
                .contains("&lt;strong&gt;Plain text&lt;/strong&gt;")
        );
    }

    #[test]
    fn composer_counts_the_attached_preview_and_rejects_unsafe_question_text() {
        let mut state = State {
            composer: Some(json!({
                "shareContext":"Preview 🔧", "contextTag":"token",
            })),
            ..Default::default()
        };
        let remaining = 600 - "Preview 🔧".len() - QUESTION_FRAME.len();
        state.question = "å".repeat(remaining / 2) + &"x".repeat(remaining % 2);
        assert!(state.can_send());
        state.question.push('x');
        assert!(!state.can_send());
        for text in [
            "  \n\t ",
            "\u{200d}",
            " /status",
            "Check @file:example",
            "@stagedé",
            "Hidden\u{202e}text",
        ] {
            state.question = text.into();
            assert!(!state.can_send(), "{text:?}");
        }
        state.question = "Ask\t\nabout @different and ZWJ\u{200d}.".into();
        assert!(state.can_send());
        state.question_malformed = true;
        assert!(!state.can_send());
    }
}
