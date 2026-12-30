use std::cell::Cell;
use std::fs::DirBuilder;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};

use tempfile::tempdir;

use super::*;

const TEST_KEY: [u8; 32] = [85; 32];
const GENERATION: &str = "01234567-89ab-4cde-8f01-23456789abcd";
const LEGACY_ID: &str = "abcdef01-2345-4678-9abc-def012345678";

fn write_private(dir: &Path, name: &str, value: &Value) {
    assert!(write_json(dir, name, value, || true).unwrap());
}

fn get(dir: &Path) -> (Value, String) {
    let (status, data, tag) =
        handle(dir, "get", &Value::Null, None, &json!([]), &TEST_KEY).unwrap();
    assert_eq!(status, 200);
    (data, tag.unwrap())
}

fn save(dir: &Path, keys: Value) -> (Value, String) {
    let (_, tag) = get(dir);
    let (status, data, tag) = handle(
        dir,
        "put",
        &json!({"selected": keys}),
        Some(&tag),
        &json!([]),
        &TEST_KEY,
    )
    .unwrap();
    assert_eq!(status, 200);
    (data, tag.unwrap())
}

fn monitor(id: &str, group: bool, observed: u64) -> Value {
    let period = json!({"up": 0, "down": 1, "bars": "d".repeat(24)});
    json!({
        "id": id, "name": "Private Display", "state": "down",
        "day": period, "week": period, "group": group,
        "observedAt": observed, "diagnostic": {"kind": "http_status", "status": 503},
        "modelAlias": "Garden Lights",
    })
}

fn feed(dir: &Path, at: u64, monitors: Value, inventory: Value) {
    write_private(
        dir,
        "discovery.json",
        &json!({
            "version": 1, "at": at, "monitors": monitors, "monitorInventory": inventory,
            "disks": [{"id": "test-volume", "name": "test-volume", "free": 14999, "total": 100000}],
            "stats": {"backupOk": 0, "backupFailed": 1},
            "apps": [{"name": "Uptime Kuma", "url": "https://monitor.example.test/", "source": "Manual"}],
        }),
    );
}

fn ready_worker(dir: &Path, at: u64) {
    let spool_dir = dir.join(SPOOL);
    DirBuilder::new().mode(0o700).create(&spool_dir).unwrap();
    write_private(
        &spool_dir,
        "heartbeat.json",
        &json!({
            "version": 1, "generation": GENERATION, "at": at,
        }),
    );
}

fn compose(check: &Value, message: &str) -> Value {
    json!({
        "key": check["key"], "message": message,
        "context": check["shareContext"], "contextTag": check["contextTag"],
    })
}

#[test]
fn tags_match_node_and_bind_the_exact_preview_and_key() {
    assert_eq!(
        watch_tag(&["monitor:m1", "backup"]),
        "\"00fa7145d6628d8e8e0bc8df731a7c136e3ed2dd45ea5b393d90797907f4d7d6\""
    );
    let context = "Alert: Kuma monitor\nState: Down";
    let tag = context_tag(&TEST_KEY, "monitor:m1", context);
    assert_eq!(tag, "XY77Vllr1rXPwGYAyniORoeESVoT112lh7a4KrFqYes");
    let tag = json!(tag);
    assert!(matches_tag(&tag, &TEST_KEY, "monitor:m1", context));
    assert!(!matches_tag(&tag, &[0; 32], "monitor:m1", context));
    assert!(!matches_tag(&tag, &TEST_KEY, "monitor:m2", context));
    assert!(!matches_tag(
        &tag,
        &TEST_KEY,
        "monitor:m1",
        "Alert: Kuma monitor\nState: Up"
    ));
}

