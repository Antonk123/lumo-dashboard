use crate::library::{ICONS, brands, guess};
use crate::*;
use maud::{Markup, html};
use std::collections::HashSet;

#[derive(Default)]
pub struct State {
    favorite_filter: String,
    group_name: String,
    group_items: Vec<String>,
    confirm_ungroup: bool,
    name: String,
    url: String,
    category: String,
    description: String,
    brand_query: String,
    icon: String,
    manual_icon: bool,
    app_error: String,
    source: Option<String>,
    deleting: bool,
    /// Control to focus once the next save succeeds.
    pub refocus: Option<String>,
}

fn by_id<'a>(items: &'a Value, id: &str) -> Option<&'a Value> {
    arr(items).iter().find(|item| item["id"] == id)
}

fn app_to_edit(a: &App) -> Option<&Value> {
    if a.panel == "Edit app" {
        by_id(&a.data["apps"], &a.selected)
    } else {
        None
    }
}

fn group_to_edit(a: &App) -> Option<&Value> {
    if a.panel == "Edit group" {
        by_id(&a.data["groups"], &a.selected)
    } else {
        None
    }
}

pub fn init(a: &mut App) {
    let mut state = State::default();
    match a.panel.as_str() {
        "Search" => a.query.clear(),
        "New group" | "Edit group" => {
            if let Some(group) = group_to_edit(a) {
                state.group_name = s(&group["name"]).to_owned();
                state.group_items = arr(&group["items"])
                    .iter()
                    .map(|id| s(id).to_owned())
                    .collect();
            }
        }
        "Review app" => {
            if let Some(row) = discover::draft(a) {
                state.name = s(&row["name"]).to_owned();
                state.url = s(&row["url"]).to_owned();
                state.category = s(&row["category"]).to_owned();
                state.icon = discover::guessed_icon(&state.name);
            }
        }
        "New app" | "Edit app" => {
            state.icon = "globe".into();
            state.category = "Home".into();
            if let Some(app) = app_to_edit(a) {
                state.name = s(&app["name"]).to_owned();
                state.url = s(&app["url"]).to_owned();
                state.description = s(&app["description"]).to_owned();
                if let Some(category) = app["category"].as_str().filter(|v| !v.is_empty()) {
                    state.category = category.to_owned();
                }
                state.icon = library::app_icon(app).to_owned();
                state.manual_icon = true;
            }
        }
        _ => {}
    }
    a.editors = state;
}

pub fn handle(a: &mut App, e: &Action) -> Effect {
    match a.panel.as_str() {
        "Favorites" => return handle_favorites(a, e),
        "App order" => return handle_order(a, e),
        "New group" | "Edit group" => return handle_group(a, e),
        "New app" | "Edit app" | "Review app" => return handle_app(a, e),
        "Search" => match (e.kind.as_str(), e.name.as_str()) {
            ("input", "edit-search") if a.query != e.value => {
                a.query.clone_from(&e.value);
                reset_results_scroll();
            }
            ("click", "edit-open-group") if by_id(&a.data["groups"], &e.id).is_some() => {
                a.show("App group", &e.id);
            }
            _ => {}
        },
        "App group"
            if e.kind == "click"
                && e.name == "edit-settings-group"
                && !a.busy
                && by_id(&a.data["groups"], &a.selected).is_some() =>
        {
            let id = a.selected.clone();
            a.show("Edit group", &id);
        }
        _ => {}
    }
    Effect::None
}

pub fn render(a: &App) -> Markup {
    match a.panel.as_str() {
        "Favorites" => render_favorites(a),
        "App order" => render_order(a),
        "App group" => render_folder(a),
        "New group" | "Edit group" => render_group(a),
        "New app" | "Edit app" | "Review app" => render_app(a),
        "Search" => render_search(a),
        _ => html! {},
    }
}

fn reset_results_scroll() {
    #[cfg(target_arch = "wasm32")]
    if let Some(results) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| {
            document
                .query_selector("dialog .sheet-results")
                .ok()
                .flatten()
        })
    {
        results.set_scroll_top(0);
        results.set_scroll_left(0);
    }
}

