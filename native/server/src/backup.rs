use std::error::Error;
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, BufRead, BufReader, IsTerminal, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose};
use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use flate2::{Compression, bufread::GzDecoder, write::GzEncoder};
use rusqlite::{Connection, OpenFlags, backup::Backup, backup::StepResult};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tempfile::{Builder, TempDir};

const DATABASE: &str = "lumo.sqlite";
const SETTINGS: &str = "settings.json";
// Only user and operator data. Setup, discovery and the Hermes spool are runtime state.
const FILES: [&str; 4] = [
    DATABASE,
    SETTINGS,
    "attention-watchlist.json",
    "hermes-aliases.json",
];
const SIDE_FILES: [&str; 3] = ["lumo.sqlite-journal", "lumo.sqlite-wal", "lumo.sqlite-shm"];
const PENDING: &str = "restore-pending";
const MANIFEST: &str = "restore.json";
const SCRATCH: &str = ".backup-";
const LIMIT: usize = 32 * 1024 * 1024;
const JSON_LIMIT: usize = LIMIT * 3 / 2;
const WAIT: Duration = Duration::from_secs(10);
const TOO_LARGE: &str = "The data is larger than a backup can hold";
const INCOMPLETE: &str = "Not a Lumo backup, or the file is incomplete";
const DAMAGED: &str = "The backup is damaged";
const INVALID_DB: &str = "The database is damaged or has no administrator";
const ALREADY_PENDING: &str = "A restore is already waiting. Restart Lumo to finish it first";

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    created_at: String,
    files: Vec<String>,
    staged_at: String,
}

pub fn valid_settings(data: &Value) -> bool {
    data["label"].as_str().is_some_and(|label| {
        // JavaScript measures UTF-16 code units and includes BOM in trim whitespace.
        label.encode_utf16().count() <= 80
            && label.chars().any(|c| {
                !matches!(
                    c,
                    '\u{0009}'..='\u{000d}' | ' ' | '\u{00a0}' | '\u{1680}' |
                    '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' |
                    '\u{205f}' | '\u{3000}' | '\u{feff}'
                )
            })
    })
}

fn iso_time(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn parse_time(input: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(input)
        .map(|date| date.with_timezone(&Utc))
        .ok()
        .or_else(|| {
            NaiveDate::parse_from_str(input, "%Y-%m-%d")
                .ok()?
                .and_hms_opt(0, 0, 0)
                .map(|date| date.and_utc())
        })
}

fn parse(bytes: &[u8], message: &'static str) -> Result<Value> {
    serde_json::from_str(&String::from_utf8_lossy(bytes)).map_err(|_| message.into())
}

fn checksum(bytes: &[u8]) -> String {
    crate::hex::lower(Sha256::digest(bytes))
}

fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn path_exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn scratch_directory(dir: &Path) -> Result<TempDir> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_name().to_string_lossy().starts_with(SCRATCH) {
            continue;
        }
        let metadata = match fs::symlink_metadata(entry.path()) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        if metadata.modified()?.elapsed().unwrap_or_default() > Duration::from_secs(3600) {
            if metadata.is_dir() {
                match fs::remove_dir_all(entry.path()) {
                    Ok(()) => (),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                    Err(error) => return Err(error.into()),
                }
            } else {
                remove_file(&entry.path())?;
            }
        }
    }
    Ok(Builder::new()
        .prefix(SCRATCH)
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(dir)?)
}

fn private_dir(path: &Path) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(path)
}

fn private_write(path: &Path, contents: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(contents)?;
    file.sync_all()
}

fn sync_dir(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

fn check_database(path: &Path) -> Result<()> {
    let check = || -> rusqlite::Result<std::result::Result<(), &'static str>> {
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let version = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if !crate::schema::supported(version) {
            return Ok(Err(crate::schema::TOO_NEW));
        }
        let integrity: String = db.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        let sound = integrity == "ok" && !db.prepare("PRAGMA foreign_key_check")?.exists([])?;
        db.prepare("SELECT user_id, data FROM dashboards LIMIT 1")?
            .exists([])?;
        let admin = db
            .prepare("SELECT salt, password_hash FROM users WHERE role = 'admin'")?
            .exists([])?;
        Ok((sound && admin).then_some(()).ok_or(INVALID_DB))
    };
    Ok(check().unwrap_or(Err(INVALID_DB))?)
}

