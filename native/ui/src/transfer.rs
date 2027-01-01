//! One account's dashboard as a file: export, and import with a preview.
//! The server stays the authority on what can be saved.
use crate::*;
use maud::{Markup, html};
use std::collections::HashSet;

const FORMAT: &str = "lumo-dashboard";
const VERSION: u64 = 1;
const FIELDS: [&str; 5] = ["apps", "favorites", "theme", "cards", "groups"];
/// The largest dashboard save the server accepts.
const SAVE_LIMIT: usize = 1024 * 1024;
/// Exported files are indented, so a file may be larger than the save it leads to.
pub const FILE_LIMIT: usize = 2 * SAVE_LIMIT;
const FILE_ERROR: &str = "Could not read this file. Use a dashboard file under 2 MB.";
const TOO_LARGE: &str = "This dashboard is too large to import. Lumo can save at most 1 MiB.";
const DAMAGED: &str = "This dashboard file is incomplete or damaged.";

#[derive(Default)]
pub struct State {
    loading: bool,
    message: String,
    preview: Option<Preview>,
}

struct Preview {
    file: String,
    exported: String,
    dashboard: Value,
    /// Cards this account may not save.
    left_out: Vec<String>,
    /// Cards that keep their place but lose operator volumes.
    trimmed: usize,
}

fn pick(source: &Value) -> Value {
    Value::Object(
        FIELDS
            .iter()
            .map(|&field| (field.to_owned(), source[field].clone()))
            .collect(),
    )
}

/// Only the dashboard fields: nothing about the account, the feed or the Watchlist.
#[cfg(target_arch = "wasm32")]
pub fn export(data: &Value, at: &str) -> String {
    let file = json!({
        "format": FORMAT, "version": VERSION, "exportedAt": at, "dashboard": pick(data),
    });
    format!("{file:#}\n")
}

/// The server rules that are cheap to check here, so that a file it is sure to refuse is not
/// offered for confirmation. The server still validates everything.
fn check(source: &Value) -> Result<(), &'static str> {
    let mut apps = HashSet::new();
    for app in arr(&source["apps"]) {
        if !apps.insert(app["id"].as_str().ok_or(DAMAGED)?) {
            return Err("This file uses the same app ID twice.");
        }
        if safe_url(s(&app["url"])).is_none() {
            return Err("An app in this file needs an HTTP or HTTPS address without credentials.");
        }
    }
    let mut favorites = HashSet::new();
    for id in arr(&source["favorites"]) {
        if !apps.contains(s(id)) {
            return Err("A favorite in this file points to an app that is not in it.");
        }
        if !favorites.insert(s(id)) {
            return Err("This file lists the same favorite twice.");
        }
    }
    let mut cards = HashSet::new();
    for card in arr(&source["cards"]) {
        if !studio::known(s(&card["type"])) {
            return Err("This file has a card of a type that Lumo does not know.");
        }
        if !cards.insert(card["id"].as_str().ok_or(DAMAGED)?) {
            return Err("This file uses the same card ID twice.");
        }
    }
    let mut groups = HashSet::new();
    let mut grouped = HashSet::new();
    for group in arr(&source["groups"]) {
        if !groups.insert(group["id"].as_str().ok_or(DAMAGED)?) {
            return Err("This file uses the same group ID twice.");
        }
        for item in group["items"].as_array().ok_or(DAMAGED)? {
            if !apps.contains(s(item)) {
                return Err("A group in this file points to an app that is not in it.");
            }
            if !grouped.insert(s(item)) {
                return Err("An app in this file is grouped more than once.");
            }
        }
    }
    Ok(())
}

fn read(text: &str, admin: bool) -> Result<Preview, &'static str> {
    if text.len() > FILE_LIMIT {
        return Err(FILE_ERROR);
    }
    let file: Value = serde_json::from_str(text).map_err(|_| "This file is not valid JSON.")?;
    if file["format"] != FORMAT {
        return Err("This is not a Lumo dashboard file.");
    }
    if file["version"] != VERSION {
        return Err("This version of Lumo cannot read that dashboard file format.");
    }
    let source = &file["dashboard"];
    let list = |field: &str, valid: fn(&Value) -> bool| {
        source[field]
            .as_array()
            .is_some_and(|items| items.iter().all(valid))
    };
    if !(list("apps", Value::is_object)
        && list("favorites", Value::is_string)
        && list("cards", Value::is_object)
        && list("groups", Value::is_object)
        && source["theme"].is_string())
    {
        return Err(DAMAGED);
    }
    check(source)?;

    let mut dashboard = pick(source);
    let mut left_out = Vec::new();
    let mut trimmed = 0;
    if !admin {
        let mut cards = Vec::new();
        for card in arr(&source["cards"]) {
            match studio::member_version(card.clone()) {
                Some(allowed) => {
                    trimmed += usize::from(allowed != *card);
                    cards.push(allowed);
                }
                None => left_out.push(studio::card_name(card).to_owned()),
            }
        }
        dashboard["cards"] = Value::Array(cards);
    }
    Ok(Preview {
        file: String::new(),
        exported: s(&file["exportedAt"]).chars().take(10).collect(),
        dashboard,
        left_out,
        trimmed,
    })
}

