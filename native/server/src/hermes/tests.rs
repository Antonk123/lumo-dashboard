use std::fs;
use std::{
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, PermissionsExt, symlink},
    },
    path::PathBuf,
    time::{Duration, Instant},
};

use serde_json::json;

use super::*;

const NOW: u64 = 1_760_000_000_000;
const ID: &str = "8578ec7d-74da-4561-a5bb-f44ada4c7cdf";
const GENERATION: &str = "16fac400-2501-4c57-ba5e-e96d069171a6";
const SECOND: &str = "5578ec7d-74da-4561-a5bb-f44ada4c7cdf";
const REPLY: &str = "The fixture check is down.";

struct Fixture {
    _root: tempfile::TempDir,
    spool: PathBuf,
    journal: PathBuf,
    request: Value,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let spool = root.path().join("attention-hermes");
        let journal = root.path().join("claims");
        for dir in [&spool, &journal] {
            fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
        }
        init_journal(&journal).unwrap();
        let request = json!({
            "version": 2, "id": ID, "generation": GENERATION,
            "key": "monitor:42", "message": "  Fixture?\n\tFråga 🔧  ", "queuedAt": NOW,
        });
        let fixture = Self {
            _root: root,
            spool,
            journal,
            request,
        };
        fixture.write(
            "heartbeat.json",
            &json!({"version": 1, "at": NOW, "generation": GENERATION}),
        );
        fixture.write("request.json", &fixture.request);
        fixture
    }

    fn write(&self, name: &str, value: &Value) {
        self.write_raw(name, value.to_string().as_bytes());
    }

    fn write_raw(&self, name: &str, raw: &[u8]) {
        let mut file = OpenOptions::new()
            .write(true)
            .truncate(true)
            .create(true)
            .mode(0o600)
            .open(self.spool.join(name))
            .unwrap();
        file.write_all(raw).unwrap();
    }

    fn poll(&self, run: impl FnOnce(&str) -> Option<String>) -> Outcome {
        poll(&self.spool, &self.journal, || NOW, Protocol::Message, run)
    }

    fn result(&self) -> Option<Value> {
        read_json(&self.spool.join("result.json"), 8192, 1).unwrap()
    }
}

fn never(_: &str) -> Option<String> {
    panic!("an inference must not be started");
}

fn reply(_: &str) -> Option<String> {
    Some(REPLY.to_owned())
}

