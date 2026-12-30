//! One poll of the operator-owned Hermes spool. The web server does not call this module.

mod protocol;
mod runner;

#[cfg(test)]
mod tests;

use std::{
    fs::{File, Metadata, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use fs2::FileExt;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::Value;
use sha2::{Digest, Sha256};

use protocol::{Protocol, Request, canonical_json, generation, parse_json, receipt, valid_receipt};
use runner::Runner;

const CLAIMS_SCHEMA: &str =
    "CREATE TABLE claims (id TEXT PRIMARY KEY NOT NULL, snapshot BLOB NOT NULL, result TEXT)";
const HELP: &str = "Poll one manual Lumo question. Never publishes a heartbeat.\n\
    Usage: lumo hermes --init-journal /absolute/private/claims\n\
    \x20      lumo hermes --spool-dir PATH --journal-dir PATH --reviewed-hermes PATH \\\n\
    \x20                  --hermes-home PATH --provider {openai-codex,nous} --model MODEL";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Outcome {
    Disabled,
    Idle,
    Busy,
    AlreadyResult,
    Completed,
    Failed,
    Superseded,
    InvalidSpool,
    IoError,
}

impl Outcome {
    fn code(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Idle => "idle",
            Self::Busy => "busy",
            Self::AlreadyResult => "already-result",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Superseded => "superseded",
            Self::InvalidSpool => "invalid-spool",
            Self::IoError => "io-error",
        }
    }
}

impl From<io::Error> for Outcome {
    fn from(_: io::Error) -> Self {
        Self::IoError
    }
}

impl From<rusqlite::Error> for Outcome {
    fn from(_: rusqlite::Error) -> Self {
        Self::IoError
    }
}

fn owned_by_operator(st: &Metadata) -> bool {
    st.uid() == unsafe { libc::geteuid() }
}

fn local_path(path: &Path) -> PathBuf {
    // Drop trailing separators and "/." before checking the final component.
    path.components().collect()
}

fn private_dir(path: &Path) -> Result<PathBuf, Outcome> {
    let path = local_path(path);
    let st = path.symlink_metadata()?;
    if st.is_dir() && owned_by_operator(&st) && st.mode() & 0o7777 == 0o700 {
        Ok(path.canonicalize()?)
    } else {
        Err(Outcome::IoError)
    }
}

fn private_regular(st: &Metadata) -> bool {
    st.is_file() && owned_by_operator(st) && st.nlink() == 1
}

fn read_json(path: &Path, limit: u64, version: u64) -> Result<Option<Value>, Outcome> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Err(Outcome::InvalidSpool),
        Err(e) => return Err(e.into()),
    };
    let st = file.metadata()?;
    if !private_regular(&st) || st.mode() & 0o077 != 0 || st.len() > limit {
        return Err(Outcome::InvalidSpool);
    }
    let mut raw = Vec::new();
    file.take(limit + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 != st.len() {
        return Err(Outcome::InvalidSpool);
    }
    let value = parse_json(&raw).ok_or(Outcome::InvalidSpool)?;
    if value["version"].as_u64() == Some(version) {
        Ok(Some(value))
    } else {
        Err(Outcome::InvalidSpool)
    }
}

fn sync_dir(path: &Path) -> io::Result<()> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)?
        .sync_all()
}

fn publish(spool: &Path, result: &Value) -> Result<(), Outcome> {
    let mut temporary = tempfile::Builder::new()
        .prefix(".result-")
        .tempfile_in(spool)?;
    writeln!(temporary, "{}", canonical_json(result))?;
    temporary.as_file().sync_all()?;
    temporary
        .persist(spool.join("result.json"))
        .map_err(|e| e.error)?;
    sync_dir(spool)?;
    Ok(())
}

