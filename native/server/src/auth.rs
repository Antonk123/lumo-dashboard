use crate::{
    now_ms, schema,
    server::{Failure, INTERNAL},
};
use axum::http::{HeaderMap, StatusCode, header::COOKIE};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::{RngCore, rngs::OsRng};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{
    Connection, Row, Sqlite, SqliteConnection, SqlitePool,
    pool::PoolConnection,
    sqlite::{SqliteConnectOptions, SqliteRow},
};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    sync::{Arc, LazyLock},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::sync::Semaphore;

pub const LIFETIME: u64 = 30 * 24 * 60 * 60;
// A session in use is renewed once it was issued or renewed longer ago than this.
const RENEW_AFTER: u64 = 24 * 60 * 60;
// The browsers' cap. The session row decides validity, so a cookie may outlive it.
const COOKIE_LIFETIME: u64 = 400 * 24 * 60 * 60;
const COOKIE_NAME: &str = "lumo_session";
const INVALID_CREDENTIALS: Failure =
    Failure(StatusCode::BAD_REQUEST, "Invalid username or password.");
const SIGN_IN_REQUIRED: Failure = Failure(StatusCode::UNAUTHORIZED, "Sign in required.");
const SETUP_COMPLETE: Failure = Failure(StatusCode::CONFLICT, "Setup already complete.");
const WEAK_PASSWORD: Failure = Failure(
    StatusCode::BAD_REQUEST,
    "Use a new password of 12 to 128 characters.",
);
// Not 401: the client treats that as an ended session.
const WRONG_PASSWORD: Failure =
    Failure(StatusCode::FORBIDDEN, "The current password is incorrect.");
const MEMBER_NOT_FOUND: Failure = Failure(StatusCode::NOT_FOUND, "Standard account not found.");
const ADMIN_USAGE: &str =
    "Usage: lumo admin grant USER | lumo admin revoke USER | lumo admin reset-password USER";
pub const ADMIN_REQUIRED: Failure = Failure(StatusCode::FORBIDDEN, "Admin required.");

pub struct Auth {
    pub pool: SqlitePool,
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

fn user(row: &SqliteRow) -> Result<User, sqlx::Error> {
    Ok(User {
        id: row.try_get(0)?,
        username: row.try_get(1)?,
        role: row.try_get(2)?,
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

async fn password_hash(password: &str, salt: &[u8]) -> Result<[u8; 64], Failure> {
    static HASH_SLOTS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(2)));

    let permit = Arc::clone(&HASH_SLOTS)
        .acquire_owned()
        .await
        .map_err(|_| INTERNAL)?;
    let password = password.to_owned();
    let salt = salt.to_vec();
    tokio::task::spawn_blocking(move || {
        // The blocking job holds its slot even if the request is cancelled.
        let _permit = permit;
        // Match Node crypto.scrypt's N=32768, r=8, p=3. The 64-byte key length is the output buffer.
        let params = scrypt::Params::new(15, 8, 3).map_err(|_| INTERNAL)?;
        let mut key = [0; 64];
        scrypt::scrypt(password.as_bytes(), &salt, &params, &mut key).map_err(|_| INTERNAL)?;
        Ok(key)
    })
    .await
    .map_err(|_| INTERNAL)?
}

fn valid_password(password: &str) -> bool {
    (12..=128).contains(&password.chars().count())
}

fn new_password(body: &Value) -> Result<&str, Failure> {
    body["password"]
        .as_str()
        .filter(|password| valid_password(password))
        .ok_or(WEAK_PASSWORD)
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
                && valid_password(password)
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

async fn needs_setup(db: &mut SqliteConnection) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT NOT EXISTS (SELECT 1 FROM users)")
        .fetch_one(db)
        .await
}

async fn insert_user(
    db: &mut SqliteConnection,
    username: &str,
    role: &str,
    salt: &[u8],
    hash: &[u8],
) -> Result<Option<User>, sqlx::Error> {
    sqlx::query(
        "INSERT INTO users (username, role, salt, password_hash) VALUES (?, ?, ?, ?)
         ON CONFLICT DO NOTHING RETURNING id, username, role",
    )
    .bind(username)
    .bind(role)
    .bind(salt)
    .bind(hash)
    .try_map(|row| user(&row))
    .fetch_optional(db)
    .await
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
            "{COOKIE_NAME}={token}; Max-Age={COOKIE_LIFETIME}; Path=/; HttpOnly{secure}; SameSite=Strict"
        ),
        None => format!(
            "{COOKIE_NAME}=; Max-Age=0; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT; HttpOnly{secure}; SameSite=Strict"
        ),
    }
}