fn snapshot(source: &Path, copy: &Path) -> Result<()> {
    // Open without CREATE. SQLite's backup API also copies committed pages still in the WAL.
    let live = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    live.busy_timeout(WAIT)?;
    private_write(copy, &[])?;
    let mut db = Connection::open(copy)?;
    {
        let backup = Backup::new(&live, &mut db)?;
        let start = Instant::now();
        loop {
            if backup.step(-1)? == StepResult::Done {
                break;
            }
            if start.elapsed() >= WAIT {
                return Err("The database is busy".into());
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    drop(live);
    // Rebuild the copy so old sessions do not survive even in unused pages.
    db.execute_batch("DELETE FROM sessions; VACUUM")?;
    db.close().map_err(|(_, error)| error)?;
    check_database(copy)
}

fn create_backup(dir: &Path, version: &str) -> Result<Vec<u8>> {
    let source = dir.join(DATABASE);
    if !source.try_exists()? {
        return Err(format!("No Lumo database in {}", dir.display()).into());
    }
    let scratch = scratch_directory(dir)?;
    let copy = scratch.path().join(DATABASE);
    snapshot(&source, &copy)?;

    let mut files = Map::new();
    let mut remaining = LIMIT;
    for name in FILES {
        let path = if name == DATABASE {
            copy.clone()
        } else {
            dir.join(name)
        };
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    && name != SETTINGS
                    && name != DATABASE =>
            {
                continue;
            }
            Err(_) => return Err(format!("Unable to read {name}").into()),
        };
        let mut bytes = Vec::new();
        file.take(remaining as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| format!("Unable to read {name}"))?;
        remaining = remaining.checked_sub(bytes.len()).ok_or(TOO_LARGE)?;
        if name == SETTINGS && !valid_settings(&parse(&bytes, "Invalid settings.json")?) {
            return Err("Invalid settings.json".into());
        }
        files.insert(
            name.into(),
            json!({
                "sha256": checksum(&bytes),
                "data": general_purpose::STANDARD.encode(bytes),
            }),
        );
    }

    let doc = json!({
        "format": "lumo-backup",
        "formatVersion": 1,
        "createdAt": iso_time(Utc::now()),
        "version": version,
        "files": files,
    });
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    serde_json::to_writer(&mut encoder, &doc)?;
    Ok(encoder.finish()?)
}

fn decompress(input: impl Read) -> Result<Vec<u8>> {
    // Allow room for compression overhead, while bounding malformed input and expanded JSON.
    let mut input = BufReader::new(input.take((JSON_LIMIT + 1024 * 1024) as u64));
    let mut text = Vec::new();
    loop {
        GzDecoder::new(&mut input)
            .take((JSON_LIMIT - text.len()) as u64 + 1)
            .read_to_end(&mut text)
            .map_err(|_| INCOMPLETE)?;
        if text.len() > JSON_LIMIT {
            return Err(INCOMPLETE.into());
        }
        // Like Node's gunzip, join gzip members and tolerate padding after the last member.
        if matches!(input.fill_buf()?.first(), None | Some(0)) {
            return Ok(text);
        }
    }
}

fn decode_file(data: &str) -> Result<Vec<u8>> {
    // Buffer.from(..., 'base64') also accepts the URL-safe alphabet and omitted padding.
    let encoded = data
        .bytes()
        .take_while(|&b| b != b'=')
        .filter_map(|b| match b {
            b'-' => Some(b'+'),
            b'_' => Some(b'/'),
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/' => Some(b),
            _ => None,
        })
        .collect::<Vec<_>>();
    // Node ignores a dangling single sextet and any unused trailing bits.
    let length = encoded.len() - usize::from(encoded.len() % 4 == 1);
    let engine = general_purpose::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        general_purpose::NO_PAD.with_decode_allow_trailing_bits(true),
    );
    engine
        .decode(&encoded[..length])
        .map_err(|_| DAMAGED.into())
}

fn unpack(next: &Path, input: impl Read) -> Result<(String, Vec<String>)> {
    let doc = parse(&decompress(input)?, "Not a Lumo backup")?;
    if doc["format"] != "lumo-backup" {
        return Err("Not a Lumo backup".into());
    }
    if doc["formatVersion"].as_f64() != Some(1.0) {
        return Err("This backup needs a newer version of Lumo".into());
    }
    let created_at = doc["createdAt"]
        .as_str()
        .and_then(parse_time)
        .ok_or(DAMAGED)?;
    let files = doc["files"].as_object().ok_or(DAMAGED)?;
    if !files.contains_key(DATABASE) || !files.contains_key(SETTINGS) {
        return Err(DAMAGED.into());
    }
    private_dir(next)?;
    let mut remaining = LIMIT;
    for (name, file) in files {
        if !FILES.contains(&name.as_str()) {
            return Err(DAMAGED.into());
        }
        let content = decode_file(file["data"].as_str().ok_or(DAMAGED)?)?;
        remaining = remaining.checked_sub(content.len()).ok_or(TOO_LARGE)?;
        if file["sha256"] != checksum(&content) {
            return Err(DAMAGED.into());
        }
        if name != DATABASE {
            let parsed = parse(&content, DAMAGED)?;
            if name == SETTINGS && !valid_settings(&parsed) {
                return Err(DAMAGED.into());
            }
        }
        private_write(&next.join(name), &content)?;
    }
    check_database(&next.join(DATABASE))?;
    for name in SIDE_FILES {
        // SQLite can create side files while checking a database in WAL mode.
        remove_file(&next.join(name))?;
    }
    Ok((iso_time(created_at), files.keys().cloned().collect()))
}

fn require_no_pending(pending: &Path) -> Result<()> {
    if path_exists(pending)? {
        return Err(ALREADY_PENDING.into());
    }
    Ok(())
}

fn stage_restore(dir: &Path, input: impl Read) -> Result<Manifest> {
    let pending = dir.join(PENDING);
    require_no_pending(&pending)?;
    let scratch = scratch_directory(dir)?;
    let staged = scratch.path().join("staged");
    private_dir(&staged)?;
    let next = staged.join("new");
    let (created_at, files) = unpack(&next, input)?;
    let manifest = Manifest {
        created_at,
        files,
        staged_at: iso_time(Utc::now()),
    };
    let mut contents = serde_json::to_vec(&manifest)?;
    contents.push(b'\n');
    private_write(&staged.join(MANIFEST), &contents)?;
    sync_dir(&next)?;
    sync_dir(&staged)?;
    require_no_pending(&pending)?;
    // A competing publisher prevents the rename because its directory is nonempty.
    if let Err(error) = fs::rename(&staged, &pending) {
        require_no_pending(&pending)?;
        return Err(error.into());
    }
    sync_dir(dir)?;
    Ok(manifest)
}

fn move_file(source: &Path, target: &Path, from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(source, target)?;
    sync_dir(to)?;
    sync_dir(from)
}

fn finish_restore(dir: &Path) -> Result<()> {
    let pending = dir.join(PENDING);
    if !path_exists(&pending)? {
        return Ok(());
    }

    let manifest: Manifest = serde_json::from_reader(File::open(pending.join(MANIFEST))?)?;
    let has_file = |name| manifest.files.iter().any(|file| file == name);
    if !has_file(DATABASE)
        || !has_file(SETTINGS)
        || manifest
            .files
            .iter()
            .any(|name| !FILES.contains(&name.as_str()))
        || parse_time(&manifest.created_at).is_none()
        || parse_time(&manifest.staged_at).is_none()
    {
        return Err("The staged restore is damaged".into());
    }
    let timestamp: String = manifest
        .staged_at
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, 'T' | 'Z'))
        .collect();
    let previous = format!("before-restore-{timestamp}");
    let previous_path = dir.join(&previous);
    if path_exists(&previous_path)? {
        return Err("The directory for the replaced data already exists".into());
    }

    let next_dir = pending.join("new");
    // All restarts process the same order. A listed file absent from new/ was installed.
    for name in SIDE_FILES.into_iter().chain(FILES) {
        let live = dir.join(name);
        let next = next_dir.join(name);
        let replaced = pending.join(name);
        let install = has_file(name);
        if install && !path_exists(&next)? {
            if !path_exists(&live)? {
                return Err("The staged restore is damaged".into());
            }
            continue;
        }
        if path_exists(&live)? {
            if path_exists(&replaced)? {
                return Err("The staged restore already contains this replaced file".into());
            }
            move_file(&live, &replaced, dir, &pending)?;
        }
        if install {
            move_file(&next, &live, &next_dir, dir)?;
        }
    }

    match fs::remove_dir(&next_dir) {
        Ok(()) => sync_dir(&pending)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => (),
        Err(error) => return Err(error.into()),
    }
    fs::rename(&pending, previous_path)?;
    sync_dir(dir)?;
    eprintln!(
        "Restored the backup from {}. The replaced data is in {previous}.",
        manifest.created_at
    );
    Ok(())
}