fn open_claims(target: &Path) -> Result<Connection, Outcome> {
    let st = target.symlink_metadata()?;
    if !private_regular(&st) || st.mode() & 0o7777 != 0o600 {
        return Err(Outcome::IoError);
    }
    let db = Connection::open_with_flags(
        target,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    db.pragma_update(None, "synchronous", "FULL")?;
    Ok(db)
}

fn init_journal(path: &Path) -> Result<(), Outcome> {
    if !path.is_absolute() {
        return Err(Outcome::IoError);
    }
    let path = private_dir(path)?;
    let target = path.join("claims.sqlite3");
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&target)?;

    {
        let mut db = open_claims(&target)?;
        let tx = db.transaction()?;
        tx.execute(CLAIMS_SCHEMA, [])?;
        tx.pragma_update(None, "user_version", 1)?;
        tx.commit()?;
    }
    sync_dir(&path)?;
    Ok(())
}

struct PollLock(File);

impl Drop for PollLock {
    fn drop(&mut self) {
        // A child created by a concurrent fork can still hold an inherited
        // descriptor until exec. Release the flock before closing our copy.
        let _ = FileExt::unlock(&self.0);
    }
}

fn lock_journal(path: &Path) -> Result<PollLock, Outcome> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path.join("poll.lock"))?;
    let st = lock.metadata()?;
    if !private_regular(&st) || st.mode() & 0o7777 != 0o600 {
        return Err(Outcome::IoError);
    }
    match FileExt::try_lock_exclusive(&lock) {
        Ok(()) => Ok(PollLock(lock)),
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Err(Outcome::Busy),
        Err(e) => Err(e.into()),
    }
}

fn poll(
    spool: &Path,
    journal: &Path,
    now: impl FnOnce() -> u64,
    protocol: Protocol,
    run: impl FnOnce(&str) -> Option<String>,
) -> Outcome {
    let outcome = (|| {
        let spool = private_dir(spool).map_err(|_| Outcome::Disabled)?;
        let heartbeat = read_json(&spool.join("heartbeat.json"), 256, 1)
            .map_err(|_| Outcome::Disabled)?
            .ok_or(Outcome::Disabled)?;
        let now = now();
        let generation = generation(&heartbeat, now).ok_or(Outcome::Disabled)?;

        let journal = private_dir(journal)?;
        if journal.starts_with(&spool) || spool.starts_with(&journal) {
            return Err(Outcome::IoError);
        }
        let _lock = lock_journal(&journal)?;
        let db = open_claims(&journal.join("claims.sqlite3"))?;
        let version: u64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        let schema: String = db.query_row(
            "SELECT sql FROM sqlite_master WHERE name='claims'",
            [],
            |row| row.get(0),
        )?;
        if version != 1 || schema != CLAIMS_SCHEMA {
            return Err(Outcome::IoError);
        }

        let request_path = spool.join("request.json");
        let Some(request) = read_json(&request_path, 4096, protocol.version())? else {
            return Ok(Outcome::Idle);
        };
        let request = protocol.request(&request).ok_or(Outcome::InvalidSpool)?;
        if request.generation != generation {
            return Ok(Outcome::Disabled);
        }
        if request.queued_at > now.saturating_add(30_000) {
            return Err(Outcome::InvalidSpool);
        }
        let expired = now.saturating_sub(request.queued_at) >= 600_000;

        consume_claim(&db, &spool, request, protocol, expired, run)
    })();
    outcome.unwrap_or_else(|outcome| outcome)
}