fn handle_favorites(a: &mut App, e: &Action) -> Effect {
    if e.kind == "input" && e.name == "edit-favorites-filter" {
        a.editors.favorite_filter.clone_from(&e.value);
        reset_results_scroll();
        return Effect::None;
    }
    if e.kind != "click" || a.busy || by_id(&a.data["apps"], &e.id).is_none() {
        return Effect::None;
    }
    let favorites = arr(&a.data["favorites"]);
    match e.name.as_str() {
        "edit-favorite-toggle" => {
            let mut next = favorites.to_vec();
            if favorites.iter().any(|id| id == &e.id) {
                next.retain(|id| id != &e.id);
            } else if favorites.len() >= 8 {
                a.error = "Remove a favorite to make room for another.".into();
                return Effect::None;
            } else {
                next.push(json!(e.id));
            }
            Effect::Save(json!({ "favorites": next }), false)
        }
        "edit-favorite-move" => {
            let mut next: Vec<_> = favorites
                .iter()
                .filter(|id| by_id(&a.data["apps"], s(id)).is_some())
                .cloned()
                .collect();
            let Some(index) = next.iter().position(|id| id == &e.id) else {
                return Effect::None;
            };
            let other = match e.extra.as_str() {
                "up" if index > 0 => index - 1,
                "down" if index + 1 < next.len() => index + 1,
                _ => return Effect::None,
            };
            next.swap(index, other);
            Effect::Save(json!({ "favorites": next }), false)
        }
        _ => Effect::None,
    }
}

fn render_favorites(a: &App) -> Markup {
    let apps = arr(&a.data["apps"]);
    let pins: Vec<_> = arr(&a.data["favorites"])
        .iter()
        .filter_map(|id| by_id(&a.data["apps"], s(id)))
        .collect();
    let items: Vec<_> = pins
        .iter()
        .copied()
        .chain(apps.iter().filter(|app| !pins.contains(app)))
        .filter(|app| matching(app, &a.editors.favorite_filter))
        .collect();
    html! {
        p aria-live="polite" { (pins.len()) " of 8 pinned · Changes save immediately." }
        input type="search" aria-label="Search favorites and apps" placeholder="Search favorites and apps"
            value=(a.editors.favorite_filter) data-act="edit-favorites-filter";
        div.sheet-results aria-busy=(a.busy.to_string()) {
            @for app in &items {
                @let id = s(&app["id"]);
                @let name = s(&app["name"]);
                @let index = pins.iter().position(|pin| pin["id"] == id);
                div.favorite-row {
                    button.result aria-pressed=(index.is_some().to_string()) aria-disabled=(a.busy.to_string())
                        data-act="edit-favorite-toggle" data-id=(id) {
                        @if let Some(index) = index {
                            span.pin-number { (index + 1) }
                        }
                        (symbol(library::app_icon(app)))
                        b { (name) }
                        (icon(if index.is_some() { "Check" } else { "Plus" }))
                    }
                    @if let Some(index) = index {
                        (move_buttons(a, "edit-favorite-move", app, index, pins.len()))
                    }
                }
            }
            @if items.is_empty() {
                p { (if apps.is_empty() { "Add an app before choosing favorites." } else { "No matching apps." }) }
            }
        }
    }
}

fn move_buttons(a: &App, action: &str, app: &Value, index: usize, len: usize) -> Markup {
    let id = s(&app["id"]);
    let name = s(&app["name"]);
    let first = index == 0;
    let last = index + 1 == len;
    html! {
        button.bare aria-label=(format!("Move {name} up")) disabled[first]
            aria-disabled=((a.busy || first).to_string()) data-act=(action)
            data-id=(id) data-extra="up" { (icon("ArrowUp")) }
        button.bare aria-label=(format!("Move {name} down")) disabled[last]
            aria-disabled=((a.busy || last).to_string()) data-act=(action)
            data-id=(id) data-extra="down" { (icon("ArrowDown")) }
    }
}

fn handle_order(a: &mut App, e: &Action) -> Effect {
    if e.kind != "click" || e.name != "edit-order-move" || a.busy {
        return Effect::None;
    }
    let mut apps = arr(&a.data["apps"]).to_vec();
    let Some(index) = apps.iter().position(|app| app["id"] == e.id) else {
        return Effect::None;
    };
    let other = match e.extra.as_str() {
        "up" if index > 0 => index - 1,
        "down" if index + 1 < apps.len() => index + 1,
        _ => return Effect::None,
    };
    apps.swap(index, other);
    // Rows are patched in place, so focus would stay with the displaced app.
    // An arrow that reaches an end is disabled; use the opposite one there.
    let direction = if other == 0 {
        "down"
    } else if other + 1 == apps.len() {
        "up"
    } else {
        &e.extra
    };
    a.editors.refocus = Some(format!(
        "dialog [data-id=\"{}\"][data-extra={direction}]",
        e.id
    ));
    Effect::Save(json!({ "apps": apps }), false)
}

