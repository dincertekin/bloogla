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

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Connection, SqliteConnection, SqlitePool};

/// The files in `migrations/`, built into the program.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Why the database can't be used.
#[derive(Debug)]
pub enum ConnectError {
    Database(sqlx::Error),
    Migration(sqlx::migrate::MigrateError),
    /// A newer Bloogla used it; `copy` was saved before that update.
    NewerVersion {
        copy: Option<PathBuf>,
    },
    DevelopmentVersion,
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(e) => write!(f, "{e}"),
            Self::Migration(e) => write!(f, "{e}"),
            Self::NewerVersion { copy } => {
                f.write_str(
                    "Your site was last used with a newer version of Bloogla, and this older one can't \
                     read it. Nothing is lost: start the newer version again. To go back to this \
                     version instead, follow \"Undoing an update\" in docs/running.md.",
                )?;
                match copy {
                    Some(copy) => write!(
                        f,
                        " The copy saved before the update is {}.",
                        copy.display()
                    ),
                    None => Ok(()),
                }
            }
            Self::DevelopmentVersion => f.write_str(
                "This database was made by a development version of Bloogla and can't be \
                 upgraded. Move data/bloogla.db somewhere safe and start again to create a \
                 fresh one.",
            ),
        }
    }
}

impl std::error::Error for ConnectError {}

impl From<sqlx::Error> for ConnectError {
    fn from(e: sqlx::Error) -> Self {
        Self::Database(e)
    }
}

impl From<sqlx::migrate::MigrateError> for ConnectError {
    fn from(e: sqlx::migrate::MigrateError) -> Self {
        Self::Migration(e)
    }
}

/// Open the database (creating it if needed) and apply any new migrations.
pub async fn connect(database_url: &str) -> Result<SqlitePool, ConnectError> {
    let options = SqliteConnectOptions::from_str(database_url)?
        // Readers don't block the writer, and the writer doesn't block readers.
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(5))
        .foreign_keys(true);

    let folder = options
        .get_filename()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();

    let pool = SqlitePoolOptions::new()
        .max_connections(10)
        .after_release(|connection, _| Box::pin(async move { Ok(is_reusable(connection)) }))
        .connect_with(options)
        .await?;

    prepare_for_migrations(&pool, &folder, &MIGRATOR).await?;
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
fn is_reusable(connection: &mut SqliteConnection) -> bool {
    !connection.is_in_transaction()
}

/// Check an existing database before new migrations change it, and save a
/// copy of it first (in `backups/` next to it), so an update can be undone.
async fn prepare_for_migrations(
    pool: &SqlitePool,
    folder: &Path,
    migrator: &sqlx::migrate::Migrator,
) -> Result<(), ConnectError> {
    let applied: Vec<i64> = sqlx::query_scalar("SELECT version FROM _sqlx_migrations")
        .fetch_all(pool)
        .await
        .unwrap_or_default(); // No table yet: a new database.
    let known: Vec<i64> = migrator.iter().map(|m| m.version).collect();
    let newest_known = known.iter().max().copied().unwrap_or(0);

    if applied.iter().any(|version| *version > newest_known) {
        return Err(ConnectError::NewerVersion {
            copy: crate::services::backup::find_backup_before_update(folder),
        });
    }
    if applied.iter().any(|version| !known.contains(version)) {
        return Err(ConnectError::DevelopmentVersion);
    }

    accept_windows_line_endings(pool, migrator).await?;

    let is_update = !applied.is_empty() && known.iter().any(|v| !applied.contains(v));
    if is_update {
        // An update never stops a site: without a copy (a full disk) it goes
        // on, because migrations only add to the database.
        if let Err(e) = crate::services::backup::backup_before_update(pool, folder).await {
            tracing::error!("Could not save a copy of the database before the update: {e}");
        }
    }
    Ok(())
}

/// The database remembers a checksum of each migration it has had. Up to
/// 1.5, the Windows program was built with Windows line endings (`\r\n`), so
/// its checksums differ although the migrations are the same. Replace those,
/// so a site from Windows also opens on Linux, and with later versions.
async fn accept_windows_line_endings(
    pool: &SqlitePool,
    migrator: &sqlx::migrate::Migrator,
) -> Result<(), sqlx::Error> {
    use sha2::{Digest, Sha384};

    let stored: Vec<(i64, Vec<u8>)> =
        sqlx::query_as("SELECT version, checksum FROM _sqlx_migrations")
            .fetch_all(pool)
            .await
            .unwrap_or_default(); // No table yet: a new database.
    for migration in migrator.iter() {
        let windows = Sha384::digest(migration.sql.replace('\n', "\r\n").as_bytes());
        let from_windows = stored
            .iter()
            .any(|(version, sum)| *version == migration.version && sum[..] == windows[..]);
        if from_windows {
            sqlx::query("UPDATE _sqlx_migrations SET checksum = ? WHERE version = ?")
                .bind(migration.checksum.as_ref())
                .bind(migration.version)
                .execute(pool)
                .await?;
        }
    }
    Ok(())
}

/// Unwrap a database result, logging the error and falling back to the default value.
///
/// Used where a failed query should show an empty list rather than an error page.
pub fn unwrap_or_log<T: Default>(result: Result<T, sqlx::Error>, context: &str) -> T {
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