fn consume_claim(
    db: &Connection,
    spool: &Path,
    request: Request<'_>,
    protocol: Protocol,
    expired: bool,
    run: impl FnOnce(&str) -> Option<String>,
) -> Result<Outcome, Outcome> {
    let previous = read_json(&spool.join("result.json"), 8192, 1)?;
    let fingerprint = Sha256::digest(canonical_json(request.value).as_bytes());
    let fingerprint: &[u8] = fingerprint.as_ref();
    let row: Option<(Vec<u8>, Option<String>)> = db
        .query_row(
            "SELECT snapshot, result FROM claims WHERE id = ?",
            [request.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if row.as_ref().is_some_and(|(saved, _)| saved != fingerprint) {
        return Err(Outcome::InvalidSpool);
    }
    let saved = row
        .as_ref()
        .and_then(|(_, result)| result.as_deref())
        .map(|saved| {
            parse_json(saved.as_bytes())
                .filter(|value| valid_receipt(value) && value["id"] == request.id)
                .ok_or(Outcome::IoError)
        })
        .transpose()?;
    if let Some(previous) = &previous {
        if !valid_receipt(previous) {
            return Err(Outcome::InvalidSpool);
        }
        if previous["id"] == request.id {
            if row.is_none() {
                db.execute(
                    "INSERT INTO claims (id, snapshot, result) VALUES (?, ?, ?)",
                    params![request.id, fingerprint, canonical_json(previous)],
                )?;
                return Ok(Outcome::AlreadyResult);
            }
            if saved.as_ref() == Some(previous) {
                return Ok(Outcome::AlreadyResult);
            }
        }
    }

    // Each statement autocommits under synchronous=FULL. Inference is allowed only
    // after a new claim is committed. A previous incomplete claim is terminal.
    let result = if row.is_none() {
        db.execute(
            "INSERT INTO claims (id, snapshot) VALUES (?, ?)",
            params![request.id, fingerprint],
        )?;
        let answer = if expired {
            None
        } else {
            run(&request.prompt())
        };
        receipt(request.id, answer.as_deref().and_then(protocol::answer))
    } else {
        saved.unwrap_or_else(|| receipt(request.id, None))
    };
    db.execute(
        "UPDATE claims SET result = ? WHERE id = ?",
        params![canonical_json(&result), request.id],
    )?;
    if read_json(&spool.join("request.json"), 4096, protocol.version())?.as_ref()
        != Some(request.value)
    {
        return Ok(Outcome::Superseded);
    }
    publish(spool, &result)?;
    Ok(if result["state"] == "completed" {
        Outcome::Completed
    } else {
        Outcome::Failed
    })
}

const OPTIONS: [&str; 6] = [
    "--spool-dir",
    "--journal-dir",
    "--reviewed-hermes",
    "--hermes-home",
    "--provider",
    "--model",
];

fn options(args: &[String]) -> Result<[&str; OPTIONS.len()], String> {
    let mut remaining = args.iter();
    let mut values = [None; OPTIONS.len()];
    let invalid = || format!("Invalid Hermes arguments.\n{HELP}");
    while let Some(arg) = remaining.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(flag, value)| (flag, Some(value)));
        let index = OPTIONS
            .iter()
            .position(|option| *option == flag)
            .or_else(|| {
                let mut matches = OPTIONS
                    .iter()
                    .enumerate()
                    .filter(|(_, option)| flag.starts_with("--") && option.starts_with(flag));
                let (index, _) = matches.next()?;
                matches.next().is_none().then_some(index)
            })
            .ok_or_else(invalid)?;
        let value = inline
            .or_else(|| {
                remaining
                    .next()
                    .map(String::as_str)
                    .filter(|value| !value.starts_with('-'))
            })
            .ok_or_else(invalid)?;
        if OPTIONS[index] == "--provider" && !matches!(value, "openai-codex" | "nous") {
            return Err(invalid());
        }
        values[index] = Some(value);
    }
    if let [
        Some(spool),
        Some(journal),
        Some(executable),
        Some(home),
        Some(provider),
        Some(model),
    ] = values
    {
        Ok([spool, journal, executable, home, provider, model])
    } else {
        Err(invalid())
    }
}

/// `args` begins after the explicit `hermes` subcommand. Map errors to process exit 2.
pub fn cli(args: &[String]) -> Result<(), String> {
    if let [flag, path] = args
        && flag == "--init-journal"
    {
        return init_journal(Path::new(path)).map_err(|_| "Journal provisioning refused.".into());
    }
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "-h" | "--help"))
    {
        println!("{HELP}");
        return Ok(());
    }

    let [spool, journal, executable, home, provider, model] = options(args)?;
    let runner = Runner::new(Path::new(executable), Path::new(home), provider, model)
        .ok_or_else(|| "Invalid operator Hermes configuration.".to_owned())?;
    let outcome = poll(
        Path::new(spool),
        Path::new(journal),
        crate::now_ms,
        Protocol::Message,
        |prompt| runner.run(prompt),
    );
    println!("{}", outcome.code());
    if matches!(outcome, Outcome::InvalidSpool | Outcome::IoError) {
        return Err(outcome.code().into());
    }
    Ok(())
}