fn render_order(a: &App) -> Markup {
    let apps = arr(&a.data["apps"]);
    html! {
        p { "Changes save immediately." }
        div.sheet-results aria-busy=(a.busy.to_string()) {
            @for (index, app) in apps.iter().enumerate() {
                div.favorite-row {
                    div.result {
                        span.pin-number { (index + 1) }
                        (symbol(library::app_icon(app)))
                        b { (s(&app["name"])) }
                    }
                    (move_buttons(a, "edit-order-move", app, index, apps.len()))
                }
            }
        }
    }
}

fn render_folder(a: &App) -> Markup {
    html! {
        @if let Some(group) = by_id(&a.data["groups"], &a.selected) {
            div.between.folderTitle {
                h3 { (s(&group["name"])) }
                button data-act="edit-settings-group" disabled[a.busy] {
                    (icon("Settings2")) "Edit group"
                }
            }
            div.folderEntries {
                @for app in arr(&group["items"]).iter().filter_map(|id| by_id(&a.data["apps"], s(id))) {
                    (crate::board::app_row(a, app))
                }
            }
        }
    }
}

fn other_groups(a: &App) -> impl Iterator<Item = &Value> {
    let current_id = group_to_edit(a).map(|g| s(&g["id"]));
    arr(&a.data["groups"])
        .iter()
        .filter(move |g| Some(s(&g["id"])) != current_id)
}

fn duplicate_group_name(a: &App) -> bool {
    let name = a.editors.group_name.trim().to_lowercase();
    other_groups(a).any(|g| s(&g["name"]).to_lowercase() == name)
}

fn taken_items(a: &App) -> impl Iterator<Item = &str> {
    other_groups(a).flat_map(|group| arr(&group["items"]).iter().map(s))
}

fn handle_group(a: &mut App, e: &Action) -> Effect {
    if e.kind == "input" && e.name == "edit-group-name" {
        a.editors.group_name.clone_from(&e.value);
        return Effect::None;
    }
    if a.busy {
        return Effect::None;
    }
    let group = group_to_edit(a);
    match (e.kind.as_str(), e.name.as_str()) {
        ("click", "edit-group-item")
            if by_id(&a.data["apps"], &e.id).is_some() && !taken_items(a).any(|id| id == e.id) =>
        {
            let items = &mut a.editors.group_items;
            if let Some(index) = items.iter().position(|id| id == &e.id) {
                items.remove(index);
            } else {
                items.push(e.id.clone());
            }
        }
        ("submit", "edit-group-save") => {
            let name = a.editors.group_name.trim();
            let items = &a.editors.group_items;
            if name.is_empty() || items.is_empty() || duplicate_group_name(a) {
                return Effect::None;
            }
            let id = group.map_or_else(uid, |group| s(&group["id"]).to_owned());
            let next = json!({ "id": id, "name": name, "items": items });
            let mut groups = arr(&a.data["groups"]).to_vec();
            if let Some(existing) = groups.iter_mut().find(|group| group["id"] == id) {
                *existing = next;
            } else {
                groups.push(next);
            }
            return Effect::Save(json!({ "groups": groups }), true);
        }
        ("click", "edit-group-ungroup") if group.is_some() => {
            if a.editors.confirm_ungroup {
                let groups: Vec<_> = other_groups(a).collect();
                return Effect::Save(json!({ "groups": groups }), true);
            }
            a.editors.confirm_ungroup = true;
        }
        _ => {}
    }
    Effect::None
}

fn render_group(a: &App) -> Markup {
    let state = &a.editors;
    let taken: HashSet<_> = taken_items(a).collect();
    let available: Vec<_> = arr(&a.data["apps"])
        .iter()
        .filter(|app| !taken.contains(s(&app["id"])))
        .collect();
    let duplicate = duplicate_group_name(a);
    let disabled =
        a.busy || state.group_name.trim().is_empty() || state.group_items.is_empty() || duplicate;
    html! {
        form data-act="edit-group-save" {
            label {
                "Group name"
                input required value=(state.group_name) maxlength="36" placeholder="Media tools"
                    data-act="edit-group-name";
            }
            @if duplicate {
                small { "Choose a different group name." }
            }
            p {
                @if available.is_empty() { "Add an ungrouped app first." }
                @else { "Select shortcuts. Favorites stay on your home screen." }
            }
            div.groupChoices {
                @for app in available {
                    @let id = s(&app["id"]);
                    @let name = s(&app["name"]);
                    @let picked = state.group_items.iter().any(|item| item == id);
                    button.result type="button" aria-pressed=(picked.to_string())
                        aria-label=(format!("Include {name}")) disabled[a.busy]
                        data-act="edit-group-item" data-id=(id) {
                        (icon(if picked { "Check" } else { "Plus" }))
                        b { (name) }
                        small { (url_hostname(s(&app["url"]))) }
                    }
                }
            }
            button.primary disabled[disabled] { "Save group" }
            @if group_to_edit(a).is_some() {
                button.danger type="button" disabled[a.busy] data-act="edit-group-ungroup" {
                    (icon("FolderOpen"))
                    (if state.confirm_ungroup { "Confirm ungroup · Keep apps" } else { "Ungroup" })
                }
            }
        }
    }
}

