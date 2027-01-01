//! One account's dashboard as a file: export, and import with a preview.
//! The server stays the authority on what can be saved.
use crate::*;
use maud::{Markup, html};

const FORMAT: &str = "lumo-dashboard";
const VERSION: u64 = 1;
const FIELDS: [&str; 5] = ["apps", "favorites", "theme", "cards", "groups"];
/// The server accepts 1 MiB. Exported files are indented, so leave room for that.
pub const FILE_LIMIT: usize = 2 * 1024 * 1024;
const FILE_ERROR: &str = "Could not read this file. Use a dashboard file under 2 MB.";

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
        return Err("This dashboard file is incomplete or damaged.");
    }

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
        p { "Choose a file made with Export dashboard. Nothing changes until you confirm." }
        label.file {
            (icon("FileUp"))
            "Choose dashboard file"
            input aria-label="Dashboard file" type="file" accept=".json,application/json"
                disabled[a.busy || state.loading] data-act="transfer-file";
        }
        @if state.loading {
            p role="status" { "Reading file…" }
        }
        @if !state.message.is_empty() {
            p role="alert" { (state.message) }
        }
        @if let Some(preview) = &state.preview {
            (review(a, preview))
        }
    }
}

fn review(a: &App, preview: &Preview) -> Markup {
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
        div.between {
            button type="button" data-act="close" disabled[a.busy] { "Cancel" }
            button.danger type="button" data-act="transfer-confirm" disabled[a.busy] { "Replace dashboard" }
        }
    }
}
