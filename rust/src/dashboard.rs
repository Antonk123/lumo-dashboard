use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use url::Url;

type ApiResult<T> = Result<T, (u16, &'static str)>;

const INVALID: (u16, &str) = (400, "Invalid dashboard.");
const ADMIN_REQUIRED: (u16, &str) = (403, "Admin required.");
const CHANGED: (u16, &str) = (412, "Your dashboard changed. Reload before saving.");
const RELOAD_WIDGETS: (u16, &str) = (412, "Reload Lumo before changing your widgets.");
const INTERNAL: (u16, &str) = (500, "Internal error.");

const BASE_TYPES: &[&str] = &["apps", "favorites", "system", "storage", "clock"];
const INTEGRATION_TYPES: &[&str] = &["plex", "ha", "unifi"];
const EXTRA_CARD_TYPES: &[&str] = &[
    "uptime",
    "cluster",
    "wan",
    "dns",
    "containers",
    "download",
    "weather",
    "backup",
];

fn is_base(value: &Value) -> bool {
    one_of(value, BASE_TYPES)
}

fn is_widget(value: &Value) -> bool {
    is_base(value) || one_of(value, INTEGRATION_TYPES)
}

fn member_card(card: &Value) -> bool {
    is_base(&card["type"])
        && card.get("drives").is_none_or(|drives| {
            drives
                .as_array()
                .is_some_and(|drives| drives.iter().all(|drive| drive["id"] == "local"))
        })
}

fn one_of(value: &Value, options: &[&str]) -> bool {
    value.as_str().is_some_and(|value| options.contains(&value))
}

// ECMAScript whitespace, shared by String.trim() and the URL validator's /\s/.
fn js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000d}' | '\u{0020}' | '\u{00a0}' | '\u{1680}' |
        '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' |
        '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

fn valid_text(value: &Value, max: usize, optional: bool) -> bool {
    value.as_str().is_some_and(|text| {
        text.chars().count() <= max && (optional || !text.trim_matches(js_whitespace).is_empty())
    })
}

fn valid_id(id: &Value) -> bool {
    id.as_str().is_some_and(|id| {
        (1..=64).contains(&id.len())
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    })
}

fn valid_slug(value: &Value, max: usize) -> bool {
    value.as_str().is_some_and(|slug| {
        (1..=max).contains(&slug.len())
            && slug
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    })
}

fn only_fields(value: &Value, fields: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|obj| obj.keys().all(|key| fields.contains(&key.as_str())))
}

fn distinct_entries(value: &Value, max: usize, mut valid: impl FnMut(&Value) -> bool) -> bool {
    value.as_array().is_some_and(|entries| {
        let mut ids = HashSet::new();
        entries.len() <= max
            && entries
                .iter()
                .all(|entry| valid(entry) && entry["id"].as_str().is_some_and(|id| ids.insert(id)))
    })
}

fn valid_selection(value: &Value, max: usize, mut allowed: impl FnMut(&Value) -> bool) -> bool {
    value.as_array().is_some_and(|items| {
        let mut seen = HashSet::new();
        items.len() <= max
            && items
                .iter()
                .all(|item| allowed(item) && item.as_str().is_some_and(|id| seen.insert(id)))
    })
}

fn valid_drive(drive: &Value) -> bool {
    only_fields(drive, &["id", "label"])
        && valid_id(&drive["id"])
        && drive
            .get("label")
            .is_none_or(|label| valid_text(label, 24, false))
}

