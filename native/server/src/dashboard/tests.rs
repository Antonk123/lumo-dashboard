use super::*;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use std::time::Duration;

async fn pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::raw_sql(
        "CREATE TABLE users (id INTEGER PRIMARY KEY) STRICT;
         INSERT INTO users VALUES (1), (2), (3), (4);",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool
}

async fn open(pool: SqlitePool) -> Result<Dashboards, sqlx::Error> {
    let mut tx = pool.begin().await?;
    crate::schema::migrate(&mut tx).await.unwrap();
    tx.commit().await?;
    Dashboards::new(pool).await
}

async fn database() -> Dashboards {
    open(pool().await).await.unwrap()
}

fn decode((bytes, tag): Response) -> (Value, String) {
    (serde_json::from_slice(&bytes).unwrap(), tag)
}

async fn read(db: &Dashboards, id: i64, admin: bool, version: &str) -> ApiResult<(Value, String)> {
    db.read(id, admin, version).await.map(decode)
}

async fn save(
    db: &Dashboards,
    id: i64,
    admin: bool,
    version: &str,
    doc: Value,
    tag: Option<&str>,
) -> ApiResult<(Value, String)> {
    db.save_with(version, doc, tag, async |_| Ok((id, admin)))
        .await
        .map(decode)
}

async fn put_v3(db: &Dashboards, body: Value) -> (Value, String) {
    let (_, tag) = db.read(1, true, "3").await.unwrap();
    save(db, 1, true, "3", body, Some(&tag)).await.unwrap()
}

fn app(id: &str) -> Value {
    json!({
        "id": id, "name": "Media", "url": "https://media.example.test/",
        "category": "Media", "description": "", "icon": "app"
    })
}

#[tokio::test]
async fn etags_match_node_with_input_field_order_and_number_formatting() {
    let db = database().await;
    let (_, initial) = read(&db, 1, true, "3").await.unwrap();
    // These tags come from a previous release with the same payload and SQLite user ID.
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
    let saved = put_v3(&db, body.clone()).await;
    assert_eq!(
        saved.1,
        "\"faeb7c2fa36450903a8edb478ff4bc926c998a7162e3b9d1cf3ea0f723461e46\""
    );
    assert_eq!(read(&db, 1, true, "3").await.unwrap(), saved);
    let (legacy, legacy_tag) = read(&db, 1, true, "1").await.unwrap();
    assert_eq!(legacy["widgets"], json!(["storage"]));
    assert_eq!(
        legacy_tag,
        "\"91833a9a1a6dfa4441846524032fe617222526700f872a1a9a9418fcdbfc5bd2\""
    );
    let (full, full_tag) = read(&db, 1, true, "2").await.unwrap();
    assert_eq!(full["widgets"], json!(["storage", "plex"]));
    assert_eq!(
        full_tag,
        "\"4756f3a3985681839978b8f10d80e1fd77c52b2311d0b55977f4d1b84ae64494\""
    );

    body.as_object_mut().unwrap().shift_remove("widgets");
    assert_eq!(
        put_v3(&db, body).await.1,
        "\"d77c776d2fbc1287ae965ed24d5f318fcd0f97fac06a4059a2f6a0a676dc4100\""
    );
}

