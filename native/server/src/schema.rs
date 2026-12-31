//! Schema version of `lumo.sqlite`, kept in SQLite's `user_version`.
//!
//! Version 1 is the set of tables that `auth` and `dashboard` create on
//! startup. Volumes from before versioning report 0 and are stamped without
//! any data change. Later changes are appended to `MIGRATIONS` and must stay
//! additive: an older image ignores the stamp and has to keep working on the
//! same volume (see docs/DELIVERY.md).
//! The startup SQL in `auth` and `dashboard` runs before `migrate` and stays
//! at version 1: it must not depend on anything a migration adds.

use sqlx::SqlitePool;

/// `MIGRATIONS[n]` upgrades a database from version `n + 1` to `n + 2`.
const MIGRATIONS: &[&'static str] = &[];

#[cfg(test)]
const CURRENT: i64 = 1 + MIGRATIONS.len() as i64;

/// Bring the database to `CURRENT` and return the version found before.
/// Call after `auth` and `dashboard` have created the version 1 tables.
pub async fn migrate(pool: &SqlitePool) -> Result<i64, sqlx::Error> {
    apply(pool, MIGRATIONS).await
}

async fn apply(pool: &SqlitePool, migrations: &[&'static str]) -> Result<i64, sqlx::Error> {
    let current = 1 + migrations.len() as i64;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let found: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut *tx)
        .await?;
    if found > current {
        eprintln!(
            "Database schema version {found} is newer than this build supports ({current}). \
             Continuing: schema changes are additive, but features of the newer build are unavailable."
        );
        return Ok(found);
    }
    if found < current {
        let done = usize::try_from(found.max(1) - 1).unwrap_or_default();
        for step in &migrations[done..] {
            sqlx::raw_sql(*step).execute(&mut *tx).await?;
        }
        // PRAGMA takes no bound parameters; `current` is an integer counted from the list above.
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!("PRAGMA user_version = {current}")))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn pool() -> SqlitePool {
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap()
    }

    async fn version(pool: &SqlitePool) -> i64 {
        sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn stamps_an_unversioned_database_once() {
        let pool = pool().await;
        assert_eq!(migrate(&pool).await.unwrap(), 0);
        assert_eq!(version(&pool).await, CURRENT);
        assert_eq!(migrate(&pool).await.unwrap(), CURRENT);
    }

    #[tokio::test]
    async fn runs_only_the_missing_steps_in_order() {
        let steps = ["CREATE TABLE a (id INTEGER) STRICT", "ALTER TABLE a ADD COLUMN b TEXT"];
        let pool = pool().await;
        assert_eq!(apply(&pool, &steps[..1]).await.unwrap(), 0);
        assert_eq!(version(&pool).await, 2);
        // Rerunning step one would fail with "table a already exists".
        assert_eq!(apply(&pool, &steps).await.unwrap(), 2);
        assert_eq!(version(&pool).await, 3);
        sqlx::query("INSERT INTO a (id, b) VALUES (1, 'x')")
            .execute(&pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_failed_step_leaves_version_and_tables_untouched() {
        let pool = pool().await;
        let steps = ["CREATE TABLE a (id INTEGER) STRICT", "not sql"];
        assert!(apply(&pool, &steps).await.is_err());
        assert_eq!(version(&pool).await, 0);
        let tables: i64 = sqlx::query_scalar("SELECT count(*) FROM sqlite_master")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(tables, 0);
    }

    #[tokio::test]
    async fn keeps_a_newer_database_as_it_is() {
        let pool = pool().await;
        sqlx::raw_sql("PRAGMA user_version = 99")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(migrate(&pool).await.unwrap(), 99);
        assert_eq!(version(&pool).await, 99);
    }
}