#[test]
fn watchlist_uses_only_complete_fresh_inventory_and_preserves_a_retained_group() {
    let fixture = tempdir().unwrap();
    let dir = fixture.path();
    let now = now_ms();
    feed(
        dir,
        now,
        json!([monitor("m1", false, now), monitor("group", false, now)]),
        Value::Null,
    );
    let keys = json!(["backup", "disk:test-volume", "monitor:m1", "monitor:group"]);
    let (_, saved_tag) = save(dir, keys.clone());
    assert_eq!(
        fs::metadata(dir.join(WATCHLIST))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let group = monitor("group", true, now);
    let complete = json!({"complete": true, "ids": ["group"]});
    for (at, inventory) in [
        (now, json!({"complete": false, "ids": ["group"]})),
        (now, json!({"complete": true, "ids": ["group", "group"]})),
        (now - 300_001, complete.clone()),
    ] {
        feed(dir, at, json!([group]), inventory);
        assert_eq!(get(dir).0["selected"], keys);
    }
    feed(dir, now, json!([group]), complete);
    let (view, new_tag) = get(dir);
    assert_ne!(saved_tag, new_tag);
    assert_eq!(
        view["selected"],
        json!(["backup", "disk:test-volume", "monitor:group"])
    );
    assert_eq!(
        view["available"][2],
        json!({
            "key": "monitor:group", "label": "Private Display", "source": "Uptime Kuma", "retainOnly": true,
        })
    );
    assert_eq!(view["checks"][2]["state"], "unknown");
    assert_eq!(view["checks"][2]["at"], Value::Null);
    assert_eq!(
        handle(
            dir,
            "put",
            &json!({"selected": keys}),
            Some(&saved_tag),
            &json!([]),
            &TEST_KEY
        )
        .unwrap_err()
        .0,
        412
    );
    save(dir, json!([]));
    let (_, tag) = get(dir);
    assert_eq!(
        handle(
            dir,
            "put",
            &json!({"selected": ["monitor:group"]}),
            Some(&tag),
            &json!([]),
            &TEST_KEY,
        )
        .unwrap_err(),
        (400, "Select checks from the current catalogue.")
    );
}

#[test]
fn watchlist_rejects_missing_versions_duplicates_and_more_than_24_keys() {
    let fixture = tempdir().unwrap();
    let dir = fixture.path();
    let now = now_ms();
    let monitors: Vec<_> = (0..25)
        .map(|i| monitor(&format!("m{i}"), false, now))
        .collect();
    feed(dir, now, json!(monitors), Value::Null);
    let put = |selected: Value, tag| {
        handle(
            dir,
            "put",
            &json!({"selected": selected}),
            tag,
            &json!([]),
            &TEST_KEY,
        )
    };
    let (_, tag) = get(dir);
    assert_eq!(put(json!(["backup"]), None).unwrap_err().0, 428);
    assert_eq!(
        put(json!(["backup", "backup"]), Some(&tag)),
        Err(INVALID_WATCHLIST)
    );
    let keys: Vec<_> = (0..25).map(|i| format!("monitor:m{i}")).collect();
    assert_eq!(
        put(json!(keys), Some(&tag)),
        Err((
            400,
            "Select up to 24 checks. Deselect a check to add another."
        ))
    );
    let (status, view, _) = put(json!(keys[..24]), Some(&tag)).unwrap();
    assert_eq!(status, 200);
    assert_eq!(view["selected"], json!(keys[..24]));
    assert_eq!(view["maxChecks"], 24);
}

#[test]
fn catalogue_respects_aliases_diagnostics_and_first_matching_storage_card() {
    let fixture = tempdir().unwrap();
    let dir = fixture.path();
    let now = now_ms();
    write_private(
        dir,
        "hermes-aliases.json",
        &json!({
            "version": 1, "monitors": ["Garden Lights"], "volumes": ["test-volume"],
        }),
    );
    feed(dir, now, json!([monitor("m1", false, now)]), Value::Null);
    let (view, tag) = save(dir, json!(["disk:test-volume", "backup", "monitor:m1"]));
    let monitor = &view["checks"][0];
    assert_eq!(monitor["state"], "down");
    assert_eq!(monitor["url"], "https://monitor.example.test/");
    assert_eq!(
        monitor["diagnostic"],
        json!({"kind": "http_status", "status": 503})
    );
    let preview = monitor["shareContext"].as_str().unwrap();
    assert!(preview.starts_with(
        "Alert: Garden Lights\nSource: Uptime Kuma\nState: Down\nError: HTTP 503\nObserved at: "
    ));
    assert!(!preview.contains("Private Display"));
    assert_eq!(view["checks"][1]["summary"], "<15% free · warns below 15%");
    assert_eq!(
        view["checks"][2]["summary"],
        "1 backup job failed in the last 24h"
    );
    let cards = json!([
        {"type": "storage", "drives": [{"id": "test-volume"}], "threshold": 10},
        {"type": "storage", "drives": [{"id": "test-volume"}], "threshold": 20},
    ]);
    fs::set_permissions(
        dir.join("hermes-aliases.json"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    let (_, updated, same_tag) = handle(dir, "get", &Value::Null, None, &cards, &TEST_KEY).unwrap();
    assert_eq!(same_tag, Some(tag));
    assert!(
        updated["checks"][0]["shareContext"]
            .as_str()
            .unwrap()
            .starts_with("Alert: Kuma monitor\n")
    );
    let disk = &updated["checks"][2];
    assert_eq!(disk["state"], "ok");
    assert_eq!(disk["summary"], "15% free · warns below 10%");
    assert!(
        disk["shareContext"]
            .as_str()
            .unwrap()
            .starts_with("Alert: Storage volume\n")
    );
}

#[test]
fn storage_rounding_matches_javascript_and_respects_the_unrounded_limit() {
    for (free, total, low, display) in [
        (0.0, 100_000.0, true, "0%"),
        (1.0, 100_000.0, true, "<0.01%"),
        (14_960.0, 100_000.0, true, "14.96%"),
        (14_999.0, 100_000.0, true, "<15%"),
        (15_000.0, 100_000.0, false, "15%"),
        (1.0, 800.0, true, "0.13%"),
        (107.0, 4000.0, true, "2.67%"),
    ] {
        let (percent, actual_low, actual_display) = checks::storage_space(free, total, 15.0);
        assert_eq!(percent, 100.0 * free / total);
        assert_eq!(actual_low, low);
        assert_eq!(actual_display, display);
    }
}

#[test]
fn saved_and_spool_files_must_be_private_and_unlinked() {
    let fixture = tempdir().unwrap();
    let dir = fixture.path();
    save(dir, json!([]));
    fs::hard_link(dir.join(WATCHLIST), dir.join("copy.json")).unwrap();
    assert_eq!(
        handle(dir, "get", &Value::Null, None, &json!([]), &TEST_KEY),
        Err(UNREADABLE_WATCHLIST)
    );

    let target = dir.join("other");
    DirBuilder::new().mode(0o700).create(&target).unwrap();
    write_private(
        &target,
        "heartbeat.json",
        &json!({"version": 1, "generation": GENERATION, "at": now_ms()}),
    );
    symlink(target, dir.join(SPOOL)).unwrap();
    assert!(spool(dir, now_ms()).generation.is_none());
}

#[test]
fn hermes_validates_framed_utf8_and_publishes_one_private_request() {
    let fixture = tempdir().unwrap();
    let dir = fixture.path();
    let now = now_ms();
    feed(dir, now, json!([monitor("m1", false, now)]), Value::Null);
    let (view, _) = save(dir, json!(["monitor:m1"]));
    let check = &view["checks"][0];
    let mut body = compose(check, "Question?");
    let submit = |body: &Value| hermes(dir, body, &json!([]), &TEST_KEY, || now);
    assert_eq!(submit(&body), Err(NOT_CONNECTED));
    ready_worker(dir, now);
    for invalid in [
        "\u{feff} \u{200d}",
        "check\u{85}",
        "check\u{202e}",
        "check\r",
        " \t/status",
        "@file:example",
        "@folder:example",
        "@git:HEAD",
        "@url:https://example.invalid/",
        "@diff",
        "@stagedé",
    ] {
        body["message"] = json!(invalid);
        assert_eq!(submit(&body).unwrap_err().0, 400, "{invalid:?}");
    }
    assert!(valid_message("a\u{200c}\u{200d}b\t\n@different"));
    body["message"] = json!("What now?");
    body["other"] = json!(true);
    assert_eq!(submit(&body), Err((400, "Unexpected question fields.")));
    body.as_object_mut().unwrap().remove("other");
    body["contextTag"] = json!("x".repeat(43));
    assert_eq!(submit(&body), Err(CONTEXT_CHANGED));
    body["contextTag"] = check["contextTag"].clone();
    let context = check["shareContext"].as_str().unwrap();
    let prefix = format!("{context}\n\nQuestion:\n");
    let remaining = 600 - prefix.len();
    let message = "🔧".repeat(remaining / 4) + &"\"".repeat(remaining % 4);
    body["message"] = json!(format!("{message}x"));
    assert_eq!(submit(&body).unwrap_err().0, 400);

    let spool_dir = dir.join(SPOOL);
    let request = spool_dir.join("request.json");
    assert!(!request.exists());
    body["message"] = json!(message);
    let (status, accepted, tag) = submit(&body).unwrap();
    assert_eq!(status, 202);
    assert!(tag.is_none());
    assert_eq!(submit(&body).unwrap_err().0, 409);
    let job = &accepted["job"];
    let event = read_json(&request, 4096).unwrap().unwrap();
    assert_eq!(
        event,
        json!({
            "version": 2, "id": job["id"], "generation": GENERATION, "key": "monitor:m1",
            "message": format!("{prefix}{message}"), "queuedAt": now,
        })
    );
    assert_eq!(fs::metadata(request).unwrap().mode() & 0o777, 0o600);
    write_private(
        &spool_dir,
        "result.json",
        &json!({
            "version": 1, "id": LEGACY_ID, "state": "completed", "answer": "Different job.",
        }),
    );
    assert_eq!(get(dir).0["job"]["state"], "queued");
    for (answer, state) in [
        ("🔧".repeat(500), "completed"),
        ("🔧".repeat(501), "queued"),
        ("line one\nline two".into(), "queued"),
    ] {
        write_private(
            &spool_dir,
            "result.json",
            &json!({
                "version": 1, "id": job["id"], "state": "completed", "answer": answer,
            }),
        );
        assert_eq!(get(dir).0["job"]["state"], state);
    }
    write_private(
        &spool_dir,
        "result.json",
        &json!({
            "version": 1, "id": job["id"], "state": "completed", "answer": "Check the status.",
        }),
    );
    assert_eq!(submit(&body).unwrap_err().0, 429);
    assert_eq!(
        hermes(dir, &body, &json!([]), &TEST_KEY, || now + 30_000)
            .unwrap()
            .0,
        202
    );
}

#[test]
fn spool_reads_legacy_results_and_applies_expiry_and_heartbeat_boundaries() {
    let fixture = tempdir().unwrap();
    let dir = fixture.path();
    let now = now_ms();
    ready_worker(dir, now);
    let spool_dir = dir.join(SPOOL);
    let event = json!({
        "version": 1, "id": LEGACY_ID, "generation": GENERATION, "queuedAt": now,
        "key": "backup", "label": "Backup jobs",
    });
    write_private(&spool_dir, "request.json", &event);
    assert_eq!(
        spool(dir, now - 30_000).generation.as_deref(),
        Some(GENERATION)
    );
    assert!(spool(dir, now - 30_001).generation.is_none());
    assert!(spool(dir, now + 149_999).generation.is_some());
    assert!(spool(dir, now + 150_000).generation.is_none());
    assert_eq!(
        spool(dir, now + RUN_EXPIRY - 1).job.unwrap()["state"],
        "queued"
    );
    assert_eq!(spool(dir, now + RUN_EXPIRY).job.unwrap()["state"], "failed");
    write_private(
        &spool_dir,
        "result.json",
        &json!({
            "version": 1, "id": LEGACY_ID, "state": "completed", "answer": "Stored result.",
        }),
    );
    assert_eq!(
        spool(dir, now).job.unwrap(),
        json!({
            "id": LEGACY_ID, "key": "backup", "state": "completed", "answer": "Stored result.",
        })
    );

    let mut malformed = event;
    malformed["version"] = json!(2);
    malformed["message"] = json!("Unexpected seventh field.");
    write_private(&spool_dir, "request.json", &malformed);
    let worker = spool(dir, now);
    assert!(worker.generation.is_none());
    assert!(worker.job.is_none());
}

#[test]
fn hermes_rechecks_snapshot_and_observation_age_at_300000_and_300001_ms() {
    for expire_snapshot in [true, false] {
        let fixture = tempdir().unwrap();
        let dir = fixture.path();
        let observed_at = now_ms() - 10_000;
        let snapshot_at = if expire_snapshot {
            observed_at
        } else {
            observed_at + 1_000
        };
        let before = observed_at + 300_000;
        let after = before + 1;
        feed(
            dir,
            snapshot_at,
            json!([monitor("m1", false, observed_at)]),
            Value::Null,
        );
        let (view, _) = save(dir, json!(["monitor:m1"]));
        ready_worker(dir, before);
        let body = compose(&view["checks"][0], "What now?");
        let calls = Cell::new(0);
        let crossed_boundary = || {
            let count = calls.get();
            calls.set(count + 1);
            if count == 0 { before } else { after }
        };
        assert_eq!(
            hermes(dir, &body, &json!([]), &TEST_KEY, crossed_boundary),
            Err(CONTEXT_CHANGED)
        );
        assert_eq!(calls.get(), 2);
        let spool_dir = dir.join(SPOOL);
        assert_eq!(fs::read_dir(&spool_dir).unwrap().count(), 1);
        assert_eq!(
            hermes(dir, &body, &json!([]), &TEST_KEY, || after),
            Err(CONTEXT_CHANGED)
        );
        assert_eq!(
            hermes(dir, &body, &json!([]), &TEST_KEY, || before)
                .unwrap()
                .0,
            202
        );
    }
}

#[test]
fn hermes_rejects_replaced_discovery_file_after_staging_even_with_identical_bytes() {
    let fixture = tempdir().unwrap();
    let dir = fixture.path();
    let now = now_ms();
    feed(dir, now, json!([monitor("m1", false, now)]), Value::Null);
    let (view, _) = save(dir, json!(["monitor:m1"]));
    ready_worker(dir, now);
    let original = dir.join("discovery.json");
    let replacement = dir.join("replacement.json");
    fs::copy(&original, &replacement).unwrap();

    let spool_dir = dir.join(SPOOL);
    let body = compose(&view["checks"][0], "What now?");
    let admission_read = Cell::new(false);
    let replace_at_publish = || {
        if admission_read.replace(true) {
            assert_eq!(fs::read_dir(&spool_dir).unwrap().count(), 2);
            fs::rename(&replacement, &original).unwrap();
        }
        now
    };
    assert_eq!(
        hermes(dir, &body, &json!([]), &TEST_KEY, replace_at_publish),
        Err(CONTEXT_CHANGED)
    );
    assert_eq!(fs::read_dir(&spool_dir).unwrap().count(), 1);
    assert_eq!(
        hermes(dir, &body, &json!([]), &TEST_KEY, || now).unwrap().0,
        202
    );
}