#[tokio::test]
async fn validators_reject_null_options_bad_roles_and_invalid_group_membership() {
    let db = database().await;
    let initial = read(&db, 2, false, "3").await.unwrap();
    assert_ne!(initial.1, read(&db, 1, true, "3").await.unwrap().1);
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
            save(&db, 2, false, "3", body.clone(), None).await,
            Err(INVALID)
        );
    }

    body["cards"] =
        json!([{"id":"disk","type":"storage","size":"small","drives":[{"id":"remote"}]}]);
    assert_eq!(
        save(&db, 2, false, "3", body.clone(), None).await,
        Err(ADMIN_REQUIRED)
    );
    body["cards"][0]["drives"][0]["id"] = json!("local");
    let mut duplicate = body.clone();
    duplicate["groups"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"g2","name":"Second","items":[long_id]}));
    assert_eq!(
        save(&db, 2, false, "3", duplicate, None).await,
        Err(INVALID)
    );
    assert_eq!(read(&db, 2, false, "3").await.unwrap(), initial);
    assert!(
        save(&db, 2, false, "3", body, Some(&initial.1))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn stale_writes_and_destructive_legacy_changes_are_rejected() {
    let db = database().await;
    let initial = read(&db, 1, true, "3").await.unwrap();
    let mut custom = initial.0.clone();
    custom["cards"][0] = json!({"size":"medium","type":"apps","id":"apps"});
    let (mut legacy, legacy_tag) = read(&db, 1, true, "2").await.unwrap();
    for tag in [None, Some("*"), Some(legacy_tag.as_str())] {
        assert_eq!(
            save(&db, 1, true, "3", custom.clone(), tag).await,
            Err(CHANGED)
        );
    }
    let saved = put_v3(&db, custom.clone()).await;
    assert_eq!(read(&db, 1, true, "2").await.unwrap().1, legacy_tag);
    assert_eq!(
        save(&db, 1, true, "3", custom, Some(&initial.1)).await,
        Err(CHANGED)
    );
    legacy["widgets"] = json!(["clock"]);
    assert_eq!(
        save(&db, 1, true, "1", legacy, Some(&legacy_tag)).await,
        Err(RELOAD_WIDGETS)
    );
    assert_eq!(read(&db, 1, true, "3").await.unwrap(), saved);
}

#[tokio::test]
async fn legacy_urls_and_selections_are_validated_before_writing() {
    let db = database().await;
    let initial = read(&db, 1, false, "1").await.unwrap();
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
            save(&db, 1, false, "1", body.clone(), None).await,
            Err(INVALID)
        );
    }
    body["apps"][0]["url"] = json!("HTTPS://example.test:9443/a@b");
    body["favorites"] = json!(["media", "media"]);
    assert_eq!(
        save(&db, 1, false, "1", body.clone(), None).await,
        Err(INVALID)
    );
    assert_eq!(read(&db, 1, false, "1").await.unwrap(), initial);
    body["favorites"] = json!(["media"]);
    assert_eq!(
        save(&db, 1, false, "1", body.clone(), None)
            .await
            .unwrap()
            .0,
        body
    );
}