fn valid_card(card: &Value) -> bool {
    let kind = &card["type"];
    only_fields(
        card,
        &[
            "id",
            "type",
            "size",
            "name",
            "drives",
            "threshold",
            "monitors",
            "period",
            "target",
            "metric",
        ],
    ) && valid_id(&card["id"])
        && (is_widget(kind) || one_of(kind, EXTRA_CARD_TYPES))
        && one_of(&card["size"], &["small", "medium", "large"])
        && card
            .get("name")
            .is_none_or(|name| valid_text(name, 32, false))
        && card.get("drives").is_none_or(|drives| {
            kind == "storage"
                && drives.as_array().is_some_and(|drives| !drives.is_empty())
                && distinct_entries(drives, 3, valid_drive)
        })
        && card.get("threshold").is_none_or(|threshold| {
            kind == "storage" && matches!(threshold.as_f64(), Some(5.0 | 10.0 | 15.0 | 20.0))
        })
        && card.get("monitors").is_none_or(|monitors| {
            kind == "uptime"
                && monitors
                    .as_array()
                    .is_some_and(|monitors| !monitors.is_empty())
                && valid_selection(monitors, 128, valid_id)
        })
        && card
            .get("period")
            .is_none_or(|period| kind == "uptime" && one_of(period, &["day", "week"]))
        && card
            .get("target")
            .is_none_or(|target| one_of(kind, &["cluster", "ha"]) && valid_id(target))
        && card.get("metric").is_none_or(|metric| {
            (kind == "plex" && one_of(metric, &["streams", "plays"]))
                || (kind == "unifi" && one_of(metric, &["clients", "download"]))
        })
}

fn valid_groups(groups: &Value, apps: &[Value]) -> bool {
    let mut available: HashSet<_> = apps.iter().filter_map(|app| app["id"].as_str()).collect();
    distinct_entries(groups, 32, |group| {
        only_fields(group, &["id", "name", "items"])
            && valid_id(&group["id"])
            && valid_text(&group["name"], 36, false)
            && group["items"].as_array().is_some_and(|items| {
                !items.is_empty()
                    && items
                        .iter()
                        .all(|item| item.as_str().is_some_and(|id| available.remove(id)))
            })
    })
}