#[test]
fn exact_message_and_python_compatible_durable_fingerprint() {
    let fixture = Fixture::new();
    assert_eq!(
        fixture.poll(|prompt| {
            assert_eq!(prompt, "  Fixture?\n\tFråga 🔧  ");
            assert_eq!(fixture.poll(never), Outcome::Busy);
            assert!(fixture.result().is_none());
            let journal = fixture.journal.canonicalize().unwrap();
            let db = open_claims(&journal.join("claims.sqlite3")).unwrap();
            let claim: (String, Option<String>) = db
                .query_row(
                    "SELECT hex(snapshot), result FROM claims WHERE id = ?",
                    [ID],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(
                claim.0.to_lowercase(),
                "73f0a7651f5fb8da4bf501d73279de4c77c32f85667f739e2b9a0024b30e1ef5"
            );
            assert_eq!(claim.1, None);
            reply(prompt)
        }),
        Outcome::Completed
    );
    assert_eq!(fixture.result(), Some(receipt(ID, Some(REPLY.to_owned()))));
    assert_eq!(fixture.poll(never), Outcome::AlreadyResult);
    assert_eq!(
        fs::metadata(fixture.spool.join("result.json"))
            .unwrap()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        read_json(&fixture.spool.join("request.json"), 4096, 2).unwrap(),
        Some(fixture.request)
    );
}

#[test]
fn preexisting_and_saved_receipts_prevent_replay_across_requests() {
    let fixture = Fixture::new();
    let first = receipt(ID, Some("Saved in Python.".to_owned()));
    fixture.write("result.json", &first);
    assert_eq!(fixture.poll(never), Outcome::AlreadyResult);
    assert_eq!(fixture.poll(never), Outcome::AlreadyResult);

    let mut second = fixture.request.clone();
    second["id"] = json!(SECOND);
    fixture.write("request.json", &second);
    assert_eq!(fixture.poll(reply), Outcome::Completed);
    assert_eq!(fixture.result().unwrap()["id"], SECOND);

    fixture.write("request.json", &fixture.request);
    assert_eq!(fixture.poll(never), Outcome::Completed);
    assert_eq!(fixture.result(), Some(first));

    let mut changed = fixture.request.clone();
    changed["message"] = json!("Edited during a different request.");
    fixture.write("request.json", &changed);
    assert_eq!(fixture.poll(never), Outcome::InvalidSpool);
}

#[test]
fn closing_poll_releases_lock_even_with_an_inherited_descriptor() {
    let fixture = Fixture::new();
    let lock = lock_journal(&fixture.journal).unwrap();
    let inherited = lock.0.try_clone().unwrap();
    assert_eq!(fixture.poll(never), Outcome::Busy);
    drop(lock);
    assert_eq!(fixture.poll(reply), Outcome::Completed);
    drop(inherited);
}

#[test]
fn interrupted_claim_is_settled_and_missing_journal_is_never_replaced() {
    let fixture = Fixture::new();
    let interrupted = std::panic::catch_unwind(|| fixture.poll(|_| panic!("fixture interruption")));
    assert!(interrupted.is_err());
    assert!(fixture.result().is_none());
    assert_eq!(fixture.poll(never), Outcome::Failed);
    assert_eq!(fixture.result(), Some(receipt(ID, None)));
    assert_eq!(fixture.poll(never), Outcome::AlreadyResult);

    let target = fixture.journal.join("claims.sqlite3");
    let original = fs::read(&target).unwrap();
    assert!(init_journal(&fixture.journal).is_err());
    assert_eq!(fs::read(&target).unwrap(), original);
    fs::remove_file(fixture.spool.join("result.json")).unwrap();
    fs::remove_file(&target).unwrap();
    assert_eq!(fixture.poll(never), Outcome::IoError);
    assert!(!target.exists());
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(target)
        .unwrap();
    assert_eq!(fixture.poll(never), Outcome::IoError);
}

#[test]
fn superseded_request_never_gets_the_old_receipt() {
    let fixture = Fixture::new();
    assert_eq!(
        fixture.poll(|_| {
            let mut replacement = fixture.request.clone();
            replacement["id"] = json!(SECOND);
            fixture.write("request.json", &replacement);
            Some(REPLY.to_owned())
        }),
        Outcome::Superseded
    );
    assert!(fixture.result().is_none());
    fixture.write("request.json", &fixture.request);
    assert_eq!(fixture.poll(never), Outcome::Completed);
}

#[test]
fn heartbeat_generation_and_request_windows_gate_inference() {
    let fixture = Fixture::new();
    for heartbeat in [
        json!({"version": 1, "at": NOW - 150_000, "generation": GENERATION}),
        json!({"version": 1, "at": NOW + 30_001, "generation": GENERATION}),
        json!({"version": true, "at": NOW, "generation": GENERATION}),
        json!({"version": 1, "at": NOW, "generation": ID}),
        json!({"version": 1, "at": NOW, "generation": GENERATION, "enabled": true}),
    ] {
        fixture.write("heartbeat.json", &heartbeat);
        assert_eq!(fixture.poll(never), Outcome::Disabled);
    }
    fixture.write(
        "heartbeat.json",
        &json!({"version": 1, "at": NOW + 30_000, "generation": GENERATION}),
    );
    let mut request = fixture.request.clone();
    request["queuedAt"] = json!(NOW + 30_001);
    fixture.write("request.json", &request);
    assert_eq!(fixture.poll(never), Outcome::InvalidSpool);
    request["queuedAt"] = json!(NOW - 600_000);
    fixture.write("request.json", &request);
    assert_eq!(fixture.poll(never), Outcome::Failed);
    assert_eq!(fixture.result(), Some(receipt(ID, None)));
}

#[test]
fn malformed_messages_fields_and_json_fail_closed() {
    let fixture = Fixture::new();
    for message in [
        " \t\n\u{00a0}",
        "test\u{0}",
        "test\u{1b}",
        "test\r",
        "test\u{85}",
        "test\u{202e}",
        "test\u{2029}",
        "\u{200d}",
        "  /status",
        "Check @file:example",
        "Check\n@folder:example",
        "@url:https://example.invalid/",
        "@git:HEAD",
        "@diff",
        "@staged",
        "@diffé",
    ] {
        let mut request = fixture.request.clone();
        request["message"] = json!(message);
        fixture.write("request.json", &request);
        assert_eq!(fixture.poll(never), Outcome::InvalidSpool, "{message:?}");
    }
    for (field, invalid) in [
        ("message", Value::Null),
        ("label", json!("extra")),
        ("version", json!(2.0)),
        ("id", json!(ID.to_uppercase())),
        ("key", json!("disk:x/y")),
        ("queuedAt", json!(true)),
    ] {
        let mut request = fixture.request.clone();
        request[field] = invalid;
        fixture.write("request.json", &request);
        assert_eq!(fixture.poll(never), Outcome::InvalidSpool, "{field}");
    }
    let raw = canonical_json(&fixture.request);
    for bytes in [
        br#"{"version":2,"version":2}"#.as_slice(),
        raw.replacen(r#""message":"#, r#""message":"Shim", "\u006dessage":"#, 1)
            .as_bytes(),
        raw.replace(r#"\ud83d\udd27"#, r#"\ud800"#).as_bytes(),
        b"[",
        b"\xff",
        &[b'x'; 4097],
    ] {
        fixture.write_raw("request.json", bytes);
        assert_eq!(fixture.poll(never), Outcome::InvalidSpool);
    }

    let mut request = fixture.request.clone();
    let boundary = "🔧".repeat(150);
    request["message"] = json!(format!("{boundary}x"));
    fixture.write("request.json", &request);
    assert_eq!(fixture.poll(never), Outcome::InvalidSpool);
    request["message"] = json!(boundary);
    fixture.write("request.json", &request);
    assert_eq!(
        fixture.poll(|prompt| {
            assert_eq!(prompt, boundary);
            reply(prompt)
        }),
        Outcome::Completed
    );
}

#[test]
fn inputs_must_be_private_regular_unlinked_files() {
    let fixture = Fixture::new();
    let request = fixture.spool.join("request.json");
    fs::set_permissions(&request, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(fixture.poll(never), Outcome::InvalidSpool);
    fs::set_permissions(&request, fs::Permissions::from_mode(0o600)).unwrap();
    let outside = fixture.journal.join("synthetic.json");
    fs::hard_link(&request, &outside).unwrap();
    assert_eq!(fixture.poll(never), Outcome::InvalidSpool);
    fs::remove_file(&request).unwrap();
    symlink(outside, &request).unwrap();
    assert_eq!(fixture.poll(never), Outcome::InvalidSpool);
    fs::remove_file(&request).unwrap();

    let fifo = std::ffi::CString::new(request.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    assert_eq!(fixture.poll(never), Outcome::InvalidSpool);
    fs::remove_file(&request).unwrap();
    assert_eq!(fixture.poll(never), Outcome::Idle);

    fixture.write("request.json", &fixture.request);
    let nested = fixture.spool.join("claims");
    fs::DirBuilder::new().mode(0o700).create(&nested).unwrap();
    assert_eq!(
        poll(&fixture.spool, &nested, || NOW, Protocol::Message, never),
        Outcome::IoError
    );
    fs::set_permissions(&fixture.spool, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(fixture.poll(never), Outcome::Disabled);
}

#[test]
fn cli_provisions_once_and_disabled_poll_leaves_launcher_idle() {
    let fixture = Fixture::new();
    let root = fixture._root.path();
    let target = root.join("cli-claims");
    fs::DirBuilder::new().mode(0o700).create(&target).unwrap();
    let args = [
        "--init-journal".to_owned(),
        target.to_str().unwrap().to_owned(),
    ];
    assert_eq!(cli(&args), Ok(()));
    assert_eq!(cli(&args).unwrap_err(), "Journal provisioning refused.");

    let exe = root.join("fixture-hermes");
    shell_fixture(&exe, "touch \"$HOME/launched\"");
    let missing = root.join("missing");
    let args = [
        "--spool-dir",
        missing.to_str().unwrap(),
        "--journal-dir",
        target.to_str().unwrap(),
        "--reviewed-hermes",
        exe.to_str().unwrap(),
        "--hermes-home",
        fixture.spool.to_str().unwrap(),
        "--provider=openai-codex",
        "--model",
        "fixture-model",
    ]
    .map(str::to_owned);
    assert_eq!(cli(&args), Ok(()));
    assert!(!fixture.spool.join("launched").exists());
    assert!(cli(&args[..args.len() - 1]).is_err());
}

#[test]
fn directory_symlinks_stay_disallowed_with_a_trailing_separator() {
    let fixture = Fixture::new();
    let link = fixture._root.path().join("link");
    symlink(&fixture.spool, &link).unwrap();
    let trailing = link.join("");
    assert_eq!(
        poll(
            &trailing,
            &fixture.journal,
            || NOW,
            Protocol::Message,
            never
        ),
        Outcome::Disabled
    );
    assert!(runner::dedicated_home(&trailing, fixture._root.path()).is_none());
}

#[test]
fn receipts_filter_unsafe_text_and_allow_clock_prose() {
    const INPUT: &str = "Kontrollen misslyckades kl. 01:23.\n\nKontrollera runt 01:23:41.";
    const OUTPUT: &str =
        "Kontrollen misslyckades kl. 01 h 23 min. Kontrollera runt 01 h 23 min 41 s.";
    let fixture = Fixture::new();
    for invalid in [
        "<html>status</html>",
        "https://example.invalid/uri",
        "10.0.0.5:8080",
        "fixture.internal",
        "secret=synthetic",
        "Bearer synthetic",
        "sk-fixture",
        "x\u{1b}[31m",
        "hello\ntraceback",
        "server:443",
        "127.0.0.1:23",
        "node.example:23",
        "01:23",
        "kl. node.example:23",
        "123:45",
        "25:01",
        "01:59:60",
        "01:23::40",
        "01:23.local",
        "host-01:23",
        "x\u{0}y",
        "x\u{202e}y",
        "x\u{2028}y",
        "password: 01:23",
        "ｆｉｘｔｕｒｅ．ｉｎｖａｌｉｄ",
        "ｓｋ－ｆｉｘｔｕｒｅ",
        "x\u{e000}y",
    ] {
        assert_eq!(
            protocol::answer(&format!("Check at 01:23. {invalid}")),
            None,
            "{invalid:?}"
        );
    }
    assert!(protocol::answer(&"🔧".repeat(501)).is_none());
    assert_eq!(
        protocol::answer(&"🔧".repeat(500)).unwrap().chars().count(),
        500
    );
    for invalid in [
        json!({"version": 1, "id": ID, "state": "invented"}),
        json!({"version": 1, "id": ID, "state": "completed", "answer": null}),
        json!({"version": 1, "id": ID, "state": "completed", "answer": "https://example.invalid"}),
    ] {
        fixture.write("result.json", &invalid);
        assert_eq!(fixture.poll(never), Outcome::InvalidSpool);
    }
    fs::remove_file(fixture.spool.join("result.json")).unwrap();
    assert_eq!(fixture.poll(|_| Some(INPUT.to_owned())), Outcome::Completed);
    assert_eq!(fixture.result().unwrap()["answer"], OUTPUT);
    assert_eq!(fixture.poll(never), Outcome::AlreadyResult);
}

#[test]
fn legacy_request_requires_explicit_mode_and_only_shares_typed_facts() {
    let fixture = Fixture::new();
    let request = json!({
        "version": 1, "id": ID, "generation": GENERATION, "key": "disk:fixture",
        "label": "Synthetic label", "source": "Storage collector", "state": "warning",
        "summary": "7.2% free · warns below 15%", "at": NOW - 2_000, "queuedAt": NOW,
    });
    fixture.write("request.json", &request);
    assert_eq!(fixture.poll(never), Outcome::InvalidSpool);
    assert_eq!(
        poll(
            &fixture.spool,
            &fixture.journal,
            || NOW,
            Protocol::Legacy,
            |prompt| {
                for private in [ID, "disk:fixture", "Synthetic label", "warns below"] {
                    assert!(!prompt.contains(private));
                }
                let (_, facts) = prompt.split_once("\nObservation: ").unwrap();
                let facts = parse_json(facts.as_bytes()).unwrap();
                assert_eq!(facts["freePercent"], json!(7.2));
                assert_eq!(facts["warningPercent"], json!(15.0));
                reply(prompt)
            }
        ),
        Outcome::Completed
    );
}

#[test]
fn stream_requires_exactly_one_successful_text_result_after_init() {
    let init = "{\"type\":\"system\",\"subtype\":\"init\"}\n";
    let result = "{\"type\":\"result\",\"exit_code\":0,\"text\":\"Fixture response.\"}\n";
    for stream in [
        result.to_owned(),
        init.to_owned(),
        format!("{init}{result}{result}"),
        format!("{init}{{\"type\":\"tool_use\"}}\n{result}"),
        format!("{init}{{\"type\":\"text\",\"text\":null}}\n{result}"),
        format!("not JSON\n{init}{result}"),
        format!(
            "{}{result}",
            "{\"type\":\"system\",\"meta\":{\"k\":0,\"k\":1},\"subtype\":\"init\"}\n"
        ),
        format!(
            "{init}{}",
            result.replace("\"exit_code\":0", "\"exit_code\":0.0")
        ),
        format!(
            "{init}{}",
            result.replace("\"exit_code\":0", "\"exit_code\":1")
        ),
        format!(
            "{init}{}",
            result.replace("\"exit_code\":0", "\"exit_code\":0,\"error\":null")
        ),
        format!(
            "{init}{}",
            result.replace("\"exit_code\":0", "\"exit_code\":0,\"replay_gap\":true")
        ),
    ] {
        assert_eq!(protocol::terminal_answer(stream.as_bytes()), None);
    }
    let stream = format!("{init}\n{{\"type\":\"text\",\"text\":\"not exported\"}}\n{result}");
    assert_eq!(
        protocol::terminal_answer(stream.as_bytes()).as_deref(),
        Some("Fixture response.")
    );
}

fn shell_fixture(path: &Path, content: &str) {
    fs::write(path, format!("#!/bin/sh\nset -eu\n{content}")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn runner_invokes_only_the_configured_local_fixture_with_clean_process_state() {
    let fixture = Fixture::new();
    let exe = fixture._root.path().join("fixture-hermes");
    shell_fixture(
        &exe,
        r#"
[ "$#" = 12 ]
[ "$1" = chat ]
[ "$2" = --safe-mode ]
[ "$3" = --toolsets= ]
[ "$4" = --max-turns ]
[ "$5" = 1 ]
[ "$6" = --format ]
[ "$7" = stream-json ]
[ "$8" = --provider ]
[ "$9" = openai-codex ]
[ "${10}" = --model ]
[ "${11}" = fixture-model ]
[ "${12}" = '--query=  Fixture?
	Fråga 🔧  ' ]
[ "${HOME}" = "${HERMES_HOME}" ]
[ "$(pwd -P)" = "$HOME" ]
[ "${HERMES_TUI_GATEWAY_URL+set}${HERMES_KANBAN_TASK+set}" = "" ]
[ "$HERMES_REDACT_SECRETS" = 1 ]
[ "$PATH" = /bin:/usr/bin ]
! read -r line
printf '%s\n' '{"type":"system","subtype":"init"}' '{"type":"text","text":"not exported"}'
printf '%s\n' '{"type":"result","exit_code":0,"text":"Fixture response."}'
printf '%s\n' 'diagnostics do not escape' >&2
"#,
    );
    let runner = Runner::new(&exe, &fixture.spool, "openai-codex", "fixture-model").unwrap();
    assert_eq!(
        fixture.poll(|prompt| runner.run_with_timeout(prompt, Duration::from_secs(3))),
        Outcome::Completed
    );
    assert_eq!(fixture.result().unwrap()["answer"], "Fixture response.");

    for body in [
        "sleep 20",
        "exec 1>&-; sleep 20",
        r#"printf '%s\n' '{"type":"system","subtype":"init"}'
printf '%s\n' '{"type":"result","exit_code":0,"text":"Fixture response."}'
head -c 1000000 /dev/zero | tr '\000' '\n'"#,
    ] {
        shell_fixture(&exe, body);
        let start = Instant::now();
        assert_eq!(
            runner.run_with_timeout("synthetic", Duration::from_millis(250)),
            None
        );
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    let default = fixture._root.path().join(".hermes");
    fs::DirBuilder::new().mode(0o700).create(&default).unwrap();
    assert!(runner::dedicated_home(&default, fixture._root.path()).is_none());
    let owner = fixture._root.path().canonicalize().unwrap();
    assert!(runner::dedicated_home(&owner, &owner).is_none());
}
