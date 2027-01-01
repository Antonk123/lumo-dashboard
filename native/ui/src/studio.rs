use crate::*;
use maud::{Markup, html};

struct Widget {
    kind: &'static str,
    label: &'static str,
    icon: &'static str,
    detail: &'static str,
    color: &'static str,
}

const LIBRARY: &[Widget] = &[
    Widget {
        kind: "unifi",
        label: "UniFi",
        icon: "Wifi",
        detail: "Clients or download",
        color: "#8fdcd9",
    },
    Widget {
        kind: "plex",
        label: "Plex",
        icon: "Play",
        detail: "Streams or plays",
        color: "#ffc18c",
    },
    Widget {
        kind: "uptime",
        label: "Uptime Kuma",
        icon: "Activity",
        detail: "Monitor availability",
        color: "#8ae1b1",
    },
    Widget {
        kind: "cluster",
        label: "Proxmox",
        icon: "Layers",
        detail: "Cluster or single host",
        color: "#ffb984",
    },
    Widget {
        kind: "storage",
        label: "Storage",
        icon: "HardDrive",
        detail: "Choose drives",
        color: "#90cbff",
    },
    Widget {
        kind: "ha",
        label: "Home Assistant",
        icon: "Thermometer",
        detail: "Lights or sensor",
        color: "#8cd8ff",
    },
    Widget {
        kind: "wan",
        label: "Internet",
        icon: "Globe",
        detail: "Speed and latency",
        color: "#a4bdff",
    },
    Widget {
        kind: "dns",
        label: "Pi-hole",
        icon: "ShieldCheck",
        detail: "Queries blocked",
        color: "#f1a3b2",
    },
    Widget {
        kind: "containers",
        label: "Docker",
        icon: "Boxes",
        detail: "Container status",
        color: "#91c9ff",
    },
    Widget {
        kind: "download",
        label: "Downloads",
        icon: "ArrowDownToLine",
        detail: "Speed and queue",
        color: "#87d5ea",
    },
    Widget {
        kind: "weather",
        label: "Weather",
        icon: "CloudSun",
        detail: "Temperature",
        color: "#ffd091",
    },
    Widget {
        kind: "backup",
        label: "Backups",
        icon: "Database",
        detail: "Last run and jobs",
        color: "#a9d8bd",
    },
    Widget {
        kind: "apps",
        label: "Apps",
        icon: "LayoutGrid",
        detail: "Your library",
        color: "#b2bfff",
    },
    Widget {
        kind: "favorites",
        label: "Favorites",
        icon: "Star",
        detail: "Pinned shortcuts",
        color: "#ffd091",
    },
    Widget {
        kind: "system",
        label: "Lumo",
        icon: "Server",
        detail: "Status and version",
        color: "#8ae1b1",
    },
    Widget {
        kind: "clock",
        label: "UTC clock",
        icon: "Clock3",
        detail: "Universal time",
        color: "#b2c2ec",
    },
];

const THRESHOLDS: &[(&str, &str)] = &[("5", "5%"), ("10", "10%"), ("15", "15%"), ("20", "20%")];
const PERIODS: &[(&str, &str)] = &[("day", "24h"), ("week", "7d")];
const PLEX_METRICS: &[(&str, &str)] = &[("streams", "Streams"), ("plays", "Plays")];
const UNIFI_METRICS: &[(&str, &str)] = &[("clients", "Clients"), ("download", "Download")];

#[derive(Default)]
pub struct State {
    admin: bool,
    draft: Vec<Value>,
    editing: Option<Value>,
    direct: bool,
    browse: bool,
    preview: Option<&'static Widget>,
    focus_id: Option<String>,
}

fn base(kind: &str) -> bool {
    matches!(kind, "apps" | "favorites" | "system" | "storage" | "clock")
}

/// The card as a standard account may save it: a base type, showing only the app's own volume.
pub(crate) fn member_version(mut card: Value) -> Option<Value> {
    if !base(s(&card["type"])) {
        return None;
    }
    if let Some(drives) = card.get_mut("drives").and_then(Value::as_array_mut) {
        drives.retain(|drive| drive["id"] == "local");
        if drives.is_empty() {
            clear(&mut card, "drives");
        }
    }
    Some(card)
}

/// Whether this is a card type that Lumo has.
pub(crate) fn known(kind: &str) -> bool {
    widget(kind).is_some()
}

/// The user's own name for a card, else the name of its type.
pub(crate) fn card_name(card: &Value) -> &str {
    let kind = s(&card["type"]);
    card["name"]
        .as_str()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| widget(kind).map_or(kind, |widget| widget.label))
}

fn pinned(card: &Value) -> bool {
    matches!(s(&card["type"]), "cluster" | "storage")
}

fn widget(kind: &str) -> Option<&'static Widget> {
    LIBRARY.iter().find(|widget| widget.kind == kind)
}

fn title(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + chars.as_str()
    })
}