#[tokio::test]
async fn reads_all_old_tables_and_reconciles_rollback_edits() {
    let pool = pool().await;
    sqlx::raw_sql(
        "CREATE TABLE dashboards (user_id INTEGER PRIMARY KEY, data TEXT NOT NULL) STRICT;
         CREATE TABLE integration_layouts (user_id INTEGER PRIMARY KEY, widgets TEXT NOT NULL) STRICT;
         CREATE TABLE dashboard_layouts_v3 (user_id INTEGER PRIMARY KEY, data TEXT NOT NULL) STRICT;",
    )
    .execute(&pool)
    .await
    .unwrap();

    let mut previous = json!({
        "apps": [app("media")], "favorites": ["media"], "widgets": ["storage"], "theme": "light"
    });
    let matching = json!({
        "cards": [
            {"id":"drive", "type":"storage", "size":"small", "drives":[{"id":"remote"}]},
            {"id":"history", "type":"plex", "size":"large", "metric":"plays"}
        ],
        "groups": [{"id":"tv", "name":"TV", "items":["removed", "media"]}]
    });
    for id in [1, 2] {
        sqlx::query("INSERT INTO dashboards VALUES (?, ?)")
            .bind(id)
            .bind(previous.to_string())
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO integration_layouts VALUES (?, ?)")
            .bind(id)
            .bind(r#"["storage","plex"]"#)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO dashboard_layouts_v3 VALUES (?, ?)")
            .bind(id)
            .bind(matching.to_string())
            .execute(&pool)
            .await
            .unwrap();
        previous["widgets"] = json!(["clock"]);
    }

    let db = open(pool.clone()).await.unwrap();
    let (unchanged, _) = read(&db, 1, true, "3").await.unwrap();
    assert_eq!(unchanged["cards"], matching["cards"]);
    assert_eq!(unchanged["widgets"], json!(["storage", "plex"]));
    assert_eq!(unchanged["groups"][0]["items"], json!(["media"]));
    let (legacy, _) = read(&db, 1, true, "").await.unwrap();
    assert_eq!(legacy["widgets"], json!(["storage"]));
    let (member, _) = read(&db, 1, false, "3").await.unwrap();
    assert_eq!(member["cards"], json!(plain_cards(&[json!("storage")])));
    assert_eq!(member["groups"], unchanged["groups"]);

    let (rolled_back, _) = read(&db, 2, true, "3").await.unwrap();
    assert_eq!(rolled_back["cards"], json!(plain_cards(&[json!("clock")])));
    assert_eq!(rolled_back["widgets"], json!(["clock"]));
    assert_eq!(rolled_back["groups"], unchanged["groups"]);

    let rows: Vec<i64> = sqlx::query_scalar("SELECT user_id FROM dashboards ORDER BY user_id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(rows, [1, 2]);
}

#[tokio::test]
async fn reads_base_only_databases_and_saves_all_projections() {
    let pool = pool().await;
    sqlx::query("CREATE TABLE dashboards (user_id INTEGER PRIMARY KEY, data TEXT NOT NULL)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO dashboards VALUES (1, ?)")
        .bind(default_base().to_string())
        .execute(&pool)
        .await
        .unwrap();

    let db = open(pool.clone()).await.unwrap();
    let (mut original, tag) = read(&db, 1, true, "3").await.unwrap();
    assert_eq!(
        original["cards"],
        json!(plain_cards(array(&default_base()["widgets"]).unwrap()))
    );
    original["theme"] = json!("light");
    original["cards"] = json!([
        {"id":"clock", "type":"clock", "size":"medium"},
        {"id":"tv", "type":"plex", "size":"large"}
    ]);
    let saved = save(&db, 1, true, "3", original, Some(&tag)).await.unwrap();
    drop(db);

    let (base, integration, layout): (String, String, String) = sqlx::query_as(
        "SELECT d.data, i.widgets, v.data FROM dashboards d
         JOIN integration_layouts i USING (user_id)
         JOIN dashboard_layouts_v3 v USING (user_id)
         WHERE user_id = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let base: Value = serde_json::from_str(&base).unwrap();
    let integration: Value = serde_json::from_str(&integration).unwrap();
    let layout: Value = serde_json::from_str(&layout).unwrap();
    assert_eq!(base["theme"], "light");
    assert_eq!(base["widgets"], json!(["clock"]));
    assert_eq!(integration, json!(["clock", "plex"]));
    assert_eq!(
        layout,
        json!({"cards":saved.0["cards"], "groups":saved.0["groups"]})
    );
    let restarted = open(pool).await.unwrap();
    assert_eq!(read(&restarted, 1, true, "3").await.unwrap(), saved);
}

#[tokio::test]
async fn external_wal_commits_refresh_cached_layouts_and_survive_restart() {
    external_commits_refresh_cached_layouts(SqliteJournalMode::Wal).await;
}

#[tokio::test]
async fn external_rollback_journal_commits_refresh_cached_layouts_and_survive_restart() {
    external_commits_refresh_cached_layouts(SqliteJournalMode::Delete).await;
}

async fn external_commits_refresh_cached_layouts(journal_mode: SqliteJournalMode) {
    let dir = tempfile::tempdir().unwrap();
    let options = SqliteConnectOptions::new()
        .filename(dir.path().join("lumo.sqlite"))
        .create_if_missing(true)
        .journal_mode(journal_mode);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options.clone())
        .await
        .unwrap();
    sqlx::raw_sql(
        "CREATE TABLE users (id INTEGER PRIMARY KEY) STRICT;
         INSERT INTO users VALUES (1);",
    )
    .execute(&pool)
    .await
    .unwrap();
    let db = open(pool.clone()).await.unwrap();
    let (mut doc, _) = read(&db, 1, true, "3").await.unwrap();
    doc["apps"] = json!([app("media")]);
    doc["groups"] = json!([{"id":"tv","name":"TV","items":["media"]}]);
    doc["cards"] = json!([
        {"id":"apps", "type":"apps", "size":"small"},
        {"id":"plex", "type":"plex", "size":"large"}
    ]);
    let saved = put_v3(&db, doc).await;
    assert_eq!(read(&db, 1, true, "3").await.unwrap(), saved);
    assert_eq!(read(&db, 1, true, "3").await.unwrap(), saved);

    let mut external = SqliteConnection::connect_with(&options).await.unwrap();
    let mut external_tx = external.begin().await.unwrap();
    sqlx::query("UPDATE integration_layouts SET widgets = ? WHERE user_id = 1")
        .bind(r#"["apps","ha"]"#)
        .execute(&mut *external_tx)
        .await
        .unwrap();
    assert_eq!(read(&db, 1, true, "3").await.unwrap(), saved);
    external_tx.commit().await.unwrap();
    let (from_v2, fresh_tag) = read(&db, 1, true, "3").await.unwrap();
    assert_eq!(
        from_v2["cards"],
        json!(plain_cards(&[json!("apps"), json!("ha")]))
    );
    assert_eq!(from_v2["groups"], saved.0["groups"]);
    assert_ne!(fresh_tag, saved.1);
    assert_eq!(
        save(&db, 1, true, "3", saved.0.clone(), Some(&saved.1)).await,
        Err(CHANGED)
    );

    let mut v1 = default_base();
    v1["widgets"] = json!(["clock"]);
    sqlx::query("UPDATE dashboards SET data = ? WHERE user_id = 1")
        .bind(v1.to_string())
        .execute(&mut external)
        .await
        .unwrap();
    let (latest, _) = read(&db, 1, true, "3").await.unwrap();
    assert_eq!(latest["cards"], json!(plain_cards(&[json!("clock")])));
    assert_eq!(latest["groups"], json!([]));
    drop(db);
    external.close().await.unwrap();
    pool.close().await;

    let reopened = open(SqlitePool::connect_with(options).await.unwrap())
        .await
        .unwrap();
    assert_eq!(read(&reopened, 1, true, "3").await.unwrap().0, latest);
    let (_, tag) = read(&reopened, 1, true, "2").await.unwrap();
    assert!(
        save(&reopened, 1, true, "", default_base(), Some(&tag))
            .await
            .is_ok()
    );
    let (restored, _) = read(&reopened, 1, true, "3").await.unwrap();
    assert_eq!(restored["groups"], json!([]));
    assert_eq!(
        restored["cards"],
        json!(plain_cards(array(&default_base()["widgets"]).unwrap()))
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM integration_layouts")
        .fetch_one(&reopened.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn legacy_save_preserves_cards_and_prunes_groups() {
    let db = database().await;
    let (mut doc, _) = read(&db, 1, true, "3").await.unwrap();
    doc["apps"] = json!([app("media"), app("news")]);
    doc["groups"] = json!([{"id":"tv", "name":"TV", "items":["media", "news"]}]);
    doc["cards"] = json!([{"id":"tv", "type":"plex", "size":"large", "metric":"plays"}]);
    let (saved, _) = put_v3(&db, doc).await;

    let (mut base, _) = read(&db, 1, true, "").await.unwrap();
    let (mut legacy, full_tag) = read(&db, 1, true, "2").await.unwrap();
    base["theme"] = json!("light");
    assert_eq!(save(&db, 1, true, "", base, None).await, Err(CHANGED));
    assert_eq!(
        save(&db, 1, false, "2", legacy.clone(), Some(&full_tag)).await,
        Err(ADMIN_REQUIRED)
    );

    legacy["apps"] = json!([app("news")]);
    assert!(
        save(&db, 1, true, "", legacy, Some(&full_tag))
            .await
            .is_ok()
    );
    let (after, _) = read(&db, 1, true, "3").await.unwrap();
    assert_eq!(after["cards"], saved["cards"]);
    assert_eq!(after["groups"][0]["items"], json!(["news"]));
}

#[tokio::test]
async fn cached_reads_are_isolated_and_concurrent_saves_compare_committed_state() {
    let db = database().await;
    let (mut doc, _) = read(&db, 1, true, "3").await.unwrap();
    doc["cards"] = json!([{"id":"tv", "type":"plex", "size":"large"}]);
    put_v3(&db, doc.clone()).await;
    let (admin, tag) = read(&db, 1, true, "3").await.unwrap();
    let (member, member_tag) = read(&db, 1, false, "3").await.unwrap();
    let isolated = read(&db, 2, false, "3").await.unwrap();
    assert_ne!(admin["cards"], member["cards"]);
    assert_ne!(tag, member_tag);
    assert_ne!(member_tag, isolated.1);

    // Check that the hot path can serve the bytes with no SQLite connection available.
    let connection = db.pool.acquire().await.unwrap();
    let cached = tokio::time::timeout(Duration::from_secs(1), db.read(1, true, "3"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(decode(cached), (admin, tag.clone()));
    drop(connection);

    let mut light = doc.clone();
    light["theme"] = json!("light");
    let mut system = doc;
    system["theme"] = json!("system");
    let (a, b) = tokio::join!(
        save(&db, 1, true, "3", light, Some(&tag)),
        save(&db, 1, true, "3", system, Some(&tag))
    );
    let winner = match (a, b) {
        (Ok(winner), Err(CHANGED)) | (Err(CHANGED), Ok(winner)) => winner,
        results => panic!("expected exactly one save, got {results:?}"),
    };
    assert_eq!(read(&db, 1, true, "3").await.unwrap(), winner);
    let after_member = read(&db, 1, false, "3").await.unwrap().0;
    assert_eq!(after_member["theme"], winner.0["theme"]);
    assert_eq!(after_member["cards"], member["cards"]);
    assert_eq!(read(&db, 2, false, "3").await.unwrap(), isolated);
}

#[tokio::test]
async fn write_failure_leaves_the_row_and_cached_projections_unchanged() {
    let db = database().await;
    let (mut doc, _) = read(&db, 1, true, "3").await.unwrap();
    doc["cards"] = json!([{"id":"clock", "type":"clock", "size":"medium", "name":"Time"}]);
    let saved = put_v3(&db, doc).await;
    let legacy = read(&db, 1, true, "").await.unwrap();
    sqlx::query(
        "CREATE TRIGGER reject_update BEFORE UPDATE ON dashboard_layouts_v3
         BEGIN SELECT RAISE(ABORT, 'reject layout'); END",
    )
    .execute(&db.pool)
    .await
    .unwrap();
    assert_eq!(
        save(&db, 1, true, "3", saved.0.clone(), Some(&saved.1))
            .await
            .unwrap(),
        saved
    );
    let mut changed = saved.0.clone();
    changed["theme"] = json!("light");
    changed["cards"] = json!([{"id":"tv", "type":"plex", "size":"large"}]);
    assert_eq!(
        save(&db, 1, true, "3", changed, Some(&saved.1)).await,
        Err(INTERNAL)
    );
    assert_eq!(read(&db, 1, true, "").await.unwrap(), legacy);
    assert_eq!(read(&db, 1, true, "3").await.unwrap(), saved);
    assert_eq!(
        load(&db.pool, 1, View::AdminCards, true)
            .await
            .unwrap()
            .into_view(View::AdminCards)
            .unwrap(),
        saved.0
    );
    let mut themed = legacy.0;
    themed["theme"] = json!("light");
    assert!(save(&db, 1, true, "", themed, None).await.is_ok());
    let (after, _) = read(&db, 1, true, "3").await.unwrap();
    assert_eq!(after["theme"], "light");
    assert_eq!(after["cards"], saved.0["cards"]);
}

#[test]
fn response_cache_bounds_memory_by_entries_and_bytes() {
    let mut cache = ResponseCache::default();
    for id in 0..=MAX_CACHE_ENTRIES as i64 {
        cache.insert(
            (id, View::Legacy),
            (Bytes::from_static(b"{}"), String::new()),
        );
    }
    assert_eq!(cache.entries.len(), MAX_CACHE_ENTRIES);
    assert!(!cache.entries.contains_key(&(0, View::Legacy)));

    let large = Bytes::from(vec![b' '; MAX_CACHE_BYTES / 2]);
    let user = MAX_CACHE_ENTRIES as i64 + 1;
    for view in [View::Legacy, View::MemberCards, View::AdminCards] {
        cache.insert((user, view), (large.clone(), "tag".into()));
    }
    assert_eq!(cache.entries.len(), 1);
    assert_eq!(cache.bytes, large.len() + 3);
}
