//! Schema version of `lumo.sqlite`, stored in `PRAGMA user_version`.
//! docs/DELIVERY.md explains when a step is compatible with older images.
//! CI upgrades from and rolls back to the published release on every pull request and every night.
use sqlx::{AssertSqlSafe, SqliteConnection};

/// Released steps in ascending order. Never edit or remove a released step; add a new one.
/// The next compatible step is the last version plus one. A step that older images cannot
/// run with starts the next generation: 1000, then 2000.
const MIGRATIONS: &[(i64, &str)] = &[(
    // Databases from before versioning report 0 and may already have some of these tables.
    1,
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
    ) STRICT;",
)];
const GENERATION: i64 = 1000;
pub const TOO_NEW: &str = "This database needs a newer version of Lumo";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn supports(steps: &[(i64, &str)], version: i64) -> bool {
    let latest = steps.last().map_or(0, |step| step.0);
    version >= 0 && version / GENERATION <= latest / GENERATION
}

/// Whether this build can use a database with this version, after migrating it if it is older.
pub fn supported(version: i64) -> bool {
    supports(MIGRATIONS, version)
}

pub async fn require_supported(db: &mut SqliteConnection) -> Result<i64> {
    let version = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(db)
        .await?;
    if !supported(version) {
        return Err(TOO_NEW.into());
    }
    Ok(version)
}

/// Run inside a write transaction, so that a failed upgrade leaves the database as it was.
pub async fn migrate(tx: &mut SqliteConnection) -> Result<()> {
    let version = require_supported(tx).await?;
    apply(tx, version, MIGRATIONS).await?;
    // Older images recreate this index during a rollback without changing the version.
    sqlx::query("DROP INDEX IF EXISTS single_admin")
        .execute(tx)
        .await?;
    Ok(())
}

async fn apply(tx: &mut SqliteConnection, from: i64, steps: &[(i64, &'static str)]) -> Result<()> {
    for &(version, sql) in steps.iter().filter(|step| step.0 > from) {
        sqlx::raw_sql(sql).execute(&mut *tx).await?;
        sqlx::raw_sql(AssertSqlSafe(format!("PRAGMA user_version = {version}")))
            .execute(&mut *tx)
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::Connection;

    async fn database() -> SqliteConnection {
        SqliteConnection::connect("sqlite::memory:").await.unwrap()
    }

    async fn version(db: &mut SqliteConnection) -> i64 {
        sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(db)
            .await
            .unwrap()
    }

    async fn tables(db: &mut SqliteConnection) -> Vec<String> {
        sqlx::query_scalar("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
            .fetch_all(db)
            .await
            .unwrap()
    }

    #[test]
    fn steps_are_ordered_and_only_a_new_generation_excludes_older_builds() {
        assert!(MIGRATIONS.is_sorted_by(|a, b| a.0 < b.0));
        let steps = [(1, ""), (2, "")];
        for (version, expected) in [
            (-1, false),
            (0, true),
            (2, true),
            (3, true),
            (999, true),
            (1000, false),
        ] {
            assert_eq!(supports(&steps, version), expected, "{version}");
        }
        assert!(supports(&[(1, ""), (1000, "")], 1));
    }

    #[tokio::test]
    async fn unversioned_databases_keep_their_rows_and_repeat_starts_change_nothing() {
        let mut db = database().await;
        sqlx::raw_sql(
            "CREATE TABLE users (id INTEGER PRIMARY KEY, role TEXT) STRICT;
             CREATE UNIQUE INDEX single_admin ON users(role) WHERE role = 'admin';
             INSERT INTO users VALUES (1, 'admin');",
        )
        .execute(&mut db)
        .await
        .unwrap();
        for _ in 0..2 {
            migrate(&mut db).await.unwrap();
            assert_eq!(version(&mut db).await, 1);
            assert_eq!(tables(&mut db).await.len(), 5);
            // Fails if the old single-admin index is still there.
            sqlx::query("INSERT INTO users (role) VALUES ('admin')")
                .execute(&mut db)
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn a_newer_version_is_kept_or_refused_but_never_lowered() {
        let mut db = database().await;
        migrate(&mut db).await.unwrap();
        for (newer, accepted) in [("2", true), ("1000", false)] {
            sqlx::raw_sql(AssertSqlSafe(format!("PRAGMA user_version = {newer}")))
                .execute(&mut db)
                .await
                .unwrap();
            assert_eq!(migrate(&mut db).await.is_ok(), accepted);
            assert_eq!(version(&mut db).await.to_string(), newer);
        }
    }

    #[tokio::test]
    async fn only_missing_steps_run_and_a_failure_rolls_all_of_them_back() {
        let mut db = database().await;
        let steps = [
            (1, "CREATE TABLE first (id)"),
            (2, "CREATE TABLE second (id)"),
            (
                1000,
                "CREATE TABLE third (id); INSERT INTO missing VALUES (1)",
            ),
        ];
        apply(&mut db, 0, &steps[..1]).await.unwrap();
        let mut tx = db.begin().await.unwrap();
        assert!(apply(&mut tx, 1, &steps).await.is_err());
        tx.rollback().await.unwrap();
        assert_eq!(version(&mut db).await, 1);
        assert_eq!(tables(&mut db).await, ["first"]);

        apply(&mut db, 1, &steps[..2]).await.unwrap();
        assert_eq!(version(&mut db).await, 2);
        assert_eq!(tables(&mut db).await, ["first", "second"]);
    }
}
