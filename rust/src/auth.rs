use crate::{
    now_ms,
    server::{Failure, INTERNAL},
};
use axum::http::{HeaderMap, StatusCode, header::COOKIE};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::{RngCore, rngs::OsRng};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    sync::{Mutex, MutexGuard},
    time::Duration,
};
use subtle::ConstantTimeEq;

pub const LIFETIME: u64 = 12 * 60 * 60;
const COOKIE_NAME: &str = "lumo_session";
const INVALID_CREDENTIALS: Failure =
    Failure(StatusCode::BAD_REQUEST, "Invalid username or password.");
const SETUP_COMPLETE: Failure = Failure(StatusCode::CONFLICT, "Setup already complete.");
pub const ADMIN_REQUIRED: Failure = Failure(StatusCode::FORBIDDEN, "Admin required.");

pub struct Auth {
    db: Mutex<Connection>,
}

#[derive(Serialize)]
pub struct User {
    #[serde(skip)]
    pub id: i64,
    username: String,
    role: String,
}

impl User {
    pub fn admin(&self) -> bool {
        self.role == "admin"
    }

    pub fn require_admin(&self) -> Result<(), Failure> {
        self.admin().then_some(()).ok_or(ADMIN_REQUIRED)
    }
}

fn user(row: &rusqlite::Row<'_>) -> rusqlite::Result<User> {
    Ok(User {
        id: row.get(0)?,
        username: row.get(1)?,
        role: row.get(2)?,
    })
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

fn token() -> String {
    URL_SAFE_NO_PAD.encode(random::<32>())
}

fn digest(value: &str) -> [u8; 32] {
    Sha256::digest(value.as_bytes()).into()
}

fn is_token(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
}

fn password_hash(password: &str, salt: &[u8]) -> Result<[u8; 64], Failure> {
    // Match Node crypto.scrypt's N=32768, r=8, p=3 and key length.
    let params = scrypt::Params::new(15, 8, 3, 64).map_err(|_| INTERNAL)?;
    let mut key = [0; 64];
    scrypt::scrypt(password.as_bytes(), salt, &params, &mut key).map_err(|_| INTERNAL)?;
    Ok(key)
}

fn credentials(body: &Value) -> Result<(&str, &str), Failure> {
    body["username"]
        .as_str()
        .zip(body["password"].as_str())
        .filter(|(username, password)| {
            (3..=32).contains(&username.len())
                && username
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
                && (12..=128).contains(&password.chars().count())
        })
        .ok_or(INVALID_CREDENTIALS)
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn setup_code(path: &Path) -> io::Result<()> {
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(mut file) => writeln!(file, "{}", token()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        }
        Err(error) => Err(error),
    }
}

fn needs_setup(db: &Connection) -> rusqlite::Result<bool> {
    Ok(!db
        .prepare_cached("SELECT 1 FROM users LIMIT 1")?
        .exists([])?)
}

fn insert_user(
    db: &Connection,
    username: &str,
    role: &str,
    salt: &[u8],
    hash: &[u8],
) -> rusqlite::Result<Option<User>> {
    db.prepare_cached(
        "INSERT INTO users (username, role, salt, password_hash) VALUES (?, ?, ?, ?)
         ON CONFLICT DO NOTHING RETURNING id, username, role",
    )?
    .query_row(params![username, role, salt, hash], user)
    .optional()
}

pub fn cookie_token(headers: &HeaderMap) -> Option<String> {
    for line in headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|line| line.to_str().ok())
    {
        for pair in line.split(';') {
            let Some((name, value)) = pair.split_once('=') else {
                continue;
            };
            if name.trim() != COOKIE_NAME {
                continue;
            }
            let value = value.trim();
            let value = crate::server::decode_percent(value, b"").unwrap_or_else(|| value.into());
            return (!value.is_empty()).then(|| value.into_owned());
        }
    }
    None
}

pub fn cookie_value(token: Option<&str>, local_http: bool) -> String {
    let secure = if local_http { "" } else { "; Secure" };
    match token {
        Some(token) => format!(
            "{COOKIE_NAME}={token}; Max-Age={LIFETIME}; Path=/; HttpOnly{secure}; SameSite=Strict"
        ),
        None => format!(
            "{COOKIE_NAME}=; Max-Age=0; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT; HttpOnly{secure}; SameSite=Strict"
        ),
    }
}

pub fn session(user: Option<&User>, setup: bool) -> Value {
    json!({ "needsSetup": setup, "user": user })
}

fn issue_session(db: &Connection, user: &User) -> Result<String, Failure> {
    let token = token();
    let now = now_ms();
    db.prepare_cached("DELETE FROM sessions WHERE expires_at <= ?")?
        .execute([now])?;
    db.prepare_cached("INSERT INTO sessions VALUES (?, ?, ?)")?
        .execute(params![
            digest(&token).as_slice(),
            user.id,
            now + LIFETIME * 1000
        ])?;
    Ok(token)
}