pub fn handle(a: &mut App, e: &Action) -> Effect {
    if a.panel != "Import dashboard" || a.busy {
        return Effect::None;
    }
    match (e.kind.as_str(), e.name.as_str()) {
        ("change", "transfer-file-start") => {
            a.error.clear();
            a.transfer = State {
                loading: true,
                ..Default::default()
            };
        }
        ("change", "transfer-file-error") if a.transfer.loading => {
            a.transfer.loading = false;
            a.transfer.message = FILE_ERROR.into();
        }
        ("change", "transfer-file") if a.transfer.loading => {
            a.transfer.loading = false;
            match read(&e.value, a.admin()) {
                Ok(preview)
                    if merged(&a.data, &preview.dashboard).to_string().len() > SAVE_LIMIT =>
                {
                    a.transfer.message = TOO_LARGE.into();
                }
                Ok(preview) => {
                    a.transfer.preview = Some(Preview {
                        file: e.extra.clone(),
                        ..preview
                    });
                }
                Err(message) => a.transfer.message = message.into(),
            }
        }
        ("click", "transfer-confirm") if a.data.is_object() => {
            if let Some(preview) = &a.transfer.preview {
                return Effect::Save(preview.dashboard.clone(), true);
            }
        }
        _ => {}
    }
    Effect::None
}

pub fn render(a: &App) -> Markup {
    let state = &a.transfer;
    html! {
        p {
            "Choose a file made with Export dashboard. A dashboard can be at most 1 MiB. "
            "Nothing changes until you confirm."
        }
        label.file {
            (icon("FileUp"))
            "Choose dashboard file"
            // Not disabled while reading: that would drop keyboard focus out of the dialog.
            input aria-label="Dashboard file" type="file" accept=".json,application/json"
                disabled[a.busy] data-act="transfer-file";
        }
        div.dialog-error {
            @if !state.message.is_empty() {
                p role="alert" { (state.message) }
            }
        }
        // Always present, so that its new content is announced.
        div.transfer-preview role="status" {
            @if state.loading {
                p { "Reading file…" }
            }
            @if let Some(preview) = &state.preview {
                (summary(a, preview))
            }
        }
        @if state.preview.is_some() {
            div.between {
                button type="button" data-act="close" disabled[a.busy] { "Cancel" }
                // aria-disabled keeps focus here while saving and after a refusal.
                button.danger type="button" data-act="transfer-confirm"
                    aria-disabled=(a.busy.to_string()) { "Replace dashboard" }
            }
        }
    }
}

fn summary(a: &App, preview: &Preview) -> Markup {
    let total = |data: &Value, field: &str, one: &str, many: &str| {
        settings::count(arr(&data[field]).len(), one, many)
    };
    html! {
        p {
            b { (preview.file) }
            @if !preview.exported.is_empty() { " · exported " (preview.exported) }
        }
        p { "Importing replaces your current dashboard:" }
        ul.transfer-counts {
            @for (field, one, many) in [
                ("apps", "app", "apps"),
                ("groups", "group", "groups"),
                ("favorites", "favorite", "favorites"),
                ("cards", "card", "cards"),
            ] {
                li {
                    b { (total(&preview.dashboard, field, one, many)) }
                    ", replacing " (total(&a.data, field, one, many))
                }
            }
            li { "Theme: " (s(&preview.dashboard["theme"])) }
        }
        @if !preview.left_out.is_empty() {
            p {
                "Left out, because only administrators can use "
                (if preview.left_out.len() == 1 { "this card: " } else { "these cards: " })
                (preview.left_out.join(", ")) "."
            }
        }
        @if preview.trimmed > 0 {
            p {
                "Volumes that only administrators can see are removed from "
                (settings::count(preview.trimmed, "storage card", "storage cards")) "."
            }
        }
    }
}
