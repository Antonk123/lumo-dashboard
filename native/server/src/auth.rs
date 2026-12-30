use crate::{
    now_ms,
    server::{Failure, INTERNAL},
};
use axum::http::{HeaderMap, StatusCode, header::COOKIE};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::{RngCore, rngs::OsRng};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{
    Row, Sqlite, SqliteConnection, SqlitePool,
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

pub const LIFETIME: u64 = 12 * 60 * 60;
const COOKIE_NAME: &str = "lumo_session";
const INVALID_CREDENTIALS: Failure =
    Failure(StatusCode::BAD_REQUEST, "Invalid username or password.");
const SIGN_IN_REQUIRED: Failure = Failure(StatusCode::UNAUTHORIZED, "Sign in required.");
const SETUP_COMPLETE: Failure = Failure(StatusCode::CONFLICT, "Setup already complete.");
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
        // Match Node crypto.scrypt's N=32768, r=8, p=3 and key length.
        let params = scrypt::Params::new(15, 8, 3, 64).map_err(|_| INTERNAL)?;
        let mut key = [0; 64];
        scrypt::scrypt(password.as_bytes(), &salt, &params, &mut key).map_err(|_| INTERNAL)?;
        Ok(key)
    })
    .await
    .map_err(|_| INTERNAL)?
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

impl Auth {
    pub async fn open(dir: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let path = dir.join("lumo.sqlite");
        fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(&path)?
            .set_permissions(fs::Permissions::from_mode(0o600))?;

        let options = SqliteConnectOptions::new()
            .filename(path)
            .busy_timeout(Duration::from_secs(5))
            .foreign_keys(true);
        let pool = SqlitePool::connect_with(options).await?;
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::raw_sql(
            "CREATE TABLE IF NOT EXISTS users (
                id INTEGER PRIMARY KEY,
                username TEXT NOT NULL COLLATE NOCASE UNIQUE,
                role TEXT NOT NULL CHECK (role IN ('admin', 'user')),
                salt BLOB NOT NULL,
                password_hash BLOB NOT NULL
            ) STRICT;
            CREATE TABLE IF NOT EXISTS sessions (
                token_hash BLOB PRIMARY KEY,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                expires_at INTEGER NOT NULL
            ) STRICT;
            CREATE UNIQUE INDEX IF NOT EXISTS single_admin ON users(role) WHERE role = 'admin';",
        )
        .execute(&mut *tx)
        .await?;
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
        Self::current(&mut db, token).await?.ok_or(SIGN_IN_REQUIRED)
    }

    pub async fn read_session(&self, token: Option<&str>) -> Result<Value, Failure> {
        let mut tx = self.pool.begin().await?;
        let user = Self::current(&mut tx, token).await?;
        let setup = needs_setup(&mut tx).await?;
        tx.commit().await?;
        Ok(session(user.as_ref(), setup))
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
        let existing = sqlx::query(
            "SELECT id, username, role, salt, password_hash FROM users WHERE username = ?",
        )
        .bind(username)
        .try_map(|row: SqliteRow| {
            Ok((
                user(&row)?,
                row.try_get::<Vec<u8>, _>(3)?,
                row.try_get::<Vec<u8>, _>(4)?,
            ))
        })
        .fetch_optional(&self.pool)
        .await?;
        let fallback_salt = random::<16>();
        let salt = existing
            .as_ref()
            .map_or(fallback_salt.as_slice(), |(_, salt, _)| salt.as_slice());
        // Unknown usernames still require exactly one password derivation.
        let hash = password_hash(password, salt).await?;
        let Some((user, _, _)) = existing.filter(|(_, _, saved)| bool::from(saved.ct_eq(&hash)))
        else {
            return Err(Failure(StatusCode::UNAUTHORIZED, INVALID_CREDENTIALS.1));
        };

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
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
        Self::current(&mut tx, token)
            .await?
            .ok_or(SIGN_IN_REQUIRED)?
            .require_admin()?;
        let user = insert_user(&mut tx, username, "user", &salt, &hash)
            .await?
            .ok_or(Failure(StatusCode::CONFLICT, "Username already in use."))?;
        tx.commit().await?;
        Ok(user)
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
}