fn handle_app(a: &mut App, e: &Action) -> Effect {
    match (e.kind.as_str(), e.name.as_str()) {
        ("input", "edit-app-name") => {
            a.editors.name.clone_from(&e.value);
            if !a.editors.manual_icon {
                let suggested = guess(&e.value);
                a.editors.icon = if suggested.is_empty() {
                    "globe".into()
                } else {
                    suggested
                };
            }
        }
        ("input", "edit-app-url") => a.editors.url.clone_from(&e.value),
        ("change", "edit-app-source") if a.admin() && app_to_edit(a).is_some() && !a.busy => {
            a.editors.source = Some(e.value.clone());
        }
        ("input", "edit-app-category") => a.editors.category.clone_from(&e.value),
        ("input", "edit-app-description") => a.editors.description.clone_from(&e.value),
        ("input", "edit-brand-filter") => a.editors.brand_query.clone_from(&e.value),
        ("click", "edit-app-icon")
            if brands()
                .chain(ICONS.iter().copied())
                .any(|(key, _)| key == e.id) =>
        {
            a.editors.icon.clone_from(&e.id);
            a.editors.manual_icon = true;
        }
        ("click", "edit-app-delete") if !a.busy && app_to_edit(a).is_some() => {
            a.editors.deleting = true;
            return Effect::Focus("[data-act=edit-app-delete-cancel]".into());
        }
        ("click", "edit-app-delete-cancel") if !a.busy && a.editors.deleting => {
            a.editors.deleting = false;
            return Effect::Focus("[data-act=edit-app-delete]".into());
        }
        ("click", "edit-app-delete-confirm") if !a.busy && a.editors.deleting => {
            if let Some(app) = app_to_edit(a) {
                return remove_app(a, s(&app["id"]));
            }
        }
        ("submit", "edit-app-save") if !a.busy && !a.editors.deleting => {
            return save_app(a, &e.fields);
        }
        _ => {}
    }
    Effect::None
}

fn save_app(a: &mut App, fields: &Value) -> Effect {
    let state = &mut a.editors;
    for (key, draft) in [
        ("name", &mut state.name),
        ("url", &mut state.url),
        ("category", &mut state.category),
        ("description", &mut state.description),
    ] {
        if let Some(value) = fields[key].as_str() {
            *draft = value.to_owned();
        }
    }
    let Some(url) = safe_url(state.url.trim())
        .filter(|_| !state.name.trim().is_empty() && !state.category.trim().is_empty())
    else {
        state.app_error =
            "Use a name, category and an HTTP or HTTPS address without credentials.".into();
        return Effect::None;
    };
    let existing = app_to_edit(a);
    let origin = if a.panel == "Review app" {
        let Some(row) = discover::current_draft(a) else {
            return Effect::None;
        };
        let destination = discover::key_for(&url);
        if arr(&a.data["apps"])
            .iter()
            .any(|app| discover::key_for(s(&app["url"])) == destination)
        {
            a.editors.app_error =
                "This URL is already saved. Edit the existing app instead.".into();
            return Effect::None;
        }
        Some(discover::fingerprint(&discover::key_for(s(&row["url"]))))
    } else if let Some(app) = existing {
        let source = effective_source(a, app);
        if a.editors.source.is_some()
            && let Some(key) = &source
            && !source_options(a).iter().any(|(id, _)| id == key)
        {
            a.editors.app_error = "Source unavailable. Review the status source again.".into();
            return Effect::None;
        }
        source
    } else {
        None
    };
    let id = existing.map_or_else(uid, |app| s(&app["id"]).to_owned());
    let mut next = json!({
        "id": id, "name": a.editors.name.trim(), "url": url, "category": a.editors.category.trim(),
        "description": a.editors.description.trim(), "icon": library::save_icon(&a.editors.name, &a.editors.icon),
    });
    if let Some(key) = origin {
        next["discoveryKey"] = json!(key);
    }
    let mut apps = arr(&a.data["apps"]).to_vec();
    if let Some(app) = apps.iter_mut().find(|app| app["id"] == id) {
        *app = next;
    } else {
        apps.push(next);
    }
    Effect::Save(json!({ "apps": apps }), true)
}