pub fn session(user: Option<&User>, setup: bool) -> Value {
    json!({ "needsSetup": setup, "user": user })
}

async fn issue_session(db: &mut SqliteConnection, user: &User) -> Result<String, Failure> {
    let token = token();
    let now = now_ms() as i64;
    sqlx::query("DELETE FROM sessions WHERE expires_at <= ?")
        .bind(now)
        .execute(&mut *db)
        .await?;
    sqlx::query("INSERT INTO sessions (token_hash, user_id, expires_at) VALUES (?, ?, ?)")
        .bind(digest(&token).as_slice())
        .bind(user.id)
        .bind(now + LIFETIME as i64 * 1000)
        .execute(db)
        .await?;
    Ok(token)
}

/// Replaces the password and ends every session of the account.
async fn store_password(
    db: &mut SqliteConnection,
    id: i64,
    salt: &[u8],
    hash: &[u8],
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE users SET salt = ?, password_hash = ? WHERE id = ?")
        .bind(salt)
        .bind(hash)
        .bind(id)
        .execute(&mut *db)
        .await?;
    sqlx::query("DELETE FROM sessions WHERE user_id = ?")
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// What the account page shows. Only administrators get the list of accounts.
async fn account(db: &mut SqliteConnection, user: &User, token: &str) -> Result<Value, Failure> {
    let others: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sessions WHERE user_id = ? AND expires_at > ? AND token_hash <> ?",
    )
    .bind(user.id)
    .bind(now_ms() as i64)
    .bind(digest(token).as_slice())
    .fetch_one(&mut *db)
    .await?;
    let mut reply = json!({ "otherSessions": others });
    if user.admin() {
        let users = sqlx::query("SELECT id, username, role FROM users ORDER BY username")
            .try_map(|row| self::user(&row))
            .fetch_all(db)
            .await?;
        reply["users"] = json!(users);
    }
    Ok(reply)
}

fn database_options(dir: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(dir.join("lumo.sqlite"))
        .create_if_missing(false)
        .busy_timeout(Duration::from_secs(5))
        .foreign_keys(true)
}

pub async fn admin_cli(dir: &Path, args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let [command, username] = args else {
        return Err(ADMIN_USAGE.into());
    };
    if command == "reset-password" {
        let password = reset_password(dir, username).await?;
        println!("Temporary password: {password}");
        println!(
            "All sessions for the account are signed out. Change the password after signing in."
        );
        return Ok(());
    }
    let role = match command.as_str() {
        "grant" => "admin",
        "revoke" => "user",
        _ => return Err(ADMIN_USAGE.into()),
    };
    if change_role(dir, username, role).await? {
        println!("Role updated. The account must sign in again.");
    } else {
        println!("The account already has the requested role.");
    }
    Ok(())
}

async fn change_role(
    dir: &Path,
    username: &str,
    role: &str,
) -> Result<bool, Box<dyn std::error::Error>> {
    // Use the active database only. Do not initialize a new installation or apply a restore.
    let mut db = SqliteConnection::connect_with(&database_options(dir)).await?;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    schema::require_supported(&mut tx).await?;
    let (id, current): (i64, String) =
        sqlx::query_as("SELECT id, role FROM users WHERE username = ?")
            .bind(username)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or("Unknown account")?;
    if current == role {
        tx.commit().await?;
        return Ok(false);
    }
    if role == "user" {
        let admins: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE role = 'admin'")
            .fetch_one(&mut *tx)
            .await?;
        if admins <= 1 {
            return Err("Cannot revoke the last administrator".into());
        }
    }
    sqlx::query("UPDATE users SET role = ? WHERE id = ?")
        .bind(role)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM sessions WHERE user_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}