impl Auth {
    pub fn open(dir: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let path = dir.join("lumo.sqlite");
        fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(&path)?
            .set_permissions(fs::Permissions::from_mode(0o600))?;

        let mut db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "foreign_keys", true)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS users (
                id INTEGER PRIMARY KEY,
                username TEXT NOT NULL COLLATE NOCASE UNIQUE,
                role TEXT NOT NULL CHECK (role IN ('admin', 'user')),
                salt BLOB NOT NULL,
                password_hash BLOB NOT NULL
            ) STRICT;
            CREATE TABLE IF NOT EXISTS dashboards (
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
            ) STRICT;
            CREATE TABLE IF NOT EXISTS sessions (
                token_hash BLOB PRIMARY KEY,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                expires_at INTEGER NOT NULL
            ) STRICT;
            CREATE UNIQUE INDEX IF NOT EXISTS single_admin ON users(role) WHERE role = 'admin';",
        )?;
        let path = dir.join("setup-code");
        if needs_setup(&tx)? {
            setup_code(&path)?;
        } else {
            remove_if_present(&path)?;
        }
        tx.commit()?;
        Ok(Self { db: Mutex::new(db) })
    }

    pub fn db(&self) -> Result<MutexGuard<'_, Connection>, Failure> {
        self.db.lock().map_err(|_| INTERNAL)
    }

    fn current(db: &Connection, token: Option<&str>) -> Result<Option<User>, Failure> {
        let Some(token) = token else { return Ok(None) };
        Ok(db
            .prepare_cached(
                "SELECT id, username, role FROM users JOIN sessions ON users.id = sessions.user_id
                 WHERE token_hash = ? AND expires_at > ?",
            )?
            .query_row(params![digest(token).as_slice(), now_ms()], user)
            .optional()?)
    }

    pub fn require_user(db: &Connection, token: Option<&str>) -> Result<User, Failure> {
        Self::current(db, token)?.ok_or(Failure(StatusCode::UNAUTHORIZED, "Sign in required."))
    }

    pub fn read_session(&self, token: Option<&str>) -> Result<Value, Failure> {
        let db = self.db()?;
        let user = Self::current(&db, token)?;
        Ok(session(user.as_ref(), needs_setup(&db)?))
    }

    pub fn logout(&self, token: Option<&str>) -> Result<Value, Failure> {
        let db = self.db()?;
        if let Some(token) = token {
            db.prepare_cached("DELETE FROM sessions WHERE token_hash = ?")?
                .execute([digest(token).as_slice()])?;
        }
        Ok(session(None, needs_setup(&db)?))
    }

    pub fn setup(&self, dir: &Path, body: &Value) -> Result<(User, String), Failure> {
        let path = dir.join("setup-code");
        let code = {
            let db = self.db()?;
            if !needs_setup(&db)? {
                return Err(SETUP_COMPLETE);
            }
            fs::read_to_string(&path).map_err(|_| INTERNAL)?
        };
        let code = code
            .trim_matches(|ch: char| ch == '\u{feff}' || (ch.is_whitespace() && ch != '\u{0085}'));
        if !is_token(code)
            || !body["code"]
                .as_str()
                .is_some_and(|input| bool::from(digest(code).ct_eq(&digest(input))))
        {
            return Err(Failure(StatusCode::FORBIDDEN, "Invalid setup code."));
        }

        let (username, password) = credentials(body)?;
        let salt = random::<16>();
        let hash = password_hash(password, &salt)?;
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !needs_setup(&tx)? {
            return Err(SETUP_COMPLETE);
        }

        let user = insert_user(&tx, username, "admin", &salt, &hash)?.ok_or(SETUP_COMPLETE)?;
        let token = issue_session(&tx, &user)?;
        tx.commit()?;
        remove_if_present(&path).map_err(|_| INTERNAL)?;
        Ok((user, token))
    }

    pub fn login(&self, body: &Value) -> Result<(User, String), Failure> {
        let (username, password) = credentials(body)?;
        let existing = self
            .db()?
            .prepare_cached(
                "SELECT id, username, role, salt, password_hash FROM users WHERE username = ?",
            )?
            .query_row([username], |row| {
                Ok((
                    user(row)?,
                    row.get::<_, Vec<u8>>(3)?,
                    row.get::<_, Vec<u8>>(4)?,
                ))
            })
            .optional()?;
        let fallback_salt = random::<16>();
        let salt = existing
            .as_ref()
            .map_or(fallback_salt.as_slice(), |(_, salt, _)| salt.as_slice());
        // Unknown usernames still require exactly one password derivation.
        let hash = password_hash(password, salt)?;
        let Some((user, _, _)) = existing.filter(|(_, _, saved)| bool::from(saved.ct_eq(&hash)))
        else {
            return Err(Failure(StatusCode::UNAUTHORIZED, INVALID_CREDENTIALS.1));
        };

        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let token = issue_session(&tx, &user)?;
        tx.commit()?;
        Ok((user, token))
    }

    pub fn create_member(&self, token: Option<&str>, body: &Value) -> Result<User, Failure> {
        {
            let db = self.db()?;
            Self::require_user(&db, token)?.require_admin()?;
        }
        let (username, password) = credentials(body)?;
        let salt = random::<16>();
        let hash = password_hash(password, &salt)?;
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::require_user(&tx, token)?.require_admin()?;
        let user = insert_user(&tx, username, "user", &salt, &hash)?
            .ok_or(Failure(StatusCode::CONFLICT, "Username already in use."))?;
        tx.commit()?;
        Ok(user)
    }
}