fn remove_app(a: &App, id: &str) -> Effect {
    let apps: Vec<_> = arr(&a.data["apps"])
        .iter()
        .filter(|app| app["id"] != id)
        .collect();
    let favorites: Vec<_> = arr(&a.data["favorites"])
        .iter()
        .filter(|item| *item != id)
        .collect();
    let groups: Vec<_> = arr(&a.data["groups"])
        .iter()
        .filter_map(|group| {
            let members: Vec<_> = arr(&group["items"])
                .iter()
                .filter(|item| *item != id)
                .collect();
            if members.is_empty() {
                return None;
            }
            let mut next = group.clone();
            next["items"] = json!(members);
            Some(next)
        })
        .collect();
    Effect::Save(
        json!({ "apps": apps, "groups": groups, "favorites": favorites }),
        true,
    )
}

fn source_options(a: &App) -> Vec<(String, &Value)> {
    if !a.admin() || a.feed_failed || a.feed_pending || !fresh(&a.feed) {
        return vec![];
    }
    let mut used: HashSet<_> = arr(&a.data["apps"])
        .iter()
        .filter(|app| app["id"] != a.selected)
        .flat_map(|app| {
            [
                discover::fingerprint(&discover::key_for(s(&app["url"]))),
                s(&app["discoveryKey"]).to_owned(),
            ]
        })
        .collect();
    arr(&a.feed["apps"])
        .iter()
        .filter_map(|row| {
            let key = discover::fingerprint(&discover::key_for(s(&row["url"])));
            used.insert(key.clone()).then_some((key, row))
        })
        .collect()
}

fn effective_source(a: &App, app: &Value) -> Option<String> {
    match a.editors.source.as_deref() {
        None => discover::origin_on_edit(a, app, a.editors.url.trim()),
        Some("") => None,
        Some(key) => Some(key.to_owned()),
    }
}

fn status_source(a: &App, app: &Value) -> Markup {
    let selected = effective_source(a, app).unwrap_or_default();
    let options = source_options(a);
    html! {
        div.source-note {
            label {
                "Status source"
                select aria-label="Status source" data-act="edit-app-source" disabled[a.busy || a.feed_pending] {
                    option value="" selected[selected.is_empty()] { "Launch URL only" }
                    @if !selected.is_empty() && options.iter().all(|(key,_)| key != &selected) {
                        option value=(selected) selected disabled { "Current source unavailable" }
                    }
                    @for (key,row) in options {
                        option value=(&key) selected[key == selected] {
                            (s(&row["name"])) " · " (s(&row["url"])) " · " (discover::description(s(&row["status"])))
                        }
                    }
                }
            }
            small { "If the launch URL has no check, show the linked source’s status. This never starts a new check." }
        }
    }
}

fn review_source(a: &App) -> Markup {
    html! {
        div.source-note {
            @if a.busy {
                p role="status" { "Saving…" }
            } @else if let Some(row) = discover::current_draft(a) {
                @let status = s(&row["status"]);
                @if discover::from_feed(a) && !fresh(&a.feed) {
                    b { "Source data is stale" }
                } @else if status == "unknown" {
                    b { "No check configured" }
                    small { "This is a shortcut only. Its availability is unknown." }
                } @else {
                    b { "Source: " (discover::description(status)) }
                }
                small { (s(&row["url"])) }
                @if discover::from_feed(a) && !arr(&a.data["apps"]).is_empty() {
                    button type="button" data-act="discover-link" { "Link to an existing app" (icon("ChevronRight")) }
                }
            } @else if a.feed_pending { "Refreshing suggestions…" }
            @else { p role="alert" { "Suggestion changed. Go back and review it again." } }
        }
    }
}