fn trim(text: &str) -> &str {
    text.trim_matches(|c: char| (c.is_whitespace() && c != '\u{0085}') || c == '\u{feff}')
}

fn feed(a: &App) -> &Value {
    if a.admin() && fresh(&a.feed) {
        &a.feed
    } else {
        &Value::Null
    }
}

/// Whether the current feed can fill this card. An unreadable or outdated feed cannot
/// answer that, so its cards stay where they are.
fn supplied(a: &App, kind: &str) -> bool {
    if base(kind) {
        return true;
    }
    if a.no_sources() {
        return false;
    }
    if a.feed_failed || !fresh(&a.feed) {
        return true;
    }
    let any = |group: &str, keys: &[&str]| keys.iter().any(|key| !a.feed[group][*key].is_null());
    let listed = |key: &str| !arr(&a.feed[key]).is_empty();
    match kind {
        "unifi" => any("metrics", &["clients", "devices"]) || any("stats", &["downloadMbps"]),
        "plex" => any("metrics", &["streams", "plays"]),
        "uptime" => listed("monitors"),
        "cluster" => listed("clusters"),
        "ha" => any("metrics", &["lights", "entities"]) || listed("sensors"),
        "wan" => any("stats", &["downloadMbps", "uploadMbps", "latencyMs"]),
        "dns" => any("stats", &["blockedPercent"]) || listed("resolvers"),
        "containers" => any("stats", &["running", "stopped"]),
        "download" => any("stats", &["downloadBps", "queued"]),
        "weather" => any("stats", &["temperatureC"]),
        "backup" => any("stats", &["backupOk", "backupFailed"]),
        _ => true,
    }
}

impl State {
    fn open(a: &App) -> Self {
        let admin = a.admin();
        let draft: Vec<_> = arr(&a.data["cards"])
            .iter()
            .cloned()
            .filter_map(|card| {
                if admin {
                    Some(card)
                } else {
                    member_version(card)
                }
            })
            .collect();
        let editing = draft.iter().find(|card| card["id"] == a.selected).cloned();
        let direct = editing.is_some();
        Self {
            admin,
            draft,
            editing,
            direct,
            ..Self::default()
        }
    }

    fn focus(&self) -> Effect {
        if self.focus_id.is_some() {
            Effect::Focus(".studio button[autofocus]".into())
        } else {
            Effect::None
        }
    }
}

pub fn init(a: &mut App) {
    a.studio = State::open(a);
}

fn clear(card: &mut Value, key: &str) {
    if let Some(fields) = card.as_object_mut() {
        fields.shift_remove(key);
    }
}

fn save_ready(card: &Value) -> bool {
    !["drives", "monitors"]
        .iter()
        .any(|key| card[*key].as_array().is_some_and(Vec::is_empty))
}

fn clean_card(mut card: Value) -> Value {
    let name = trim(s(&card["name"])).to_owned();
    if name.is_empty() {
        clear(&mut card, "name");
    } else {
        card["name"] = json!(name);
    }
    for key in ["drives", "target", "monitors"] {
        if card[key].is_null() || card[key] == "" {
            clear(&mut card, key);
        }
    }
    if let Some(drives) = card.get_mut("drives").and_then(Value::as_array_mut) {
        for drive in drives {
            let label = trim(s(&drive["label"]));
            *drive = if label.is_empty() {
                json!({ "id": drive["id"] })
            } else {
                json!({ "id": drive["id"], "label": label })
            };
        }
    }
    card
}

struct DriveReading<'a> {
    id: &'a str,
    name: &'a str,
    free: Option<f64>,
}

fn available_space(disk: &Value) -> Option<f64> {
    let free = disk["free"].as_f64()?;
    let total = disk["total"].as_f64()?;
    (total > 0.0 && (0.0..=total).contains(&free)).then_some(free)
}

fn drive_inventory(a: &App) -> Vec<DriveReading<'_>> {
    let local = DriveReading {
        id: "local",
        name: "Data volume",
        free: available_space(&a.metrics),
    };
    std::iter::once(local)
        .chain(arr(&feed(a)["disks"]).iter().map(|disk| DriveReading {
            id: s(&disk["id"]),
            name: s(&disk["name"]),
            free: available_space(disk),
        }))
        .collect()
}