async fn reset_password(dir: &Path, username: &str) -> Result<String, Box<dyn std::error::Error>> {
    let password = URL_SAFE_NO_PAD.encode(random::<15>());
    let salt = random::<16>();
    let hash = password_hash(&password, &salt)
        .await
        .map_err(|Failure(_, detail)| detail)?;
    // As for a role change, use the active database only.
    let mut db = SqliteConnection::connect_with(&database_options(dir)).await?;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    schema::require_supported(&mut tx).await?;
    let id: i64 = sqlx::query_scalar("SELECT id FROM users WHERE username = ?")
        .bind(username)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or("Unknown account")?;
    store_password(&mut tx, id, &salt, &hash).await?;
    tx.commit().await?;
    Ok(password)
}

impl Auth {
    pub async fn open(dir: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let path = dir.join("lumo.sqlite");
        fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(&path)?
            .set_permissions(fs::Permissions::from_mode(0o600))?;

        let pool = SqlitePool::connect_with(database_options(dir)).await?;
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        schema::migrate(&mut tx).await?;
        let path = dir.join("setup-code");
        if needs_setup(&mut tx).await? {
            setup_code(&path)?;
        } else {
            remove_if_present(&path)?;
        }
        tx.commit().await?;
        Ok(Self { pool })
    }

    pub async fn db(&self) -> Result<PoolConnection<Sqlite>, Failure> {
        Ok(self.pool.acquire().await?)
    }

    async fn current(
        db: &mut SqliteConnection,
        token: Option<&str>,
    ) -> Result<Option<User>, Failure> {
        let Some(token) = token else { return Ok(None) };
        Ok(sqlx::query(
            "SELECT id, username, role FROM users JOIN sessions ON users.id = sessions.user_id
             WHERE token_hash = ? AND expires_at > ?",
        )
        .bind(digest(token).as_slice())
        .bind(now_ms() as i64)
        .try_map(|row| user(&row))
        .fetch_optional(db)
        .await?)
    }

    pub async fn require_user(&self, token: Option<&str>) -> Result<User, Failure> {
        let mut db = self.db().await?;
        Self::require_current(&mut db, token).await
    }

    pub async fn require_current(
        db: &mut SqliteConnection,
        token: Option<&str>,
    ) -> Result<User, Failure> {
        Self::current(db, token).await?.ok_or(SIGN_IN_REQUIRED)
    }

    pub async fn recheck(&self, token: Option<&str>, previous: &User) -> Result<(), Failure> {
        let current = self.require_user(token).await?;
        if current.id != previous.id || current.role != previous.role {
            return Err(SIGN_IN_REQUIRED);
        }
        Ok(())
    }

    pub async fn read_session(&self, token: Option<&str>) -> Result<Value, Failure> {
        let mut tx = self.pool.begin().await?;
        let user = Self::current(&mut tx, token).await?;
        let setup = needs_setup(&mut tx).await?;
        tx.commit().await?;
        Ok(session(user.as_ref(), setup))
    }

    /// Extends a live session that is due.
    pub async fn renew(&self, token: Option<&str>) -> Result<(), Failure> {
        let Some(token) = token else { return Ok(()) };
        let now = now_ms() as i64;
        let expires_at = now + LIFETIME as i64 * 1000;
        sqlx::query(
            "UPDATE sessions SET expires_at = ?
             WHERE token_hash = ? AND expires_at > ? AND expires_at < ?",
        )
        .bind(expires_at)
        .bind(digest(token).as_slice())
        .bind(now)
        .bind(expires_at - RENEW_AFTER as i64 * 1000)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn logout(&self, token: Option<&str>) -> Result<Value, Failure> {
        let mut tx = self.pool.begin().await?;
        if let Some(token) = token {
            sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
                .bind(digest(token).as_slice())
                .execute(&mut *tx)
                .await?;
        }
        let setup = needs_setup(&mut tx).await?;
        tx.commit().await?;
        Ok(session(None, setup))
    }

    pub async fn setup(&self, dir: &Path, body: &Value) -> Result<(User, String), Failure> {
        let path = dir.join("setup-code");
        let code = {
            // Read the code while enrollment cannot change its status or remove the file.
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            if !needs_setup(&mut tx).await? {
                return Err(SETUP_COMPLETE);
            }
            let code = tokio::fs::read_to_string(&path)
                .await
                .map_err(|_| INTERNAL)?;
            tx.commit().await?;
            code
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
        let hash = password_hash(password, &salt).await?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if !needs_setup(&mut tx).await? {
            return Err(SETUP_COMPLETE);
        }

        let user = insert_user(&mut tx, username, "admin", &salt, &hash)
            .await?
            .ok_or(SETUP_COMPLETE)?;
        let token = issue_session(&mut tx, &user).await?;
        tx.commit().await?;
        remove_if_present(&path).map_err(|_| INTERNAL)?;
        Ok((user, token))
    }

    pub async fn login(&self, body: &Value) -> Result<(User, String), Failure> {
        let (username, password) = credentials(body)?;
        let existing: Option<(i64, Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "SELECT id, salt, password_hash FROM users WHERE username = ?",
        )
        .bind(username)
        .fetch_optional(&self.pool)
        .await?;
        let fallback_salt = random::<16>();
        let salt = existing
            .as_ref()
            .map_or(fallback_salt.as_slice(), |(_, salt, _)| salt.as_slice());
        // Unknown usernames still require exactly one password derivation.
        let hash = password_hash(password, salt).await?;
        let Some((id, salt, saved)) = existing.filter(|(_, _, saved)| bool::from(saved.ct_eq(&hash)))
        else {
            return Err(Failure(StatusCode::UNAUTHORIZED, INVALID_CREDENTIALS.1));
        };

        // A role change can commit while scrypt runs. Read the current user in the
        // transaction that issues the cookie, and verify these are still its credentials.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let user = sqlx::query(
            "SELECT id, username, role FROM users WHERE id = ? AND salt = ? AND password_hash = ?",
        )
        .bind(id)
        .bind(salt)
        .bind(saved)
        .try_map(|row| user(&row))
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Failure(StatusCode::UNAUTHORIZED, INVALID_CREDENTIALS.1))?;
        let token = issue_session(&mut tx, &user).await?;
        tx.commit().await?;
        Ok((user, token))
    }