fn render_app(a: &App) -> Markup {
    let state = &a.editors;
    let initial = app_to_edit(a);
    let reviewing = a.panel == "Review app";
    let mut categories = vec!["Home", "Media", "Network", "System", "Servers"];
    for entry in arr(&a.data["apps"]) {
        let category = s(&entry["category"]);
        if !categories.contains(&category) {
            categories.push(category);
        }
    }
    let brand_query = state.brand_query.to_lowercase();
    html! {
        @if state.deleting {
            p { "Remove " (initial.map_or("", |app| s(&app["name"])))
                " from your dashboard and favorites? The service itself will not change." }
            div.between {
                button disabled[a.busy] data-act="edit-app-delete-cancel" { "Cancel" }
                button.danger disabled[a.busy] data-act="edit-app-delete-confirm" { "Confirm deletion" }
            }
        }
        form data-act="edit-app-save" hidden[state.deleting] style=[state.deleting.then_some("display:none")] {
            @if reviewing {
                button type="button" data-act="discover-back" disabled[a.busy] { "Back to Discover" }
            }
            label {
                "App name"
                input name="name" value=(state.name) maxlength="48" required placeholder="Photos" data-act="edit-app-name";
            }
            label {
                "URL"
                input name="url" type="url" value=(state.url) autocomplete="off" autocapitalize="none"
                    maxlength="1024" required placeholder="https://photos.example.com" data-act="edit-app-url";
            }
            @if reviewing {
                (review_source(a))
                @if discover::from_feed(a) {
                    button type="button" data-act="discover-hide" disabled[discover::current_draft(a).is_none()] { "Hide suggestion" }
                }
            } @else if a.admin() {
                @if let Some(app) = initial { (status_source(a, app)) }
            }
            label {
                "Category"
                input name="category" list="categories" value=(state.category) maxlength="36" required
                    data-act="edit-app-category";
            }
            datalist id="categories" {
                @for category in categories {
                    option value=(category) {}
                }
            }
            label {
                "Description"
                input name="description" value=(state.description) placeholder="Optional · useful for search"
                    maxlength="100" data-act="edit-app-description";
            }
            fieldset {
                legend { "Icon" }
                div.brand-search {
                    (symbol(&state.icon))
                    input aria-label="Find logo" type="search" value=(state.brand_query)
                        placeholder="Find a logo, e.g. Plex" data-act="edit-brand-filter";
                }
                div.picker.logos {
                    @for (key, title) in brands() {
                        @let alias = library::aliases(key);
                        @if format!("{title} {key} {alias}").to_lowercase().contains(&brand_query) {
                            button type="button" title=(title) aria-label=(format!("Logo {title}"))
                                aria-pressed=((state.icon == key).to_string()) data-act="edit-app-icon" data-id=(key) {
                                (symbol(key))
                            }
                        }
                    }
                }
                div.picker {
                    @for &(key, _) in ICONS {
                        button type="button" title=(key) aria-label=(format!("Icon {key}"))
                            aria-pressed=((state.icon == key).to_string()) data-act="edit-app-icon" data-id=(key) {
                            (symbol(key))
                        }
                    }
                }
            }
            @if !state.app_error.is_empty() {
                p role="alert" { (state.app_error) }
            }
            button.primary disabled[a.busy || reviewing && discover::current_draft(a).is_none()] {
                @if reviewing { "Save & add" } @else { "Save app" }
            }
            @if initial.is_some() {
                button.danger type="button" disabled[a.busy] data-act="edit-app-delete" { "Delete app" }
            }
        }
    }
}

fn render_search(a: &App) -> Markup {
    let query = a.query.trim().to_lowercase();
    let groups: Vec<_> = arr(&a.data["groups"])
        .iter()
        .filter(|g| !query.is_empty() && s(&g["name"]).to_lowercase().contains(&query))
        .collect();
    let apps: Vec<_> = arr(&a.data["apps"])
        .iter()
        .filter(|app| matching(app, &a.query))
        .collect();
    html! {
        input aria-label="Search apps" placeholder="Name, category or description" type="search"
            value=(a.query) data-act="edit-search";
        div.sheet-results {
            @for group in &groups {
                button.result data-act="edit-open-group" data-id=(s(&group["id"])) {
                    (icon("Folder"))
                    b { (s(&group["name"])) }
                    small { "Group" }
                    (icon("ChevronRight"))
                }
            }
            @for app in &apps {
                a.result href=[safe_url(s(&app["url"]))] target="_blank" rel="noopener noreferrer" {
                    (symbol(library::app_icon(app)))
                    b { (s(&app["name"])) }
                    small { (s(&app["category"])) }
                    (icon("ArrowUpRight"))
                }
            }
            @if groups.is_empty() && apps.is_empty() {
                p { "No matching apps." }
            }
        }
    }
}