fn selected_drives(card: &Value, inventory: &[DriveReading<'_>]) -> Vec<Value> {
    card["drives"].as_array().cloned().unwrap_or_else(|| {
        inventory
            .iter()
            .take(3)
            .map(|d| json!({ "id": d.id }))
            .collect()
    })
}

fn selected_monitors(a: &App, card: &Value) -> Vec<Value> {
    card["monitors"].as_array().cloned().unwrap_or_else(|| {
        arr(&feed(a)["monitors"])
            .iter()
            .map(|monitor| monitor["id"].clone())
            .collect()
    })
}

fn choose(card: &mut Value, field: &str, value: &str) {
    let kind = s(&card["type"]);
    let options = match (field, kind) {
        ("threshold", "storage") => THRESHOLDS,
        ("period", "uptime") => PERIODS,
        ("metric", "plex") => PLEX_METRICS,
        ("metric", "unifi") => UNIFI_METRICS,
        _ => return,
    };
    if options.iter().any(|(option, _)| *option == value) {
        card[field] = if field == "threshold" {
            json!(value.parse::<u8>().expect("a numeric threshold option"))
        } else {
            json!(value)
        };
    }
}

fn modify_drives(a: &App, card: &mut Value, e: &Action) {
    let inventory = drive_inventory(a);
    let mut selected = selected_drives(card, &inventory);
    let index = selected.iter().position(|drive| drive["id"] == e.id);
    match (e.kind.as_str(), e.name.as_str(), index) {
        ("click", "studio-drive-auto", _) => {
            clear(card, "drives");
            return;
        }
        ("click", "studio-drive-add", None)
            if selected.len() < 3 && inventory.iter().any(|disk| disk.id == e.id) =>
        {
            selected.push(json!({ "id": e.id }));
        }
        ("click", "studio-drive-remove", Some(index)) => {
            selected.remove(index);
        }
        ("click", "studio-drive-move", Some(index)) => {
            let Some(other) = neighbor(index, selected.len(), &e.extra) else {
                return;
            };
            selected.swap(index, other);
        }
        ("input", "studio-drive-label", Some(index)) => selected[index]["label"] = json!(e.value),
        _ => return,
    }
    card["drives"] = json!(selected);
}

fn neighbor(index: usize, len: usize, direction: &str) -> Option<usize> {
    match direction {
        "up" => index.checked_sub(1),
        "down" if index + 1 < len => Some(index + 1),
        _ => None,
    }
}

fn move_card(draft: &mut [Value], id: &str, direction: &str) {
    let Some(index) = draft.iter().position(|card| card["id"] == id) else {
        return;
    };
    let is_pinned = pinned(&draft[index]);
    let other = match direction {
        "up" => draft[..index]
            .iter()
            .rposition(|card| pinned(card) == is_pinned),
        "down" => draft[index + 1..]
            .iter()
            .position(|card| pinned(card) == is_pinned)
            .map(|i| index + 1 + i),
        _ => None,
    };
    if let Some(other) = other {
        draft.swap(index, other);
    }
}

fn edit(a: &App, card: &mut Value, e: &Action) {
    let kind = s(&card["type"]);
    match (e.kind.as_str(), e.name.as_str()) {
        ("input", "studio-name") => card["name"] = json!(e.value),
        ("click", "studio-choice") => choose(card, &e.id, &e.extra),
        ("click", "studio-target") if matches!(kind, "ha" | "cluster") => {
            let key = if kind == "ha" { "sensors" } else { "clusters" };
            if e.id.is_empty() {
                clear(card, "target");
            } else if card["target"] == e.id
                || arr(&feed(a)[key]).iter().any(|item| item["id"] == e.id)
            {
                card["target"] = json!(e.id);
            }
        }
        ("click", "studio-monitors-all") if kind == "uptime" => clear(card, "monitors"),
        ("click", "studio-monitors-clear") if kind == "uptime" => card["monitors"] = json!([]),
        ("click", "studio-monitor") if kind == "uptime" => {
            let mut selected = selected_monitors(a, card);
            if let Some(index) = selected.iter().position(|id| id == &e.id) {
                if selected.len() > 129 {
                    return;
                }
                selected.remove(index);
            } else if selected.len() < 128
                && arr(&feed(a)["monitors"]).iter().any(|m| m["id"] == e.id)
            {
                selected.push(json!(e.id));
            } else {
                return;
            }
            card["monitors"] = json!(selected);
        }
        (_, name) if kind == "storage" && name.starts_with("studio-drive-") => {
            modify_drives(a, card, e)
        }
        _ => {}
    }
}

pub fn handle(a: &mut App, e: &Action) -> Effect {
    if a.busy {
        return Effect::None;
    }
    if a.studio.admin != a.admin() {
        init(a);
    }
    if let Some(mut card) = a.studio.editing.take() {
        match (e.kind.as_str(), e.name.as_str()) {
            ("click", "studio-cancel") => {
                if a.studio.direct {
                    a.show("", "");
                    return Effect::None;
                }
                return a.studio.focus();
            }
            ("click", "studio-apply") if save_ready(&card) => {
                if a.studio.direct {
                    let next = clean_card(card.clone());
                    let cards: Vec<_> = a
                        .studio
                        .draft
                        .iter()
                        .map(|card| {
                            if card["id"] == next["id"] {
                                &next
                            } else {
                                card
                            }
                        })
                        .collect();
                    // A failed save leaves the original edit open.
                    let effect = Effect::Save(json!({ "cards": cards }), true);
                    a.studio.editing = Some(card);
                    return effect;
                }
                let next = clean_card(card);
                if let Some(card) = a
                    .studio
                    .draft
                    .iter_mut()
                    .find(|card| card["id"] == next["id"])
                {
                    *card = next;
                }
                return a.studio.focus();
            }
            _ => edit(a, &mut card, e),
        }
        a.studio.editing = Some(card);
        return Effect::None;
    }
    if e.kind != "click" {
        return Effect::None;
    }
    let state = &mut a.studio;
    match e.name.as_str() {
        "studio-preview" if state.browse && (state.admin || base(&e.id)) => {
            state.preview = widget(&e.id);
            return Effect::Focus(".studio [data-act=studio-return]".into());
        }
        "studio-return" => {
            if let Some(item) = state.preview.take() {
                return Effect::Focus(format!(".studio [data-act=studio-preview][data-id='{}']", item.kind));
            }
        }
        "studio-cancel" => a.show("", ""),
        "studio-save" => return Effect::Save(json!({ "cards": state.draft }), true),
        "studio-library" => {
            state.focus_id = None;
            state.browse = true;
        }
        "studio-browse" => state.browse = true,
        "studio-my" => {
            state.browse = false;
            return state.focus();
        }
        "studio-add"
            if state.browse
                && state.draft.len() < 32
                && widget(&e.id).is_some()
                && (state.admin || base(&e.id)) =>
        {
            let id = format!("w-{}", uid());
            state.preview = None;
            state
                .draft
                .push(json!({ "id": id, "type": e.id, "size": "medium" }));
            state.focus_id = Some(id);
            state.browse = false;
            return state.focus();
        }
        "studio-configure" => {
            if let Some(card) = state.draft.iter().find(|card| card["id"] == e.id) {
                state.focus_id = Some(e.id.clone());
                state.editing = Some(card.clone());
            }
        }
        "studio-card-remove" => state.draft.retain(|card| card["id"] != e.id),
        "studio-card-move" => move_card(&mut state.draft, &e.id, &e.extra),
        _ => {}
    }
    Effect::None
}

fn choices(label: &str, field: &str, options: &[(&str, &str)], current: &str) -> Markup {
    html! {
        fieldset {
            legend { (label) }
            div class="ws-options" {
                @for (value, text) in options {
                    button type="button" aria-pressed=((*value == current).to_string())
                        data-act="studio-choice" data-id=(field) data-extra=(value) { (text) }
                }
            }
        }
    }
}

fn row_actions(
    kind: &str,
    id: &str,
    label: &str,
    index: usize,
    len: usize,
    children: Markup,
) -> Markup {
    let move_action = format!("studio-{kind}-move");
    html! {
        button type="button" class="bare" aria-label=(format!("Move {label} up"))
            disabled[index == 0] data-act=(&move_action) data-id=(id) data-extra="up" { (icon("ArrowUp")) }
        button type="button" class="bare" aria-label=(format!("Move {label} down"))
            disabled[index + 1 == len] data-act=(&move_action) data-id=(id) data-extra="down" { (icon("ArrowDown")) }
        (children)
        button type="button" class="bare" aria-label=(format!("Remove {label}"))
            data-act=(format!("studio-{kind}-remove")) data-id=(id) { (icon("Minus")) }
    }
}

fn drive_name(id: &str, name: &str, inventory: &[DriveReading<'_>]) -> String {
    if name.is_empty() {
        id.into()
    } else if inventory
        .iter()
        .any(|disk| disk.id != id && disk.name == name)
    {
        format!("{name} · {id}")
    } else {
        name.into()
    }
}

fn space_label(free: Option<f64>) -> String {
    free.map_or_else(
        || "Unavailable".into(),
        |free| format!("{} free", capacity(free)),
    )
}

fn drives(a: &App, card: &Value) -> Markup {
    let inventory = drive_inventory(a);
    let selected = selected_drives(card, &inventory);
    let available: Vec<_> = inventory
        .iter()
        .filter(|disk| !selected.iter().any(|drive| drive["id"] == disk.id))
        .collect();
    let automatic = card["drives"].is_null();
    let threshold = card["threshold"].as_u64().unwrap_or(15);
    html! {
        section {
            div class="between" {
                h3 { "Drives · " (selected.len()) " / 3" }
                button type="button" aria-pressed=(automatic.to_string()) data-act="studio-drive-auto" {
                    "Automatic"
                }
            }
            p {
                @if automatic { "Showing up to three drives automatically. " }
                @if selected.len() == 3 { "Remove one to add another." }
                @else { "Choose up to three drives." }
                " Bars show free space."
            }
            @for (i, drive) in selected.iter().enumerate() {
                @let id = s(&drive["id"]);
                @let reading = inventory.iter().find(|disk| disk.id == id);
                @let label = drive_name(id, reading.map_or("", |disk| disk.name), &inventory);
                div class="ws-row" {
                    div {
                        input aria-label=(format!("Label for {label}")) maxlength="24"
                            placeholder=(&label) value=(s(&drive["label"]))
                            data-act="studio-drive-label" data-id=(id);
                        small { (&label) " · " (space_label(reading.and_then(|disk| disk.free))) }
                    }
                    (row_actions("drive", id, &label, i, selected.len(), html! {}))
                }
            }
        }
        (choices(&format!("Warn below {threshold}% free"), "threshold", THRESHOLDS, &threshold.to_string()))
        @if !available.is_empty() {
            section {
                h3 { "Available drives" }
                @for drive in available {
                    @let label = drive_name(drive.id, drive.name, &inventory);
                    @let detail = space_label(drive.free);
                    button type="button" class="ws-item" aria-label=(format!("Add {label}"))
                        aria-description=(&detail) disabled[selected.len() >= 3]
                        data-act="studio-drive-add" data-id=(drive.id) {
                        (icon("HardDrive"))
                        span { (label) small { (detail) } }
                        (icon("Plus"))
                    }
                }
            }
        }
    }
}

fn target_item(id: &str, name: &str, detail: &str, target: &str) -> Markup {
    let active = id == target;
    html! {
        button type="button" class="ws-item" aria-pressed=(active.to_string())
            aria-label=(name) aria-description=(detail) data-act="studio-target" data-id=(id) {
            span { (name) small { (detail) } }
            (icon(if active { "Check" } else { "Plus" }))
        }
    }
}

fn sensor_value(value: &Value) -> String {
    let Some(value) = value.as_f64() else {
        return value.to_string();
    };
    if value == 0.0 {
        "0".into()
    } else if value.abs() >= 1e21 {
        format!("{value:e}").replace('e', "e+")
    } else if value.abs() < 1e-6 {
        format!("{value:e}")
    } else {
        value.to_string()
    }
}

fn targets(a: &App, card: &Value) -> Markup {
    let sensor = card["type"] == "ha";
    let target = s(&card["target"]);
    let available = arr(&feed(a)[if sensor { "sensors" } else { "clusters" }]);
    html! {
        section {
            h3 { (if sensor { "Sensor" } else { "Source" }) }
            @if sensor {
                (target_item("", "Lights", "Lights on", target))
            } @else {
                (target_item("", "Automatic", "First available source", target))
            }
            @if !target.is_empty() && !available.iter().any(|item| item["id"] == target) {
                (target_item(target, target, "Unavailable", target))
            }
            @for item in available {
                @let detail = if sensor {
                    format!("{} {}", sensor_value(&item["value"]), s(&item["unit"]))
                } else {
                    let nodes = arr(&item["nodes"]).len();
                    if nodes == 1 { "1 node".into() } else { format!("{nodes} nodes") }
                };
                (target_item(s(&item["id"]), s(&item["name"]), &detail, target))
            }
        }
    }
}

fn monitor_item(id: &str, name: &str, state: &str, selected: &[Value]) -> Markup {
    let active = selected.iter().any(|value| value == id);
    let disabled = if active {
        selected.len() > 129
    } else {
        selected.len() >= 128
    };
    let state = title(state);
    html! {
        button type="button" class="ws-item" aria-pressed=(active.to_string()) disabled[disabled]
            aria-label=(format!("Monitor {name}")) aria-description=(&state)
            data-act="studio-monitor" data-id=(id) {
            span { (name) small { (state) } }
            (icon(if active { "Check" } else { "Plus" }))
        }
    }
}

fn monitors(a: &App, card: &Value) -> Markup {
    let available = arr(&feed(a)["monitors"]);
    let selected = selected_monitors(a, card);
    let all = card["monitors"].is_null();
    let count = if all {
        "All".into()
    } else {
        selected.len().to_string()
    };
    html! {
        (choices("Time range", "period", PERIODS, card["period"].as_str().unwrap_or("day")))
        section {
            div class="between" {
                h3 { "Monitors · " (count) }
                div {
                    button type="button" aria-pressed=(all.to_string()) data-act="studio-monitors-all" {
                        "Select all"
                    }
                    button type="button" disabled[selected.is_empty()] data-act="studio-monitors-clear" {
                        "Clear all"
                    }
                }
            }
            @if available.is_empty() { p { "No monitors available." } }
            @if !all && selected.is_empty() { p { "Select at least one monitor." } }
            @if selected.len() >= 128 { p { "Choose up to 128 monitors, or select all." } }
            @for id in &selected {
                @if !available.iter().any(|monitor| &monitor["id"] == id) {
                    (monitor_item(s(id), s(id), "Unavailable", &selected))
                }
            }
            @for monitor in available {
                (monitor_item(s(&monitor["id"]), s(&monitor["name"]), s(&monitor["state"]), &selected))
            }
        }
    }
}

fn settings(a: &App, card: &Value) -> Markup {
    let kind = s(&card["type"]);
    let label = widget(kind).map_or(kind, |widget| widget.label);
    html! {
        div class="ws-stage" {
            @if card["drives"].as_array().is_some_and(Vec::is_empty) {
                p role="status" { "Choose a drive or use Automatic to preview storage." }
            } @else {
                div class="ws-preview" inert { (crate::deck::preview(a, card)) }
            }
        }
        label {
            "Display name"
            input value=(s(&card["name"])) maxlength="32" placeholder=(label) data-act="studio-name";
        }
        @match kind {
            "plex" => (choices("Metric", "metric", PLEX_METRICS, card["metric"].as_str().unwrap_or("streams"))),
            "unifi" => (choices("Metric", "metric", UNIFI_METRICS, card["metric"].as_str().unwrap_or("clients"))),
            "cluster" | "ha" => (targets(a, card)),
            "uptime" => (monitors(a, card)),
            "storage" => (drives(a, card)),
            _ => {},
        }
    }
}

fn my_widgets(state: &State) -> Markup {
    html! {
        @for is_pinned in [false, true] {
            @let group: Vec<_> = state.draft.iter().filter(|c| pinned(c) == is_pinned).collect();
            section {
                h3 { (if is_pinned { "Pinned" } else { "Overview" }) }
                @if group.is_empty() {
                    p { (if is_pinned { "No pinned cards." } else { "No overview cards." }) }
                }
                @for (i, card) in group.iter().enumerate() {
                    @let id = s(&card["id"]);
                    @let name = s(&card["name"]);
                    @let kind = s(&card["type"]);
                    @let label = if name.is_empty() { widget(kind).map_or(kind, |widget| widget.label) } else { name };
                    @let group_label = if is_pinned { "Pinned".into() } else { format!("Page {}", 1 + i / crate::deck::PAGE_CAPACITY) };
                    div class="ws-row" {
                        button type="button" class="ws-title" aria-label=(format!("Edit {label}"))
                            data-act="studio-configure" data-id=(id) {
                            (label)
                            small { (group_label) }
                        }
                        (row_actions("card", id, label, i, group.len(), html! {
                            button type="button" class="bare" autofocus[state.focus_id.as_deref() == Some(id)]
                                aria-label=(format!("Configure {label}")) data-act="studio-configure" data-id=(id) {
                                (icon("Settings2"))
                            }
                        }))
                    }
                }
            }
        }
    }
}

fn library(a: &App, state: &State, full: bool) -> Markup {
    let (ready, waiting): (Vec<_>, Vec<_>) = LIBRARY
        .iter()
        .filter(|widget| state.admin || base(widget.kind))
        .partition(|widget| supplied(a, widget.kind));
    html! {
        (library_cards(state, &ready, full))
        @if !waiting.is_empty() {
            @if a.no_sources() {
                p { "Cards for services such as Plex, Home Assistant and Proxmox appear here when you connect a data source. " (sources_guide()) }
            } @else {
                section {
                    h3 { "Waiting for data" }
                    p { "Your collector does not report these yet. The cards stay empty until it does." }
                }
                (library_cards(state, &waiting, full))
            }
        }
    }
}

fn library_cards(state: &State, widgets: &[&Widget], full: bool) -> Markup {
    html! {
        div class="ws-library" {
            @for widget in widgets {
                @let count = state.draft.iter().filter(|card| card["type"] == widget.kind).count();
                @let detail = if count == 0 { widget.detail.into() } else { format!("{count} added · Add another") };
                div class="ws-choice" {
                    button type="button" aria-label=(format!("Preview {}", widget.label))
                        aria-description=(&detail) data-act="studio-preview" data-id=(widget.kind) {
                        span style=(format!("color:{}", widget.color)) { (icon(widget.icon)) }
                        b { (widget.label) }
                        small { (detail) }
                    }
                    button type="button" disabled[full] aria-label=(format!("Add {}", widget.label))
                        data-act="studio-add" data-id=(widget.kind) { (icon("Plus")) }
                }
            }
        }
    }
}

pub fn render(a: &App) -> Markup {
    let refreshed;
    let state = if a.studio.admin == a.admin() {
        &a.studio
    } else {
        refreshed = State::open(a);
        &refreshed
    };
    let full = state.draft.len() >= 32;
    // WidgetStudio keys the scrollable body by view. The browser patcher keys on data-panel.
    let view = if state.preview.is_some() {
        "preview"
    } else if state.editing.is_some() {
        "settings"
    } else if state.browse {
        "library"
    } else {
        "mine"
    };
    html! {
        div class="studio" {
            div class="ws-body" data-panel=(view) {
                fieldset disabled[a.busy] {
                    @if let Some(item) = state.preview {
                        @let card = json!({"id":"library-preview", "type":item.kind, "size":"medium"});
                        h3 { (item.label) " · Preview" }
                        div class="ws-preview" inert { (crate::deck::preview(a, &card)) }
                        (crate::deck::preview_detail(a, &card))
                    } @else if let Some(card) = &state.editing {
                        (settings(a, card))
                    } @else {
                        div class="ws-options" {
                            button type="button" aria-pressed=((!state.browse).to_string()) data-act="studio-my" {
                                "My widgets"
                            }
                            button type="button" aria-pressed=(state.browse.to_string()) data-act="studio-library" {
                                "Library"
                            }
                        }
                        @if full { p { "32 widget limit. Remove a widget to add another." } }
                        @if state.browse {
                            p { "Select a name to preview or + to add." }
                            (library(a, state, full))
                        } @else {
                            p { "Up to six cards per page. Pinned cards stay visible." }
                            (my_widgets(state))
                            button type="button" class="ws-add" data-act="studio-browse" {
                                (icon("Plus")) " Add widget"
                            }
                        }
                    }
                }
            }
            fieldset disabled[a.busy] class="between ws-actions" {
                @if let Some(item) = state.preview {
                    button type="button" data-act="studio-return" { "Back to library" }
                    button type="button" class="primary" disabled[full] data-act="studio-add" data-id=(item.kind)
                        aria-label=(format!("Add {}", item.label)) { "Add widget" }
                } @else {
                    button type="button" data-act="studio-cancel" { "Cancel" }
                }
                @if state.preview.is_none() && let Some(card) = &state.editing {
                    button type="button" class="primary" disabled[!save_ready(card)] data-act="studio-apply" {
                        (if state.direct { "Save changes" } else { "Apply" })
                    }
                } @else if state.preview.is_none() {
                    button type="button" class="primary" data-act="studio-save" { "Save widgets" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(admin: bool, cards: Value) -> App {
        App {
            user: json!({ "role": if admin { "admin" } else { "user" } }),
            data: json!({ "cards": cards }),
            feed: json!({
                "at": now(), "state": "fresh",
                "disks": [{ "id":"pool", "name":"Pool", "free":0, "total":100 }],
                "monitors": [
                    { "id":"one", "name":"One", "state":"up" },
                    { "id":"two", "name":"Two", "state":"down" }
                ],
            }),
            metrics: json!({ "free": 1_000_000, "total": 5_000_000 }),
            ..App::default()
        }
    }

    fn click(a: &mut App, name: &str, id: &str, extra: &str) -> Effect {
        handle(
            a,
            &Action {
                kind: "click".into(),
                name: name.into(),
                id: id.into(),
                extra: extra.into(),
                ..Action::default()
            },
        )
    }

    #[test]
    fn member_library_exposes_only_base_cards_and_scopes_drive_choices() {
        let mut a = app(
            false,
            json!([
                { "id": "disk", "type": "storage", "size": "medium", "drives": [{ "id": "pool" }] },
                { "id": "u", "type": "uptime", "size": "small" }
            ]),
        );
        a.show("Widgets", "");
        assert_eq!(a.studio.draft.len(), 1);
        assert!(a.studio.draft[0].get("drives").is_none());
        assert_eq!(drive_inventory(&a).len(), 1);
        click(&mut a, "studio-library", "", "");
        let markup = render(&a).into_string();
        for name in ["Storage", "Apps", "Favorites", "Lumo", "UTC clock"] {
            assert!(markup.contains(&format!("aria-label=\"Add {name}\"")));
        }
        assert!(!markup.contains("Add Uptime Kuma"));
        assert!(!markup.contains("Add Home Assistant"));
        assert!(markup.contains("1 added · Add another"));
    }

    #[test]
    fn library_follows_what_the_feed_supplies() {
        let library = |feed: Value, failed: bool| {
            let mut a = app(true, json!([]));
            a.feed = feed;
            a.feed_failed = failed;
            a.show("Widgets", "");
            click(&mut a, "studio-library", "", "");
            render(&a).into_string()
        };
        let none = library(json!({"state":"missing", "at":null}), false);
        assert!(none.contains("Add Storage") && none.contains("when you connect a data source"));
        assert!(!none.contains("Add Plex") && !none.contains("Waiting for data"));

        let partial = library(json!({"state":"fresh", "at":now(), "metrics":{"streams":0}}), false);
        let (ready, waiting) = partial.split_once("Waiting for data").expect("both groups");
        assert!(ready.contains("Add Plex") && !ready.contains("Add Weather"));
        assert!(waiting.contains("Add Weather") && !waiting.contains("Add Storage"));

        for (feed, failed) in [(json!({"state":"stale", "at":1}), false), (Value::Null, true)] {
            let unknown = library(feed, failed);
            assert!(unknown.contains("Add Weather") && !unknown.contains("Waiting for data"));
        }
    }

    #[test]
    fn configuration_cancel_discards_only_the_active_edit() {
        let mut a = app(
            true,
            json!([
                { "id":"a", "type":"apps", "size":"medium" },
                { "id":"s", "type":"storage", "size":"medium" },
                { "id":"b", "type":"favorites", "size":"large" }
            ]),
        );
        a.show("Widgets", "");
        click(&mut a, "studio-card-move", "b", "up");
        assert_eq!(a.studio.draft[1]["id"], "s");
        let rename = |a: &mut App, name: &str| {
            handle(a, &Action {
                kind: "input".into(),
                name: "studio-name".into(),
                value: name.into(),
                ..Action::default()
            });
        };
        click(&mut a, "studio-configure", "b", "");
        rename(&mut a, "Discarded");
        assert!(matches!(
            click(&mut a, "studio-cancel", "", ""),
            Effect::Focus(_)
        ));
        assert!(a.studio.draft[0]["name"].is_null());
        click(&mut a, "studio-configure", "b", "");
        rename(&mut a, "Saved");
        assert!(matches!(
            click(&mut a, "studio-apply", "", ""),
            Effect::Focus(_)
        ));
        assert!(a.data["cards"][2]["name"].is_null());
        let Effect::Save(patch, true) = click(&mut a, "studio-save", "", "") else {
            panic!("expected save")
        };
        assert_eq!(patch["cards"][0]["id"], "b");
        assert_eq!(patch["cards"][0]["name"], "Saved");
        assert_eq!(patch["cards"][0]["size"], "large");
        assert_eq!(patch["cards"][1]["id"], "s");
    }

    #[test]
    fn direct_storage_preserves_explicit_empty_selection_until_automatic() {
        let mut a = app(
            true,
            json!([{ "id":"disk", "type":"storage", "size":"medium" }]),
        );
        a.show("Widgets", "disk");
        click(&mut a, "studio-drive-remove", "local", "");
        click(&mut a, "studio-drive-remove", "pool", "");
        assert_eq!(a.studio.editing.as_ref().unwrap()["drives"], json!([]));
        assert!(matches!(
            click(&mut a, "studio-apply", "", ""),
            Effect::None
        ));
        let markup = render(&a).into_string();
        assert!(
            markup.contains("role=\"status\">Choose a drive or use Automatic to preview storage.")
        );
        assert!(!markup.contains("class=\"ws-preview\""));
        click(&mut a, "studio-drive-auto", "", "");
        let Effect::Save(patch, true) = click(&mut a, "studio-apply", "", "") else {
            panic!("expected direct save")
        };
        assert!(patch["cards"][0].get("drives").is_none());

        click(&mut a, "studio-drive-remove", "local", "");
        handle(
            &mut a,
            &Action {
                kind: "input".into(),
                name: "studio-drive-label".into(),
                id: "pool".into(),
                value: " Vault ".into(),
                ..Action::default()
            },
        );
        click(&mut a, "studio-choice", "threshold", "20");
        let Effect::Save(patch, true) = click(&mut a, "studio-apply", "", "") else {
            panic!("expected direct save")
        };
        assert_eq!(
            patch["cards"][0]["drives"],
            json!([{ "id":"pool", "label":"Vault" }])
        );
        assert_eq!(patch["cards"][0]["threshold"], 20);
        assert_eq!(
            a.studio.editing.as_ref().unwrap()["drives"][0]["label"],
            " Vault "
        );
        assert!(!a.panel.is_empty());
    }

    #[test]
    fn monitor_all_clear_and_stale_selection_are_distinct() {
        let mut a = app(
            true,
            json!([{
                "id":"u", "type":"uptime", "size":"medium", "monitors":["one","missing"]
            }]),
        );
        a.show("Widgets", "u");
        let markup = monitors(&a, a.studio.editing.as_ref().unwrap()).into_string();
        assert!(markup.contains("aria-label=\"Monitor missing\" aria-description=\"Unavailable\""));
        click(&mut a, "studio-monitors-clear", "", "");
        assert!(matches!(
            click(&mut a, "studio-apply", "", ""),
            Effect::None
        ));
        click(&mut a, "studio-monitors-all", "", "");
        click(&mut a, "studio-monitor", "two", "");
        click(&mut a, "studio-choice", "period", "week");
        let Effect::Save(patch, true) = click(&mut a, "studio-apply", "", "") else {
            panic!("expected direct save")
        };
        assert_eq!(patch["cards"][0]["monitors"], json!(["one"]));
        assert_eq!(patch["cards"][0]["period"], "week");
    }

    #[test]
    fn all_widget_types_have_an_adaptive_preview_without_a_size_control() {
        for widget in LIBRARY {
            let mut a = app(
                true,
                json!([{ "id":"card", "type":widget.kind, "size":"medium" }]),
            );
            a.show("Widgets", "card");
            let markup = render(&a).into_string();
            assert!(markup.contains("class=\"ws-body\" data-panel=\"settings\""));
            assert!(markup.contains("class=\"ws-preview\" inert"));
            assert!(markup.contains(&format!("data-widget=\"{}\"", widget.kind)));
            assert!(!markup.contains("data-id=\"size\"") && !markup.contains("data-size="));
            assert_eq!(a.data["cards"][0]["size"], "medium");
        }
    }
}
