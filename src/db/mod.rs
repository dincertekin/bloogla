//! Everything that reads or writes the SQLite database.
//!
//! The tables themselves are created by the files in `migrations/`, which run
//! automatically on start.

pub mod analytics;
pub mod categories;
pub mod comments;
pub mod media;
pub mod messages;
pub mod posts;
pub mod redirects;
pub mod settings;
pub mod subscribers;
pub mod tags;
pub mod users;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::SqlitePool;
use std::str::FromStr;
use std::time::Duration;

/// The files in `migrations/`, built into the program.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Open the database (creating it if needed) and apply any new migrations.
pub async fn connect(database_url: &str) -> Result<SqlitePool, Box<dyn std::error::Error>> {
    let options = SqliteConnectOptions::from_str(database_url)?
        // Readers don't block the writer, and the writer doesn't block readers.
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(5))
        .foreign_keys(true);

    let pool = SqlitePoolOptions::new()
        .max_connections(10)
        .after_release(|connection, _| Box::pin(still_usable(connection)))
        .connect_with(options)
        .await?;

    refuse_pre_release_database(&pool, &MIGRATOR).await?;
    MIGRATOR.run(&pool).await?;

    Ok(pool)
}

/// Whether a connection given back to the pool can be used again.
///
/// When a transaction fails, sqlx rolls it back as the connection goes back.
/// If that rollback fails too (a full or failing disk), the connection would
/// stay marked as inside a transaction, and every later `BEGIN IMMEDIATE` on
/// it would be refused until it's closed, half an hour later. So such a
/// connection is closed now, and the pool opens a fresh one.
///
/// This runs after every query, so it only reads a counter. A rollback that
/// hasn't finished yet also counts as "inside": then a working connection is
/// replaced, which only happens after an error and costs one reconnect.
async fn still_usable(connection: &mut sqlx::SqliteConnection) -> Result<bool, sqlx::Error> {
    use sqlx::Connection;
    Ok(!connection.is_in_transaction())
}

/// Databases made by development versions of Bloogla (before the schema was
/// merged into one file) can't be upgraded. Say so plainly instead of
/// sqlx's "previously applied but is missing" error.
async fn refuse_pre_release_database(
    pool: &SqlitePool,
    migrator: &sqlx::migrate::Migrator,
) -> Result<(), String> {
    let applied: Vec<i64> = sqlx::query_scalar("SELECT version FROM _sqlx_migrations")
        .fetch_all(pool)
        .await
        .unwrap_or_default(); // No table yet: a new database.
    let known: Vec<i64> = migrator.iter().map(|m| m.version).collect();
    if applied.iter().any(|version| !known.contains(version)) {
        return Err(
            "This database was made by a development version of Bloogla and can't be \
                    upgraded. Move data/bloogla.db somewhere safe and start again to create a \
                    fresh one."
                .into(),
        );
    }
    Ok(())
}

/// Unwrap a database result, logging the error and falling back to the default value.
///
/// Used where a failed query should show an empty list rather than an error page.
pub fn or_log<T: Default>(result: Result<T, sqlx::Error>, context: &str) -> T {
    result.unwrap_or_else(|e| {
        tracing::error!("Database error ({context}): {e}");
        T::default()
    })
}

#[cfg(test)]
mod tests {
    use sqlx::Connection;

    #[tokio::test]
    async fn a_connection_left_inside_a_transaction_is_replaced() {
        let folder = std::env::temp_dir().join(format!(
            "bloogla-test-pool-{}",
            crate::app::security::random_hex(8)
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let address = format!("sqlite://{}?mode=rwc", folder.join("test.db").display());
        let pool = super::connect(&address).await.unwrap();

        // Leave every connection inside a transaction, as a failed rollback
        // would: `forget` skips the rollback a dropped transaction starts.
        let mut connections = Vec::new();
        for _ in 0..10 {
            let mut connection = pool.acquire().await.unwrap();
            std::mem::forget(connection.begin().await.unwrap());
            assert!(connection.is_in_transaction());
            connections.push(connection);
        }
        drop(connections);

        for _ in 0..10 {
            let transaction = pool.begin_with("BEGIN IMMEDIATE").await;
            transaction
                .expect("a fresh connection, not one still inside a transaction")
                .commit()
                .await
                .unwrap();
        }
        pool.close().await;
        std::fs::remove_dir_all(&folder).ok();
    }
}