pub fn apply_restore(dir: &Path) -> std::result::Result<(), String> {
    finish_restore(dir).map_err(|error| error.to_string())
}

fn run_cli(dir: &Path, command: &str, version: &str) -> Result<()> {
    match command {
        "create" => {
            let stdout = io::stdout();
            if stdout.is_terminal() {
                return Err("Redirect the output to a file. With Docker, add -T (Compose) or omit -t".into());
            }
            let bytes = create_backup(dir, version)?;
            stdout.lock().write_all(&bytes)?;
        }
        "verify" | "restore" => {
            let stdin = io::stdin();
            if stdin.is_terminal() {
                return Err("Send the backup file on standard input".into());
            }
            if command == "verify" {
                let scratch = scratch_directory(dir)?;
                let (created_at, files) = unpack(&scratch.path().join("new"), stdin.lock())?;
                println!("Valid backup from {created_at}: {}", files.join(", "));
            } else {
                let manifest = stage_restore(dir, stdin.lock())?;
                println!("Backup from {} is ready. Restart Lumo now to put it in place.", manifest.created_at);
            }
        }
        _ => return Err("Usage: lumo backup create > FILE\n       lumo backup verify < FILE\n       lumo backup restore < FILE".into()),
    }
    Ok(())
}

pub fn cli(dir: &Path, command: &str, version: &str) -> std::result::Result<(), String> {
    run_cli(dir, command, version).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn volume() -> Result<(TempDir, Connection)> {
        let volume = tempfile::tempdir()?;
        let db = Connection::open(volume.path().join(DATABASE))?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;
            CREATE TABLE users (id INTEGER PRIMARY KEY, role TEXT, salt BLOB, password_hash BLOB);
            CREATE TABLE dashboards (user_id REFERENCES users(id), data TEXT);
            CREATE TABLE sessions (token_hash BLOB);
            INSERT INTO users VALUES (1, 'admin', X'01', X'02');
            INSERT INTO dashboards VALUES (1, 'saved in WAL');
            INSERT INTO sessions VALUES (CAST('example session marker' AS BLOB));",
        )?;
        fs::write(volume.path().join(SETTINGS), r#"{"label":"Original"}"#)?;
        fs::write(
            volume.path().join("attention-watchlist.json"),
            r#"{"items":[]}"#,
        )?;
        Ok((volume, db))
    }

    fn encoded(doc: &Value) -> Result<Vec<u8>> {
        let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
        serde_json::to_writer(&mut gzip, doc)?;
        Ok(gzip.finish()?)
    }

    #[test]
    fn backup_copies_committed_wal_and_drops_sessions_only_in_the_copy() -> Result<()> {
        let (source, live) = volume()?;
        let dir = source.path();
        fs::write(dir.join("hermes-aliases.json"), b"{}")?;
        fs::write(dir.join("discovery.json"), b"{}")?;
        fs::write(dir.join("setup-code"), b"example")?;
        fs::create_dir(dir.join("attention-hermes"))?;
        assert!(dir.join(SIDE_FILES[1]).metadata()?.len() > 0);
        live.execute_batch("BEGIN IMMEDIATE; INSERT INTO dashboards VALUES (1, 'uncommitted');")?;
        let bytes = create_backup(dir, "test")?;
        assert!(live.prepare("SELECT 1 FROM sessions")?.exists([])?);
        assert!(fs::read_dir(dir)?.all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(SCRATCH)
        }));

        let target = tempfile::tempdir()?;
        let manifest = stage_restore(target.path(), bytes.as_slice())?;
        assert_eq!(manifest.files, FILES);
        assert!(
            !target.path().join(DATABASE).exists(),
            "restore only stages files"
        );
        assert!(
            stage_restore(target.path(), bytes.as_slice())
                .err()
                .unwrap()
                .to_string()
                .contains("already waiting")
        );
        finish_restore(target.path())?;
        let restored = target.path().join(DATABASE);
        assert_eq!(restored.metadata()?.permissions().mode() & 0o777, 0o600);
        assert!(
            !fs::read(&restored)?
                .windows(22)
                .any(|s| s == b"example session marker")
        );
        let db = Connection::open(restored)?;
        let dashboard: String =
            db.query_row("SELECT data FROM dashboards", [], |row| row.get(0))?;
        assert_eq!(dashboard, "saved in WAL");
        assert!(
            !db.prepare("SELECT 1 FROM dashboards WHERE data = 'uncommitted'")?
                .exists([])?
        );
        assert!(!db.prepare("SELECT 1 FROM sessions")?.exists([])?);
        Ok(())
    }

    #[test]
    fn restore_resumes_between_every_rename() -> Result<()> {
        let (source, _db) = volume()?;
        let bytes = create_backup(source.path(), "test")?;
        for interruption in 0..=11 {
            let target = tempfile::tempdir()?;
            let dir = target.path();
            let pending = dir.join(PENDING);
            let next_dir = pending.join("new");
            let all = SIDE_FILES.into_iter().chain(FILES);
            for name in all.clone() {
                fs::write(dir.join(name), name)?;
            }

            let manifest = stage_restore(dir, bytes.as_slice())?;
            let mut steps = Vec::<(PathBuf, PathBuf)>::new();
            for name in all.clone() {
                steps.push((dir.join(name), pending.join(name)));
                if manifest.files.iter().any(|file| file == name) {
                    steps.push((next_dir.join(name), dir.join(name)));
                }
            }
            assert_eq!(steps.len(), 10);
            for (from, to) in steps.iter().take(interruption) {
                fs::rename(from, to)?;
            }
            if interruption == steps.len() + 1 {
                fs::remove_dir(&next_dir)?;
            }

            finish_restore(dir)?;
            finish_restore(dir)?;
            assert!(!pending.exists());
            let previous: Vec<_> = fs::read_dir(dir)?
                .collect::<io::Result<Vec<_>>>()?
                .into_iter()
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("before-restore-")
                })
                .collect();
            assert_eq!(previous.len(), 1);
            let previous = previous[0].path();
            assert_eq!(previous.metadata()?.permissions().mode() & 0o777, 0o700);
            for name in all {
                assert_eq!(
                    fs::read(previous.join(name))?,
                    name.as_bytes(),
                    "step {interruption}"
                );
                assert_eq!(
                    dir.join(name).exists(),
                    manifest.files.iter().any(|file| file == name),
                    "step {interruption}: {name}",
                );
            }
            assert_eq!(
                fs::read_to_string(dir.join(SETTINGS))?,
                r#"{"label":"Original"}"#
            );
        }
        Ok(())
    }

    #[test]
    fn damaged_backups_leave_no_staging_or_scratch() -> Result<()> {
        let (source, _) = volume()?;
        let bytes = create_backup(source.path(), "test")?;
        let doc = parse(&decompress(bytes.as_slice())?, DAMAGED)?;
        let target = tempfile::tempdir()?;
        let dir = target.path();
        let mut bad = vec![
            vec![],
            bytes[..bytes.len() - 3].to_vec(),
            encoded(&json!({}))?,
        ];

        let mut changed = doc.clone();
        changed["formatVersion"] = json!(2);
        bad.push(encoded(&changed)?);
        let mut changed = doc.clone();
        changed["files"]["../escape"] = doc["files"][SETTINGS].clone();
        bad.push(encoded(&changed)?);
        let mut changed = doc.clone();
        changed["files"][DATABASE] = doc["files"][SETTINGS].clone();
        bad.push(encoded(&changed)?);
        let mut changed = doc.clone();
        changed["files"][SETTINGS]["sha256"] = json!("invalid");
        bad.push(encoded(&changed)?);
        let mut changed = doc.clone();
        changed["files"].as_object_mut().unwrap().remove(SETTINGS);
        bad.push(encoded(&changed)?);

        for bytes in bad {
            assert!(stage_restore(dir, bytes.as_slice()).is_err());
            assert!(fs::read_dir(dir)?.next().is_none());
        }
        Ok(())
    }

    #[test]
    fn refuses_missing_admin_and_data_over_the_limit() -> Result<()> {
        let (source, db) = volume()?;
        let dir = source.path();
        File::create(dir.join("hermes-aliases.json"))?.set_len(LIMIT as u64)?;
        assert_eq!(
            create_backup(dir, "test").unwrap_err().to_string(),
            TOO_LARGE
        );
        fs::remove_file(dir.join("hermes-aliases.json"))?;
        db.execute_batch("UPDATE users SET role = 'user'")?;
        assert_eq!(
            create_backup(dir, "test").unwrap_err().to_string(),
            INVALID_DB
        );
        Ok(())
    }

    #[test]
    fn label_length_and_whitespace_match_javascript() {
        assert!(valid_settings(&json!({"label": "🦀".repeat(40)})));
        assert!(!valid_settings(&json!({"label": "🦀".repeat(41)})));
        assert!(!valid_settings(&json!({"label": "\u{feff}\u{2028} \t"})));
        assert!(valid_settings(&json!({"label": "\u{0085}"})));
        assert!(!valid_settings(&json!({"label": 3})));
    }
}
