use crate::{auth::Auth, server::Failure};
use axum::body::Bytes;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{Connection, Executor, Sqlite, SqliteConnection, SqlitePool};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ops::AsyncFnOnce;
use std::sync::Arc;
use tokio::sync::Mutex;
use url::Url;

pub type ApiResult<T> = Result<T, (u16, &'static str)>;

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

fn distinct_entries(entries: &[Value], max: usize, mut valid: impl FnMut(&Value) -> bool) -> bool {
    let mut ids = HashSet::new();
    entries.len() <= max
        && entries
            .iter()
            .all(|entry| valid(entry) && entry["id"].as_str().is_some_and(|id| ids.insert(id)))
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
                && drives.as_array().is_some_and(|drives| {
                    !drives.is_empty() && distinct_entries(drives, 3, valid_drive)
                })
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

fn valid_groups(groups: &[Value], apps: &[Value]) -> bool {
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

fn valid_discovery_key(value: &Value) -> bool {
    value.as_str().is_some_and(|key| {
        key.len() == 64 && key.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn hidden_discovery(value: &Value) -> ApiResult<Vec<Value>> {
    if !valid_selection(value, 512, valid_discovery_key) {
        return Err(INVALID);
    }
    Ok(array(value)?.to_vec())
}

#[derive(Default)]
struct CardLayout {
    cards: Vec<Value>,
    groups: Vec<Value>,
    origins: BTreeMap<String, String>,
    hidden_discovery: Option<Vec<Value>>,
}

impl CardLayout {
    fn take(base: &mut Value) -> Option<Self> {
        let base = base.as_object_mut()?;
        let Value::Array(cards) = base.shift_remove("cards")? else {
            return None;
        };
        let Value::Array(groups) = base.shift_remove("groups")? else {
            return None;
        };
        // Keep discovery preferences and import provenance out of v0/v2.
        let hidden_discovery = base
            .shift_remove("hiddenDiscovery")
            .as_ref()
            .map(hidden_discovery)
            .transpose()
            .ok()?;
        let mut origins = BTreeMap::new();
        for app in base.get_mut("apps")?.as_array_mut()? {
            if let Some(key) = app.as_object_mut()?.shift_remove("discoveryKey") {
                if !valid_discovery_key(&key) {
                    return None;
                }
                origins.insert(app["id"].as_str()?.to_owned(), key.as_str()?.to_owned());
            }
        }
        Some(Self {
            cards,
            groups,
            origins,
            hidden_discovery,
        })
    }

    fn append(self, base: &mut Value, admin: bool) {
        if let Some(apps) = base["apps"].as_array_mut() {
            for app in apps {
                if let Some(key) = app["id"].as_str().and_then(|id| self.origins.get(id)) {
                    app["discoveryKey"] = json!(key);
                }
            }
        }
        base["cards"] = Value::Array(self.cards);
        base["groups"] = Value::Array(self.groups);
        if admin && let Some(keys) = self.hidden_discovery.filter(|keys| !keys.is_empty()) {
            base["hiddenDiscovery"] = Value::Array(keys);
        }
    }

    fn member_allowed(&self) -> bool {
        self.cards.iter().all(member_card)
    }
}

struct Update {
    base: Value,
    layout: Option<CardLayout>,
}

impl Update {
    fn parse(mut base: Value, v3: bool) -> ApiResult<Self> {
        let layout = if v3 {
            let mut layout = CardLayout::take(&mut base).ok_or(INVALID)?;
            if !distinct_entries(&layout.cards, 32, valid_card) {
                return Err(INVALID);
            }
            for card in &mut layout.cards {
                if let Some(threshold) = card.get_mut("threshold") {
                    // JSON.stringify emits the same integer for 5, 5.0 and 5e0.
                    *threshold = json!(threshold.as_f64().ok_or(INVALID)? as u8);
                }
            }
            base["widgets"] = json!(project(&layout.cards));
            if !valid_groups(&layout.groups, base["apps"].as_array().ok_or(INVALID)?) {
                return Err(INVALID);
            }
            Some(layout)
        } else {
            None
        };
        if !valid_dashboard(&base) {
            return Err(INVALID);
        }
        Ok(Self { base, layout })
    }

    fn privileged(&self) -> ApiResult<bool> {
        match &self.layout {
            Some(layout) => Ok(layout.hidden_discovery.is_some() || !layout.member_allowed()),
            None => Ok(!array(&self.base["widgets"])?.iter().all(is_base)),
        }
    }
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

fn default_base() -> Value {
    json!({ "apps": [], "favorites": [], "widgets": ["apps", "favorites", "system"], "theme": "dark" })
}

fn plain_cards(widgets: &[Value]) -> Vec<Value> {
    widgets
        .iter()
        .map(|kind| json!({"id": kind, "type": kind, "size": "medium"}))
        .collect()
}

fn reconcile(base: &Value, saved: Option<CardLayout>, admin: bool) -> ApiResult<CardLayout> {
    let saved = saved.unwrap_or_default();
    let widgets = array(&base["widgets"])?;
    let cards = if (admin || saved.member_allowed()) && project(&saved.cards) == widgets {
        saved.cards
    } else {
        plain_cards(widgets)
    };
    let ids: HashSet<_> = array(&base["apps"])?
        .iter()
        .filter_map(|app| app["id"].as_str())
        .collect();
    let mut groups = Vec::new();
    for mut group in saved.groups {
        let items: Vec<_> = array(&group["items"])?
            .iter()
            .filter(|item| item.as_str().is_some_and(|id| ids.contains(id)))
            .cloned()
            .collect();
        if !items.is_empty() {
            group["items"] = Value::Array(items);
            groups.push(group);
        }
    }
    let mut origins = saved.origins;
    origins.retain(|id, _| ids.contains(id.as_str()));
    Ok(CardLayout {
        cards,
        groups,
        origins,
        hidden_discovery: saved.hidden_discovery,
    })
}

// The base object retains JSON member order, which is part of the existing ETag.
struct Dashboard {
    base: Value,
    layout: Option<CardLayout>,
}

impl Dashboard {
    fn into_view(mut self, view: View) -> ApiResult<Value> {
        if view.has_cards() {
            let admin = view == View::AdminCards;
            reconcile(&self.base, self.layout, admin)?.append(&mut self.base, admin);
        }
        Ok(self.base)
    }

    async fn persist(&self, tx: &mut SqliteConnection, id: i64) -> sqlx::Result<()> {
        let widgets = self.base["widgets"].as_array().expect("validated widgets");
        let projected = base_widgets(widgets);
        let mut legacy = self.base.clone();
        let has_integrations = projected.len() != widgets.len();
        legacy["widgets"] = Value::Array(projected);
        sqlx::query(
            "INSERT INTO dashboards (user_id, data) VALUES (?, ?)
             ON CONFLICT(user_id) DO UPDATE SET data = excluded.data",
        )
        .bind(id)
        .bind(legacy.to_string())
        .execute(&mut *tx)
        .await?;

        if has_integrations {
            sqlx::query(
                "INSERT INTO integration_layouts (user_id, widgets) VALUES (?, ?)
                 ON CONFLICT(user_id) DO UPDATE SET widgets = excluded.widgets",
            )
            .bind(id)
            .bind(self.base["widgets"].to_string())
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query("DELETE FROM integration_layouts WHERE user_id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        if let Some(layout) = &self.layout {
            let mut data = json!({ "cards": layout.cards, "groups": layout.groups });
            if !layout.origins.is_empty() {
                data["origins"] = json!(layout.origins);
            }
            if let Some(keys) = layout
                .hidden_discovery
                .as_ref()
                .filter(|keys| !keys.is_empty())
            {
                data["hiddenDiscovery"] = json!(keys);
            }
            sqlx::query(
                "INSERT INTO dashboard_layouts_v3 (user_id, data) VALUES (?, ?)
                 ON CONFLICT(user_id) DO UPDATE SET data = excluded.data
                 WHERE dashboard_layouts_v3.data <> excluded.data",
            )
            .bind(id)
            .bind(data.to_string())
            .execute(&mut *tx)
            .await?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum View {
    Legacy,
    Integrations,
    MemberCards,
    AdminCards,
}

impl View {
    fn for_request(admin: bool, layout: &str) -> Self {
        match (admin, layout) {
            (true, "3") => Self::AdminCards,
            (false, "3") => Self::MemberCards,
            (true, "2") => Self::Integrations,
            _ => Self::Legacy,
        }
    }

    fn has_cards(self) -> bool {
        matches!(self, Self::AdminCards | Self::MemberCards)
    }

    fn has_integrations(self) -> bool {
        matches!(self, Self::AdminCards | Self::Integrations)
    }
}

type Response = (Bytes, String);

fn encode(id: i64, doc: &Value) -> ApiResult<Response> {
    let body = Bytes::from(serde_json::to_vec(doc).map_err(|_| INTERNAL)?);
    let mut hash = Sha256::new();
    // Hash the JSON [id, doc], using the exact bytes that go into the response.
    hash.update(b"[");
    hash.update(id.to_string());
    hash.update(b",");
    hash.update(&body);
    hash.update(b"]");
    Ok((body, format!("\"{}\"", crate::hex::lower(hash.finalize()))))
}

const MAX_CACHE_ENTRIES: usize = 256;
const MAX_CACHE_BYTES: usize = 8 * 1024 * 1024;

type CacheKey = (i64, View);

#[derive(Default)]
struct ResponseCache {
    entries: HashMap<CacheKey, Response>,
    order: VecDeque<CacheKey>,
    bytes: usize,
}

impl ResponseCache {
    fn insert(&mut self, key: CacheKey, response: Response) {
        debug_assert!(!self.entries.contains_key(&key));
        let cost = response.0.len() + response.1.len();
        if cost > MAX_CACHE_BYTES {
            return;
        }
        while self.entries.len() >= MAX_CACHE_ENTRIES || self.bytes + cost > MAX_CACHE_BYTES {
            let oldest = self.order.pop_front().expect("nonempty dashboard cache");
            let (body, tag) = self
                .entries
                .remove(&oldest)
                .expect("cache order matches keys");
            self.bytes -= body.len() + tag.len();
        }
        self.bytes += cost;
        self.order.push_back(key);
        self.entries.insert(key, response);
    }
}

struct ObservedCache {
    reader: SqliteConnection,
    version: Option<i64>,
    responses: ResponseCache,
}

/// Share this service across requests to reuse the response cache.
#[derive(Clone)]
pub struct Dashboards {
    pool: SqlitePool,
    cache: Arc<Mutex<ObservedCache>>,
}

impl Dashboards {
    /// Initialize after authentication has created the users table.
    pub async fn new(pool: SqlitePool) -> Result<Self, sqlx::Error> {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::raw_sql(
            "CREATE TABLE IF NOT EXISTS dashboards (
                user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
                data TEXT NOT NULL
            ) STRICT;
            CREATE TABLE IF NOT EXISTS integration_layouts (
                user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
                widgets TEXT NOT NULL
            ) STRICT;
            CREATE TABLE IF NOT EXISTS dashboard_layouts_v3 (
                user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
                data TEXT NOT NULL
            ) STRICT;",
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        // SQLite only compares data_version across calls on the same connection.
        // This connection does no writes, so both our commits and older servers' commits advance it.
        let reader = SqliteConnection::connect_with(&pool.connect_options()).await?;
        Ok(Self {
            pool,
            cache: Arc::new(Mutex::new(ObservedCache {
                reader,
                version: None,
                responses: ResponseCache::default(),
            })),
        })
    }

    pub async fn read(&self, id: i64, admin: bool, layout: &str) -> ApiResult<(Bytes, String)> {
        let view = View::for_request(admin, layout);
        let key = (id, view);
        let mut cache = self.cache.lock().await;
        let version: i64 = sqlx::query_scalar("PRAGMA main.data_version")
            .fetch_one(&mut cache.reader)
            .await
            .map_err(|_| INTERNAL)?;
        if cache.version != Some(version) {
            cache.responses = ResponseCache::default();
            cache.version = Some(version);
        }
        if let Some(response) = cache.responses.entries.get(&key) {
            return Ok(response.clone());
        }

        // If a writer commits between the version check and this read, the next
        // request will see that change and discard the entry before reusing it.
        let doc = load(&mut cache.reader, id, view, view.has_cards())
            .await?
            .into_view(view)?;
        let response = encode(id, &doc)?;
        cache.responses.insert(key, response.clone());
        Ok(response)
    }

    pub async fn save(
        &self,
        token: Option<&str>,
        layout: &str,
        body: Value,
        tag: Option<&str>,
    ) -> ApiResult<Response> {
        self.save_with(layout, body, tag, async |db| {
            let user = Auth::require_current(db, token)
                .await
                .map_err(|Failure(status, detail)| (status.as_u16(), detail))?;
            Ok((user.id, user.admin()))
        })
        .await
    }

    async fn save_with(
        &self,
        layout: &str,
        body: Value,
        tag: Option<&str>,
        authenticate: impl AsyncFnOnce(&mut SqliteConnection) -> ApiResult<(i64, bool)>,
    ) -> ApiResult<(Bytes, String)> {
        let update = Update::parse(body, layout == "3")?;
        let privileged = update.privileged()?;

        let mut db = self.pool.acquire().await.map_err(|_| INTERNAL)?;
        let mut tx = db
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|_| INTERNAL)?;
        let result = async {
            let (id, admin) = authenticate(&mut tx).await?;
            if !admin && privileged {
                return Err(ADMIN_REQUIRED);
            }
            save_in_transaction(&mut tx, id, admin, update, privileged, tag).await
        }
        .await;
        let response = match result {
            Ok(response) => response,
            Err(error) => {
                // Release the SQLite write lock before a client can act on the error.
                if tx.rollback().await.is_err() {
                    let _ = db.close().await;
                    return Err(INTERNAL);
                }
                return Err(error);
            }
        };
        if tx.commit().await.is_err() {
            // A failed commit consumes the transaction and queues its rollback on this connection.
            // The ping runs behind that rollback, so a connection still in a transaction is unusable.
            if db.ping().await.is_err() || db.is_in_transaction() {
                let _ = db.close().await;
            }
            return Err(INTERNAL);
        }
        Ok(response)
    }
}

async fn save_in_transaction(
    tx: &mut SqliteConnection,
    id: i64,
    admin: bool,
    mut update: Update,
    privileged: bool,
    tag: Option<&str>,
) -> ApiResult<Response> {
    let v3 = update.layout.is_some();
    let view = View::for_request(admin, if v3 { "3" } else { "2" });
    let Dashboard {
        base: mut prior,
        layout: mut saved,
    } = load(&mut *tx, id, view, true).await?;
    if let Some(layout) = &mut update.layout {
        let current = reconcile(&prior, saved.take(), admin)?;
        // Older v3 clients omit this field. Only an explicit [] clears it.
        if layout.hidden_discovery.is_none() {
            layout.hidden_discovery = current.hidden_discovery.clone();
        }
        current.append(&mut prior, admin);
    }
    if v3 || tag.is_some() {
        if tag != Some(encode(id, &prior)?.1.as_str()) {
            return Err(CHANGED);
        }
    } else if privileged || !array(&prior["widgets"])?.iter().all(is_base) {
        return Err(CHANGED);
    }

    let mut next = Dashboard {
        base: update.base,
        layout: update.layout,
    };
    if let Some(saved) = saved {
        let current = reconcile(&prior, Some(saved), admin)?;
        if next.base["widgets"] != prior["widgets"] {
            // Older tags cannot see edits to cards, including their JSON field order.
            let plain = plain_cards(array(&prior["widgets"])?);
            if serde_json::to_vec(&current.cards).map_err(|_| INTERNAL)?
                != serde_json::to_vec(&plain).map_err(|_| INTERNAL)?
            {
                return Err(RELOAD_WIDGETS);
            }
        }
        next.layout = Some(reconcile(&next.base, Some(current), admin)?);
    }

    next.persist(tx, id).await.map_err(|_| INTERNAL)?;
    // Return the accepted PUT document in its request format, without reconciling it again.
    if v3 {
        next.layout.ok_or(INTERNAL)?.append(&mut next.base, admin);
    }
    encode(id, &next.base)
}

async fn load<'a>(
    db: impl Executor<'a, Database = Sqlite>,
    id: i64,
    view: View,
    with_cards: bool,
) -> ApiResult<Dashboard> {
    // All three reads must share one SQLite snapshot, even outside a write transaction.
    let (base, integration, saved): (Option<String>, Option<String>, Option<String>) =
        sqlx::query_as(
            "SELECT
                (SELECT data FROM dashboards WHERE user_id = ?1),
                (SELECT widgets FROM integration_layouts WHERE user_id = ?1 AND ?2),
                (SELECT data FROM dashboard_layouts_v3 WHERE user_id = ?1 AND ?3)",
        )
        .bind(id)
        .bind(view.has_integrations())
        .bind(with_cards)
        .fetch_one(db)
        .await
        .map_err(|_| INTERNAL)?;
    let has_dashboard = base.is_some();
    let mut base = decode(base)?.unwrap_or_else(default_base);
    if has_dashboard && let Some(full) = decode(integration)? {
        // An older image may have replaced the base projection independently.
        if base_widgets(array(&full)?) == array(&base["widgets"])? {
            base["widgets"] = full;
        }
    }
    let layout = decode(saved)?
        .filter(|saved| !saved.is_null())
        .map(|saved| -> ApiResult<CardLayout> {
            let groups = &saved["groups"];
            Ok(CardLayout {
                cards: array(&saved["cards"])?.to_vec(),
                hidden_discovery: saved
                    .get("hiddenDiscovery")
                    .map(hidden_discovery)
                    .transpose()
                    .map_err(|_| INTERNAL)?,
                origins: saved
                    .get("origins")
                    .map(|v| serde_json::from_value(v.clone()))
                    .transpose()
                    .map_err(|_| INTERNAL)?
                    .unwrap_or_default(),
                groups: if groups.is_null() {
                    Vec::new()
                } else {
                    array(groups)?.to_vec()
                },
            })
        })
        .transpose()?;
    Ok(Dashboard { base, layout })
}

fn decode(data: Option<String>) -> ApiResult<Option<Value>> {
    data.map(|data| serde_json::from_str(&data).map_err(|_| INTERNAL))
        .transpose()
}

#[cfg(test)]
mod tests;