fn valid_url(value: &Value) -> bool {
    let Some(url) = value.as_str() else {
        return false;
    };
    if url
        .chars()
        .any(|c| js_whitespace(c) || c <= '\u{001f}' || c == '\\')
    {
        return false;
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && !authority.is_empty()
        && !authority.contains('@')
        && Url::parse(url).is_ok_and(|url| url.username().is_empty() && url.password().is_none())
}

fn valid_app(app: &Value) -> bool {
    app.as_object().is_some_and(|app| app.len() == 6)
        && valid_slug(&app["id"], usize::MAX)
        && valid_slug(&app["icon"], 40)
        && valid_text(&app["name"], 48, false)
        && valid_text(&app["category"], 36, false)
        && valid_text(&app["description"], 100, true)
        && valid_url(&app["url"])
}

fn valid_dashboard(doc: &Value) -> bool {
    if doc.as_object().is_none_or(|doc| doc.len() != 4) {
        return false;
    }
    let Some(apps) = doc["apps"].as_array() else {
        return false;
    };
    let mut ids = HashSet::new();
    apps.iter()
        .all(|app| valid_app(app) && app["id"].as_str().is_some_and(|id| ids.insert(id)))
        && one_of(&doc["theme"], &["dark", "light", "system"])
        && valid_selection(&doc["favorites"], 8, |id| {
            id.as_str().is_some_and(|id| ids.contains(id))
        })
        && valid_selection(
            &doc["widgets"],
            BASE_TYPES.len() + INTEGRATION_TYPES.len(),
            is_widget,
        )
}

fn project(cards: &[Value]) -> Vec<Value> {
    let mut seen = HashSet::new();
    cards
        .iter()
        .map(|card| &card["type"])
        .filter(|kind| is_widget(kind) && seen.insert(kind.as_str()))
        .cloned()
        .collect()
}

fn parse_dashboard(mut body: Value, v3: bool) -> ApiResult<(Value, Option<Value>)> {
    let layout = if v3 {
        let base = body.as_object_mut().ok_or(INVALID)?;
        let mut cards = base.shift_remove("cards").ok_or(INVALID)?;
        let groups = base.shift_remove("groups").ok_or(INVALID)?;
        if !distinct_entries(&cards, 32, valid_card) {
            return Err(INVALID);
        }
        let entries = cards.as_array_mut().ok_or(INVALID)?;
        for card in entries.iter_mut() {
            if let Some(threshold) = card.get_mut("threshold") {
                // JSON.stringify emits the same integer for 5, 5.0 and 5e0.
                *threshold = json!(threshold.as_f64().ok_or(INVALID)? as u8);
            }
        }
        base.insert("widgets".into(), json!(project(entries)));
        if !valid_groups(
            &groups,
            base.get("apps").and_then(Value::as_array).ok_or(INVALID)?,
        ) {
            return Err(INVALID);
        }
        Some(json!({ "cards": cards, "groups": groups }))
    } else {
        None
    };
    if !valid_dashboard(&body) {
        return Err(INVALID);
    }
    Ok((body, layout))
}

fn array(value: &Value) -> ApiResult<&[Value]> {
    value.as_array().map(Vec::as_slice).ok_or(INTERNAL)
}

fn base_widgets(widgets: &[Value]) -> Vec<Value> {
    widgets
        .iter()
        .filter(|widget| is_base(widget))
        .cloned()
        .collect()
}

fn reconcile(doc: &Value, saved: Option<&Value>, admin: bool) -> ApiResult<Value> {
    let widgets = array(&doc["widgets"])?;
    let saved_cards = saved
        .filter(|saved| !saved.is_null())
        .map(|saved| array(&saved["cards"]))
        .transpose()?;
    let cards = match saved_cards {
        Some(cards) if project(cards) == widgets && (admin || cards.iter().all(member_card)) => {
            cards.to_vec()
        }
        _ => widgets
            .iter()
            .map(|kind| json!({"id": kind, "type": kind, "size": "medium"}))
            .collect(),
    };

    let mut groups = Vec::new();
    if let Some(items) = saved
        .and_then(|saved| saved.get("groups"))
        .filter(|groups| !groups.is_null())
    {
        let ids: HashSet<_> = array(&doc["apps"])?
            .iter()
            .filter_map(|app| app["id"].as_str())
            .collect();
        for group in array(items)? {
            let items: Vec<_> = array(&group["items"])?
                .iter()
                .filter(|item| item.as_str().is_some_and(|id| ids.contains(id)))
                .cloned()
                .collect();
            if !items.is_empty() {
                let mut group = group.clone();
                group["items"] = json!(items);
                groups.push(group);
            }
        }
    }

    Ok(json!({ "cards": cards, "groups": groups }))
}

fn decode(data: Option<String>) -> ApiResult<Option<Value>> {
    data.map(|data| serde_json::from_str(&data).map_err(|_| INTERNAL))
        .transpose()
}

fn read_document(db: &Connection, id: i64, admin: bool, layout: &str) -> ApiResult<Value> {
    // All representations come from the same SQLite snapshot, including on GET.
    let (data, integration, saved): (Option<String>, Option<String>, Option<String>) = db
        .query_row(
            "SELECT
            (SELECT data FROM dashboards WHERE user_id = ?1),
            (SELECT widgets FROM integration_layouts WHERE user_id = ?1 AND ?2),
            (SELECT data FROM dashboard_layouts_v3 WHERE user_id = ?1 AND ?3)",
            params![id, admin && matches!(layout, "2" | "3"), layout == "3"],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .map_err(|_| INTERNAL)?;
    let has_dashboard = data.is_some();
    let mut doc = decode(data)?.unwrap_or_else(|| {
        json!({ "apps": [], "favorites": [], "widgets": ["apps", "favorites", "system"], "theme": "dark" })
    });
    if has_dashboard && let Some(full) = decode(integration)? {
        // An older image may have replaced the base projection independently.
        if base_widgets(array(&full)?) == array(&doc["widgets"])? {
            doc["widgets"] = full;
        }
    }
    if layout == "3" {
        let saved = decode(saved)?;
        let reconciled = reconcile(&doc, saved.as_ref(), admin)?;
        append_layout(&mut doc, reconciled)?;
    }
    Ok(doc)
}

fn saved_layout(db: &Connection, id: i64) -> ApiResult<Option<Value>> {
    let data = db
        .query_row(
            "SELECT data FROM dashboard_layouts_v3 WHERE user_id = ?",
            [id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| INTERNAL)?;
    Ok(decode(data)?.filter(|saved| !saved.is_null()))
}

fn append_layout(doc: &mut Value, layout: Value) -> ApiResult<()> {
    let doc = doc.as_object_mut().ok_or(INTERNAL)?;
    let Value::Object(layout) = layout else {
        return Err(INTERNAL);
    };
    doc.extend(layout);
    Ok(())
}

fn tag(id: i64, doc: &Value) -> ApiResult<String> {
    let bytes = serde_json::to_vec(&(id, doc)).map_err(|_| INTERNAL)?;
    Ok(format!("\"{:x}\"", Sha256::digest(bytes)))
}

pub fn read(db: &Connection, id: i64, admin: bool, layout: &str) -> ApiResult<(Value, String)> {
    let doc = read_document(db, id, admin, layout)?;
    let etag = tag(id, &doc)?;
    Ok((doc, etag))
}

pub fn save(
    db: &mut Connection,
    id: i64,
    admin: bool,
    layout: &str,
    body: Value,
    if_match: Option<&str>,
) -> ApiResult<(Value, String)> {
    let v3 = layout == "3";
    let (mut doc, explicit_layout) = parse_dashboard(body, v3)?;
    let widgets = array(&doc["widgets"])?;
    let privileged = match &explicit_layout {
        Some(layout) => !array(&layout["cards"])?.iter().all(member_card),
        None => !widgets.iter().all(is_base),
    };
    if !admin && privileged {
        return Err(ADMIN_REQUIRED);
    }

    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| INTERNAL)?;
    let prior = read_document(&tx, id, admin, if v3 { "3" } else { "2" })?;
    if v3 || if_match.is_some() {
        if if_match != Some(tag(id, &prior)?.as_str()) {
            return Err(CHANGED);
        }
    } else if privileged || !array(&prior["widgets"])?.iter().all(is_base) {
        return Err(CHANGED);
    }

    let legacy_layout = if !v3 && let Some(saved) = saved_layout(&tx, id)? {
        let current = reconcile(&prior, Some(&saved), admin)?;
        if doc["widgets"] != prior["widgets"] {
            let plain = reconcile(&prior, None, admin)?;
            // A v2 tag cannot see a v3-only edit. This comparison includes field order.
            let current_cards = serde_json::to_vec(&current["cards"]).map_err(|_| INTERNAL)?;
            let plain_cards = serde_json::to_vec(&plain["cards"]).map_err(|_| INTERNAL)?;
            if current_cards != plain_cards {
                return Err(RELOAD_WIDGETS);
            }
        }
        Some(reconcile(&doc, Some(&current), admin)?)
    } else {
        None
    };

    let legacy = base_widgets(widgets);
    let mut legacy_doc = doc.clone();
    legacy_doc["widgets"] = json!(legacy);
    tx.execute(
        "INSERT INTO dashboards (user_id, data) VALUES (?1, ?2)
         ON CONFLICT(user_id) DO UPDATE SET data = excluded.data",
        params![id, legacy_doc.to_string()],
    )
    .map_err(|_| INTERNAL)?;
    if legacy.len() != widgets.len() {
        tx.execute(
            "INSERT INTO integration_layouts (user_id, widgets) VALUES (?1, ?2)
             ON CONFLICT(user_id) DO UPDATE SET widgets = excluded.widgets",
            params![id, doc["widgets"].to_string()],
        )
        .map_err(|_| INTERNAL)?;
    } else {
        tx.execute("DELETE FROM integration_layouts WHERE user_id = ?", [id])
            .map_err(|_| INTERNAL)?;
    }
    if let Some(layout) = explicit_layout.as_ref().or(legacy_layout.as_ref()) {
        tx.execute(
            "INSERT INTO dashboard_layouts_v3 (user_id, data) VALUES (?1, ?2)
             ON CONFLICT(user_id) DO UPDATE SET data = excluded.data WHERE data <> excluded.data",
            params![id, layout.to_string()],
        )
        .map_err(|_| INTERNAL)?;
    }

    if let Some(layout) = explicit_layout {
        append_layout(&mut doc, layout)?;
    }
    let etag = tag(id, &doc)?;
    tx.commit().map_err(|_| INTERNAL)?;
    Ok((doc, etag))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE users (id INTEGER PRIMARY KEY) STRICT;
             CREATE TABLE dashboards (
                 user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
                 data TEXT NOT NULL
             ) STRICT;
             CREATE TABLE integration_layouts (
                 user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
                 widgets TEXT NOT NULL
             ) STRICT;
             CREATE TABLE dashboard_layouts_v3 (
                 user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
                 data TEXT NOT NULL
             ) STRICT;
             INSERT INTO users VALUES (1), (2);",
        )
        .unwrap();
        db
    }

    fn put_v3(db: &mut Connection, body: Value) -> (Value, String) {
        let (_, prior_tag) = read(db, 1, true, "3").unwrap();
        save(db, 1, true, "3", body, Some(&prior_tag)).unwrap()
    }

    fn app(id: &str) -> Value {
        json!({
            "id": id, "name": "Media", "url": "https://media.example.test/",
            "category": "Media", "description": "", "icon": "app"
        })
    }

    #[test]
    fn etags_match_node_with_input_field_order_and_number_formatting() {
        let mut db = database();
        let (_, initial) = read(&db, 1, true, "3").unwrap();
        // These tags come from api.mjs with the same payload and SQLite user ID.
        assert_eq!(
            initial,
            "\"223baf21bab6b47d84aff9968b78e46e66c53f44e30a5ce3bf0c5f41313a945b\""
        );
        let mut body: Value = serde_json::from_str(
            r#"{
              "theme":"light",
              "groups":[{"items":["media"],"name":"TV","id":"g"}],
              "widgets":{"ignored":true},
              "apps":[{"icon":"app","url":"HTTPS://example.test/a@b","category":"TV",
                       "name":"Ö 📺","description":"\n\u0001","id":"media"}],
              "cards":[
                {"type":"storage","threshold":5e0,"id":"disk","drives":[{"label":"Disk","id":"local"}],"size":"small"},
                {"size":"large","id":"plex1","metric":"plays","type":"plex"},
                {"id":"uptime","type":"uptime","size":"medium","monitors":["first","second"],"period":"day"},
                {"id":"disk2","type":"storage","size":"medium"}
              ],
              "favorites":["media"]
            }"#,
        )
        .unwrap();
        let saved = put_v3(&mut db, body.clone());
        assert_eq!(
            saved.1,
            "\"faeb7c2fa36450903a8edb478ff4bc926c998a7162e3b9d1cf3ea0f723461e46\""
        );
        assert_eq!(read(&db, 1, true, "3").unwrap(), saved);
        let (legacy, legacy_tag) = read(&db, 1, true, "1").unwrap();
        assert_eq!(legacy["widgets"], json!(["storage"]));
        assert_eq!(
            legacy_tag,
            "\"91833a9a1a6dfa4441846524032fe617222526700f872a1a9a9418fcdbfc5bd2\""
        );
        let (full, full_tag) = read(&db, 1, true, "2").unwrap();
        assert_eq!(full["widgets"], json!(["storage", "plex"]));
        assert_eq!(
            full_tag,
            "\"4756f3a3985681839978b8f10d80e1fd77c52b2311d0b55977f4d1b84ae64494\""
        );

        body.as_object_mut().unwrap().shift_remove("widgets");
        assert_eq!(
            put_v3(&mut db, body).1,
            "\"d77c776d2fbc1287ae965ed24d5f318fcd0f97fac06a4059a2f6a0a676dc4100\""
        );
    }

    #[test]
    fn validators_reject_null_options_bad_roles_and_invalid_group_membership() {
        let mut db = database();
        let initial = read(&db, 2, false, "3").unwrap();
        assert_ne!(initial.1, read(&db, 1, true, "3").unwrap().1);
        let mut body = initial.0.clone();
        let long_id = "a".repeat(65);
        body["apps"] = json!([app(&long_id)]);
        body["groups"] = json!([{"id":"g","name":"Media","items":[long_id]}]);
        for card in [
            json!({"id":"disk","type":"storage","size":"small","drives":null}),
            json!({"id":"disk","type":"storage","size":"small","drives":[{"id":"local","label":"\u{feff}"}]}),
            json!({"id":"uptime","type":"uptime","size":"medium","monitors":["m1","m1"]}),
            json!({"id":"plex","type":"plex","size":"large","metric":"clients"}),
            json!({"id":"ha","type":"ha","size":"small","target":"sensor.x"}),
        ] {
            body["cards"] = json!([card]);
            assert_eq!(
                save(&mut db, 2, false, "3", body.clone(), None),
                Err(INVALID)
            );
        }

        body["cards"] =
            json!([{"id":"disk","type":"storage","size":"small","drives":[{"id":"remote"}]}]);
        assert_eq!(
            save(&mut db, 2, false, "3", body.clone(), None),
            Err(ADMIN_REQUIRED)
        );
        body["cards"][0]["drives"][0]["id"] = json!("local");
        let mut duplicate = body.clone();
        duplicate["groups"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"g2","name":"Second","items":[long_id]}));
        assert_eq!(save(&mut db, 2, false, "3", duplicate, None), Err(INVALID));
        assert_eq!(read(&db, 2, false, "3").unwrap(), initial);
        assert!(save(&mut db, 2, false, "3", body, Some(&initial.1)).is_ok());
    }

    #[test]
    fn stale_writes_and_destructive_legacy_changes_are_rejected() {
        let mut db = database();
        let initial = read(&db, 1, true, "3").unwrap();
        let mut custom = initial.0.clone();
        custom["cards"][0] = json!({"size":"medium","type":"apps","id":"apps"});
        let (mut legacy, legacy_tag) = read(&db, 1, true, "2").unwrap();
        for tag in [None, Some("*"), Some(legacy_tag.as_str())] {
            assert_eq!(
                save(&mut db, 1, true, "3", custom.clone(), tag),
                Err(CHANGED)
            );
        }
        let saved = put_v3(&mut db, custom.clone());
        assert_eq!(read(&db, 1, true, "2").unwrap().1, legacy_tag);
        assert_eq!(
            save(&mut db, 1, true, "3", custom, Some(&initial.1)),
            Err(CHANGED)
        );
        legacy["widgets"] = json!(["clock"]);
        assert_eq!(
            save(&mut db, 1, true, "1", legacy, Some(&legacy_tag)),
            Err(RELOAD_WIDGETS)
        );
        assert_eq!(read(&db, 1, true, "3").unwrap(), saved);
    }

    #[test]
    fn legacy_urls_and_selections_are_validated_before_writing() {
        let mut db = database();
        let initial = read(&db, 1, false, "1").unwrap();
        let mut body = initial.0.clone();
        body["apps"] = json!([app("media")]);
        body["favorites"] = json!(["media"]);
        for url in [
            "http:example.test",
            "https:///example.test",
            "https://@example.test/",
            "https://user:pass@example.test/",
            "https://example.test:80000/",
            "https://example.test/\u{feff}",
            "https://example.test/\\foo",
        ] {
            body["apps"][0]["url"] = json!(url);
            assert_eq!(
                save(&mut db, 1, false, "1", body.clone(), None),
                Err(INVALID)
            );
        }
        body["apps"][0]["url"] = json!("HTTPS://example.test:9443/a@b");
        body["favorites"] = json!(["media", "media"]);
        assert_eq!(
            save(&mut db, 1, false, "1", body.clone(), None),
            Err(INVALID)
        );
        assert_eq!(read(&db, 1, false, "1").unwrap(), initial);
        body["favorites"] = json!(["media"]);
        assert_eq!(
            save(&mut db, 1, false, "1", body.clone(), None).unwrap().0,
            body
        );
        assert!(saved_layout(&db, 1).unwrap().is_none());
    }

    #[test]
    fn rollback_projections_replace_stale_cards_and_prune_removed_apps() {
        let mut db = database();
        let mut legacy = json!({
            "apps":[app("a"),app("b")], "favorites":["a","b"],
            "widgets":["storage","plex"], "theme":"system"
        });
        let mut custom = legacy.clone();
        custom["cards"] = json!([
            {"id":"storage","type":"storage","size":"small","drives":[{"id":"remote","label":"Media"}]},
            {"id":"plex","type":"plex","size":"large","metric":"plays"}
        ]);
        custom["groups"] = json!([{"id":"g","name":"Media","items":["b","a"]}]);
        put_v3(&mut db, custom);

        let (member, _) = read(&db, 1, false, "3").unwrap();
        assert_eq!(
            member["cards"],
            json!([{"id":"storage","type":"storage","size":"medium"}])
        );
        assert_eq!(member["groups"][0]["items"], json!(["b", "a"]));
        assert_eq!(
            save(&mut db, 1, false, "2", legacy.clone(), None),
            Err(ADMIN_REQUIRED)
        );
        assert_eq!(
            save(&mut db, 1, true, "2", legacy.clone(), None),
            Err(CHANGED)
        );

        db.execute(
            "UPDATE integration_layouts SET widgets = ?",
            [r#"["storage","ha"]"#],
        )
        .unwrap();
        assert_eq!(read(&db, 1, true, "3").unwrap().0["cards"][1]["type"], "ha");
        let mut rollback = legacy.clone();
        rollback["widgets"] = json!(["clock"]);
        rollback["apps"] = json!([app("b")]);
        rollback["favorites"] = json!(["b"]);
        db.execute("UPDATE dashboards SET data = ?", [rollback.to_string()])
            .unwrap();
        let (lifted, _) = read(&db, 1, true, "3").unwrap();
        assert_eq!(
            lifted["cards"],
            json!([{"id":"clock","type":"clock","size":"medium"}])
        );
        assert_eq!(lifted["groups"][0]["items"], json!(["b"]));

        let (_, legacy_tag) = read(&db, 1, true, "2").unwrap();
        legacy["theme"] = json!("dark");
        assert!(save(&mut db, 1, true, "2", legacy, Some(&legacy_tag)).is_ok());
        let (restored, _) = read(&db, 1, true, "3").unwrap();
        assert_eq!(restored["groups"][0]["items"], json!(["b"]));
        assert_eq!(
            restored["cards"][0],
            json!({"id":"storage","type":"storage","size":"medium"})
        );
        assert_eq!(
            restored["cards"][1],
            json!({"id":"plex","type":"plex","size":"medium"})
        );
    }

    #[test]
    fn v3_write_error_rolls_back_both_projections_and_unchanged_layout_skips_update() {
        let mut db = database();
        let initial = read(&db, 1, true, "3").unwrap();
        let mut original = initial.0;
        original["cards"] = json!([{"id":"clock","type":"clock","size":"medium","name":"Time"}]);
        let saved = put_v3(&mut db, original);
        let mut legacy = read(&db, 1, true, "1").unwrap();
        db.execute_batch(
            "CREATE TRIGGER reject_update BEFORE UPDATE ON dashboard_layouts_v3
             BEGIN SELECT RAISE(ABORT, 'reject layout'); END;",
        )
        .unwrap();
        let mut changed = saved.0.clone();
        changed["theme"] = json!("light");
        changed["cards"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"plex","type":"plex","size":"medium"}));
        assert_eq!(
            save(&mut db, 1, true, "3", changed, Some(&saved.1)),
            Err(INTERNAL)
        );
        assert_eq!(read(&db, 1, true, "1").unwrap(), legacy);
        assert_eq!(read(&db, 1, true, "2").unwrap(), legacy);
        assert_eq!(read(&db, 1, true, "3").unwrap(), saved);

        legacy.0["theme"] = json!("light");
        assert!(save(&mut db, 1, true, "1", legacy.0, None).is_ok());
        let (themed, _) = read(&db, 1, true, "3").unwrap();
        assert_eq!(themed["theme"], "light");
        assert_eq!(themed["cards"], saved.0["cards"]);
    }
}