    pub async fn create_member(&self, token: Option<&str>, body: &Value) -> Result<User, Failure> {
        self.require_user(token).await?.require_admin()?;
        let (username, password) = credentials(body)?;
        let salt = random::<16>();
        let hash = password_hash(password, &salt).await?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        Self::require_current(&mut tx, token).await?.require_admin()?;
        let user = insert_user(&mut tx, username, "user", &salt, &hash)
            .await?
            .ok_or(Failure(StatusCode::CONFLICT, "Username already in use."))?;
        tx.commit().await?;
        Ok(user)
    }

    pub async fn account(&self, token: Option<&str>) -> Result<Value, Failure> {
        let mut tx = self.pool.begin().await?;
        let user = Self::require_current(&mut tx, token).await?;
        let reply = account(&mut tx, &user, token.unwrap_or_default()).await?;
        tx.commit().await?;
        Ok(reply)
    }

    pub async fn revoke_others(&self, token: Option<&str>) -> Result<Value, Failure> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let user = Self::require_current(&mut tx, token).await?;
        let token = token.unwrap_or_default();
        sqlx::query("DELETE FROM sessions WHERE user_id = ? AND token_hash <> ?")
            .bind(user.id)
            .bind(digest(token).as_slice())
            .execute(&mut *tx)
            .await?;
        let reply = account(&mut tx, &user, token).await?;
        tx.commit().await?;
        Ok(reply)
    }

    /// Ends every session, including the one used here, and returns the token of a new one.
    pub async fn change_password(
        &self,
        token: Option<&str>,
        body: &Value,
    ) -> Result<(Value, String), Failure> {
        let user = self.require_user(token).await?;
        let password = new_password(body)?;
        let current = body["currentPassword"]
            .as_str()
            .filter(|password| valid_password(password))
            .ok_or(WRONG_PASSWORD)?;
        let (old_salt, old_hash): (Vec<u8>, Vec<u8>) =
            sqlx::query_as("SELECT salt, password_hash FROM users WHERE id = ?")
                .bind(user.id)
                .fetch_one(&self.pool)
                .await?;
        if !bool::from(old_hash.ct_eq(&password_hash(current, &old_salt).await?)) {
            return Err(WRONG_PASSWORD);
        }
        let salt = random::<16>();
        let hash = password_hash(password, &salt).await?;

        // A reset ends this session, so the check below also covers one that ran during scrypt.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let user = Self::require_current(&mut tx, token).await?;
        store_password(&mut tx, user.id, &salt, &hash).await?;
        let token = issue_session(&mut tx, &user).await?;
        let reply = account(&mut tx, &user, &token).await?;
        tx.commit().await?;
        Ok((reply, token))
    }

    /// Standard accounts only. Administrators recover through the host command, so that one
    /// administrator cannot take over another from the browser.
    pub async fn reset_member(&self, token: Option<&str>, body: &Value) -> Result<Value, Failure> {
        self.require_user(token).await?.require_admin()?;
        let password = new_password(body)?;
        let username = body["username"].as_str().ok_or(INVALID_CREDENTIALS)?;
        let salt = random::<16>();
        let hash = password_hash(password, &salt).await?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let admin = Self::require_current(&mut tx, token).await?;
        admin.require_admin()?;
        let id: i64 =
            sqlx::query_scalar("SELECT id FROM users WHERE username = ? AND role = 'user'")
                .bind(username)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(MEMBER_NOT_FOUND)?;
        store_password(&mut tx, id, &salt, &hash).await?;
        let reply = account(&mut tx, &admin, token.unwrap_or_default()).await?;
        tx.commit().await?;
        Ok(reply)
    }

    /// Standard accounts only. Sessions and dashboards go with the account (ON DELETE CASCADE).
    pub async fn delete_member(&self, token: Option<&str>, body: &Value) -> Result<Value, Failure> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let admin = Self::require_current(&mut tx, token).await?;
        admin.require_admin()?;
        let username = body["username"].as_str().ok_or(MEMBER_NOT_FOUND)?;
        let deleted = sqlx::query("DELETE FROM users WHERE username = ? AND role = 'user'")
            .bind(username)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if deleted == 0 {
            return Err(MEMBER_NOT_FOUND);
        }
        let reply = account(&mut tx, &admin, token.unwrap_or_default()).await?;
        tx.commit().await?;
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn authenticated<T>(result: Result<T, Failure>) -> T {
        result
            .map_err(|Failure(status, detail)| (status, detail))
            .unwrap()
    }

    #[tokio::test]
    async fn concurrent_setup_keeps_one_admin_and_a_durable_revocable_session() {
        let dir = tempfile::tempdir().unwrap();
        let auth = Auth::open(dir.path()).await.unwrap();
        let code_path = dir.path().join("setup-code");
        let code = fs::read_to_string(&code_path).unwrap();
        for path in [&code_path, &dir.path().join("lumo.sqlite")] {
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_eq!(
            authenticated(auth.read_session(None).await),
            session(None, true)
        );

        let body = json!({
            "username": "sample-admin",
            "password": "sample-test-password",
            "code": code.trim(),
        });
        let (first, second) =
            tokio::join!(auth.setup(dir.path(), &body), auth.setup(dir.path(), &body));
        let (admin, token) = match (first, second) {
            (Ok(result), Err(Failure(StatusCode::CONFLICT, _)))
            | (Err(Failure(StatusCode::CONFLICT, _)), Ok(result)) => result,
            _ => panic!("expected exactly one successful enrollment"),
        };
        assert!(!code_path.exists());
        assert!(admin.admin());
        auth.pool.close().await;

        let auth = Auth::open(dir.path()).await.unwrap();
        assert_eq!(
            authenticated(auth.read_session(Some(&token)).await),
            json!({"needsSetup": false, "user": {"username": "sample-admin", "role": "admin"}})
        );
        let member = json!({
            "username": "sample-member",
            "password": "sample-test-password",
            "role": "admin",
        });
        let member = authenticated(auth.create_member(Some(&token), &member).await);
        assert_eq!(
            json!(member),
            json!({"username": "sample-member", "role": "user"})
        );
        assert_eq!(
            authenticated(auth.logout(Some(&token)).await),
            session(None, false)
        );
        assert_eq!(
            auth.require_user(Some(&token))
                .await
                .err()
                .map(|error| error.0),
            Some(StatusCode::UNAUTHORIZED)
        );
        auth.pool.close().await;
    }

    #[tokio::test]
    async fn existing_credentials_and_tokens_work_with_sqlx() {
        let dir = tempfile::tempdir().unwrap();
        let auth = Auth::open(dir.path()).await.unwrap();
        // The hash was generated with Node crypto.scryptSync for this test password and salt.
        sqlx::query(
            "INSERT INTO users (username, role, salt, password_hash) VALUES
             ('SampleMember', 'user', ?, x'8afd5eade7dea2f74583dca8c2827d8c94a98166aae143f70f868361042d791f9350948065feea423bfe424d391213868cca0b783c557a1ccf1838d010ae44a3')",
        )
        .bind(b"0123456789abcdef".as_slice())
        .execute(&auth.pool)
        .await
        .unwrap();
        let saved_token = token();
        sqlx::query("INSERT INTO sessions VALUES (?, 1, ?)")
            .bind(digest(&saved_token).as_slice())
            .bind(now_ms() as i64 + LIFETIME as i64 * 1000)
            .execute(&auth.pool)
            .await
            .unwrap();
        auth.pool.close().await;

        let auth = Auth::open(dir.path()).await.unwrap();
        assert!(!dir.path().join("setup-code").exists());
        let existing = authenticated(auth.require_user(Some(&saved_token)).await);
        assert_eq!(existing.username, "SampleMember");
        let body = json!({"username": "samplemember", "password": "sample-test-password"});
        assert_eq!(
            auth.create_member(Some(&saved_token), &body)
                .await
                .err()
                .map(|error| error.0),
            Some(StatusCode::FORBIDDEN)
        );
        sqlx::query("UPDATE sessions SET expires_at = 0")
            .execute(&auth.pool)
            .await
            .unwrap();
        assert_eq!(
            auth.require_user(Some(&saved_token))
                .await
                .err()
                .map(|error| error.0),
            Some(StatusCode::UNAUTHORIZED)
        );
        let (member, issued_token) = authenticated(auth.login(&body).await);
        assert_eq!(member.id, existing.id);
        assert!(!member.admin());
        let stored_hash: Vec<u8> = sqlx::query_scalar("SELECT token_hash FROM sessions")
            .fetch_one(&auth.pool)
            .await
            .unwrap();
        assert_eq!(stored_hash, digest(&issued_token));
        let session_count: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions")
            .fetch_one(&auth.pool)
            .await
            .unwrap();
        assert_eq!(session_count, 1);
        auth.pool.close().await;
    }

    #[tokio::test]
    async fn sessions_renew_only_when_due_and_never_after_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let auth = Auth::open(dir.path()).await.unwrap();
        let mut tx = auth.pool.begin().await.unwrap();
        let mut tokens = Vec::new();
        for (name, role) in [("sample-owner", "admin"), ("sample-member", "user")] {
            let user = insert_user(&mut tx, name, role, b"salt", b"hash")
                .await
                .unwrap()
                .unwrap();
            tokens.push(authenticated(issue_session(&mut tx, &user).await));
            tokens.push(authenticated(issue_session(&mut tx, &user).await));
        }
        tx.commit().await.unwrap();

        async fn expiry(auth: &Auth, token: &str) -> i64 {
            sqlx::query_scalar("SELECT expires_at FROM sessions WHERE token_hash = ?")
                .bind(digest(token).as_slice())
                .fetch_one(&auth.pool)
                .await
                .unwrap()
        }
        async fn set_expiry(auth: &Auth, token: &str, expires_at: i64) {
            sqlx::query("UPDATE sessions SET expires_at = ? WHERE token_hash = ?")
                .bind(expires_at)
                .bind(digest(token).as_slice())
                .execute(&auth.pool)
                .await
                .unwrap();
        }
        let lifetime = LIFETIME as i64 * 1000;
        let due = now_ms() as i64 + lifetime - RENEW_AFTER as i64 * 1000;

        let fresh = expiry(&auth, &tokens[0]).await;
        authenticated(auth.renew(Some(&tokens[0])).await);
        assert_eq!(expiry(&auth, &tokens[0]).await, fresh);
        set_expiry(&auth, &tokens[0], due + 60_000).await;
        authenticated(auth.renew(Some(&tokens[0])).await);
        assert_eq!(expiry(&auth, &tokens[0]).await, due + 60_000);

        for token in &tokens {
            set_expiry(&auth, token, due - 60_000).await;
        }
        authenticated(auth.renew(None).await);
        authenticated(auth.renew(Some(&token())).await);
        let before = now_ms() as i64;
        authenticated(auth.renew(Some(&tokens[0])).await);
        let renewed = expiry(&auth, &tokens[0]).await;
        assert!((before + lifetime..=now_ms() as i64 + lifetime).contains(&renewed));
        for other in &tokens[1..] {
            assert_eq!(expiry(&auth, other).await, due - 60_000);
        }

        let expired = now_ms() as i64 - 1;
        set_expiry(&auth, &tokens[1], expired).await;
        authenticated(auth.renew(Some(&tokens[1])).await);
        assert_eq!(expiry(&auth, &tokens[1]).await, expired);
        assert!(auth.require_user(Some(&tokens[1])).await.is_err());
        auth.pool.close().await;
    }

    #[tokio::test]
    async fn operator_roles_migrate_atomically_and_keep_an_admin() {
        let dir = tempfile::tempdir().unwrap();
        assert!(
            change_role(dir.path(), "sample-member", "admin")
                .await
                .is_err()
        );
        assert!(!dir.path().join("lumo.sqlite").exists());
        assert!(!dir.path().join("setup-code").exists());

        let auth = Auth::open(dir.path()).await.unwrap();
        let mut tx = auth.pool.begin().await.unwrap();
        let owner = insert_user(&mut tx, "sample-owner", "admin", b"salt", b"hash")
            .await
            .unwrap()
            .unwrap();
        let member = insert_user(&mut tx, "SampleMember", "user", b"salt", b"hash")
            .await
            .unwrap()
            .unwrap();
        let owner_token = authenticated(issue_session(&mut tx, &owner).await);
        let member_token = authenticated(issue_session(&mut tx, &member).await);
        sqlx::query("CREATE UNIQUE INDEX single_admin ON users(role) WHERE role = 'admin'")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        auth.pool.close().await;

        let auth = Auth::open(dir.path()).await.unwrap();
        assert!(
            change_role(dir.path(), "missing-user", "admin")
                .await
                .is_err()
        );
        let last = change_role(dir.path(), "sample-owner", "user")
            .await
            .unwrap_err();
        assert_eq!(last.to_string(), "Cannot revoke the last administrator");

        sqlx::query(
            "CREATE TRIGGER reject_session_delete BEFORE DELETE ON sessions
             BEGIN SELECT RAISE(ABORT, 'fixture'); END",
        )
        .execute(&auth.pool)
        .await
        .unwrap();
        assert!(
            change_role(dir.path(), "samplemember", "admin")
                .await
                .is_err()
        );
        assert!(!authenticated(auth.require_user(Some(&member_token)).await).admin());
        sqlx::query("DROP TRIGGER reject_session_delete")
            .execute(&auth.pool)
            .await
            .unwrap();

        assert!(
            change_role(dir.path(), "samplemember", "admin")
                .await
                .unwrap()
        );
        assert!(auth.require_user(Some(&member_token)).await.is_err());
        assert!(authenticated(auth.require_user(Some(&owner_token)).await).admin());

        let (first, second) = tokio::join!(
            change_role(dir.path(), "sample-owner", "user"),
            change_role(dir.path(), "samplemember", "user"),
        );
        assert!(matches!(
            (first, second),
            (Ok(true), Err(_)) | (Err(_), Ok(true))
        ));
        let admins: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE role = 'admin'")
            .fetch_one(&auth.pool)
            .await
            .unwrap();
        assert_eq!(admins, 1);
    }

    #[tokio::test]
    async fn host_reset_recovers_the_last_admin_and_ends_only_that_accounts_sessions() {
        let dir = tempfile::tempdir().unwrap();
        assert!(reset_password(dir.path(), "sample-owner").await.is_err());
        assert!(!dir.path().join("lumo.sqlite").exists());

        let auth = Auth::open(dir.path()).await.unwrap();
        let mut tx = auth.pool.begin().await.unwrap();
        let mut tokens = Vec::new();
        for (name, role) in [("sample-owner", "admin"), ("sample-member", "user")] {
            let user = insert_user(&mut tx, name, role, b"salt", b"hash")
                .await
                .unwrap()
                .unwrap();
            tokens.push(authenticated(issue_session(&mut tx, &user).await));
        }
        tx.commit().await.unwrap();

        assert!(reset_password(dir.path(), "missing-user").await.is_err());
        assert!(auth.require_user(Some(&tokens[0])).await.is_ok());
        let password = reset_password(dir.path(), "SAMPLE-OWNER").await.unwrap();
        assert!(auth.require_user(Some(&tokens[0])).await.is_err());
        assert!(auth.require_user(Some(&tokens[1])).await.is_ok());
        let body = json!({"username": "sample-owner", "password": password});
        assert!(authenticated(auth.login(&body).await).0.admin());
    }
}
