//! Backups: consistent copies of the SQLite database via `VACUUM INTO`
//! (daily, when on in Settings → Backup), and a downloadable .zip with the
//! database and uploaded images (Admin → Settings → Backup).

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sqlx::SqlitePool;

use crate::app::console::{self, ActivityKind};

pub const BACKUP_DIR: &str = "data/backups";
/// Automatic backups kept on disk; older ones are deleted.
const KEEP_AUTOMATIC: usize = 7;
const AUTOMATIC_PREFIX: &str = "auto-";
/// Copies from before an update changed the database; older ones are deleted.
const KEEP_BEFORE_UPDATE: usize = 3;
const BEFORE_UPDATE_PREFIX: &str = "before-update-";

/// Why a backup couldn't be made.
#[derive(Debug)]
pub enum BackupError {
    AlreadyExists(PathBuf),
    CreateFolder(PathBuf, std::io::Error),
    /// Copying the database.
    Database(sqlx::Error),
    /// Writing the .zip.
    Write(std::io::Error),
}

impl fmt::Display for BackupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyExists(path) => write!(f, "{} already exists", path.display()),
            Self::CreateFolder(path, e) => write!(f, "could not create {}: {e}", path.display()),
            Self::Database(e) => write!(f, "backup failed: {e}"),
            Self::Write(e) => write!(f, "could not write the backup: {e}"),
        }
    }
}

impl std::error::Error for BackupError {}

/// Write a consistent copy of the live database to `target`.
pub async fn copy_database(pool: &SqlitePool, target: &Path) -> Result<(), BackupError> {
    if target.exists() {
        return Err(BackupError::AlreadyExists(target.to_path_buf()));
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| BackupError::CreateFolder(parent.to_path_buf(), e))?;
    }

    sqlx::query("VACUUM INTO ?")
        .bind(target.to_string_lossy().as_ref())
        .execute(pool)
        .await
        .map_err(BackupError::Database)?;
    Ok(())
}

/// Default path for a backup taken now, e.g. `data/backups/bloogla-20261002-101500.db`.
fn timestamped_path(prefix: &str) -> PathBuf {
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    PathBuf::from(BACKUP_DIR).join(format!("{prefix}bloogla-{stamp}.db"))
}

/// A path for a .zip that is sent somewhere and then deleted. Random, so two
/// people asking in the same second don't get each other's file.
pub fn temporary_archive_path(kind: &str) -> PathBuf {
    let random = crate::app::security::random_hex(8);
    PathBuf::from(BACKUP_DIR).join(format!("{kind}-{random}.zip"))
}

/// Bloogla 1.0 turned daily backups off with `BLOOGLA_AUTO_BACKUP=false`;
/// now it's a checkbox in Settings → Backup. Called on start with that
/// variable's value: if it says off and the checkbox was never saved, save
/// the checkbox as off, so updating doesn't quietly turn backups back on.
pub async fn migrate_auto_backup_variable(pool: &SqlitePool, old_variable: Option<String>) {
    if !matches!(old_variable.as_deref(), Some("false" | "0" | "no")) {
        return;
    }
    // `OR IGNORE`: a choice already saved in the admin wins.
    let saved =
        sqlx::query("INSERT OR IGNORE INTO settings (key, value) VALUES ('auto_backup', 'false')")
            .execute(pool)
            .await;
    match saved {
        Ok(_) => crate::db::settings::invalidate(),
        Err(e) => tracing::error!("Could not keep BLOOGLA_AUTO_BACKUP=false: {e}"),
    }
}

/// Take an automatic backup if the newest one is a day old, keeping the
/// newest [`KEEP_AUTOMATIC`]. Called hourly, so frequent restarts don't
/// replace older backups with near copies.
pub async fn run_daily_backup(pool: &SqlitePool) {
    let due = newest_automatic_backup_age().is_none_or(|age| age >= DAY);
    if !due {
        return;
    }
    match copy_database(pool, &timestamped_path(AUTOMATIC_PREFIX)).await {
        Ok(()) => {
            console::activity_t(ActivityKind::Done, "Daily backup saved.");
            prune(&list_automatic_backups(), KEEP_AUTOMATIC);
        }
        Err(e) => tracing::error!("Automatic backup failed: {e}"),
    }
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Save a copy of the database before an update changes it, in `backups/`
/// inside `data` (the folder the database is in), so the update can be undone.
pub async fn backup_before_update(pool: &SqlitePool, data: &Path) -> Result<(), BackupError> {
    let folder = data.join("backups");
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let copy = folder.join(format!("{BEFORE_UPDATE_PREFIX}{stamp}.db"));
    copy_database(pool, &copy).await?;
    prune(
        &list_backups(&folder, BEFORE_UPDATE_PREFIX),
        KEEP_BEFORE_UPDATE,
    );
    Ok(())
}

/// The newest copy made by [`backup_before_update`].
pub fn find_backup_before_update(data: &Path) -> Option<PathBuf> {
    list_backups(&data.join("backups"), BEFORE_UPDATE_PREFIX).pop()
}

fn list_automatic_backups() -> Vec<PathBuf> {
    list_backups(Path::new(BACKUP_DIR), AUTOMATIC_PREFIX)
}

/// Backups in `folder` whose name starts with `prefix`, oldest first
/// (timestamped names sort chronologically).
fn list_backups(folder: &Path, prefix: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut backups: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(prefix) && n.ends_with(".db"))
        })
        .collect();
    backups.sort();
    backups
}

fn newest_automatic_backup_age() -> Option<Duration> {
    last_automatic_backup_time()?.elapsed().ok()
}

/// When the newest daily backup was saved, for the Dashboard's site health.
pub fn last_automatic_backup_time() -> Option<std::time::SystemTime> {
    let newest = list_automatic_backups().pop()?;
    std::fs::metadata(newest).ok()?.modified().ok()
}

/// Delete the oldest of `backups` (sorted oldest first), keeping `keep`.
fn prune(backups: &[PathBuf], keep: usize) {
    let excess = backups.len().saturating_sub(keep);
    for old in &backups[..excess] {
        if let Err(e) = std::fs::remove_file(old) {
            tracing::error!("Could not delete old backup {}: {e}", old.display());
        }
    }
}

/// Make a .zip with a fresh copy of the database (`data/bloogla.db`) and
/// every uploaded file (`uploads/...`) at `archive`.
///
/// The paths inside are the ones Bloogla reads, so unpacking it into the
/// folder Bloogla runs in (or restoring it in Settings → Backup) gives the
/// site back. Used for downloads and for the copy saved before a restore.
pub async fn write_backup(
    pool: &SqlitePool,
    uploads: &Path,
    archive: &Path,
) -> Result<(), BackupError> {
    let database = archive.with_extension("db");
    copy_database(pool, &database).await?;
    let uploads = uploads.to_path_buf();
    let (db, zip) = (database.clone(), archive.to_path_buf());
    let result = tokio::task::spawn_blocking(move || write_archive(&db, &uploads, &zip))
        .await
        // The task crashed: the same as a file that couldn't be written.
        .unwrap_or_else(|e| Err(e.into()))
        .map_err(BackupError::Write);
    let _ = std::fs::remove_file(&database);
    if result.is_err() {
        let _ = std::fs::remove_file(archive);
    }
    result
}

/// Back up the whole site in `folder` before something that can't be undone,
/// to `data/backups/before-<action>-<time>.zip`. Gives back where it is.
pub async fn write_backup_before(
    action: &str,
    pool: &SqlitePool,
    folder: &Path,
) -> Result<PathBuf, BackupError> {
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let archive = folder
        .join(BACKUP_DIR)
        .join(format!("before-{action}-{stamp}.zip"));
    write_backup(pool, &folder.join("uploads"), &archive).await?;
    Ok(archive)
}

/// [`write_backup`] to a new file in `data/backups/`, for downloading. The
/// caller sends it and deletes it.
pub async fn create_download(pool: &SqlitePool, uploads: &Path) -> Result<PathBuf, BackupError> {
    let archive = temporary_archive_path("download");
    write_backup(pool, uploads, &archive).await?;
    Ok(archive)
}

fn write_archive(database: &Path, uploads: &Path, archive: &Path) -> std::io::Result<()> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let file = std::fs::File::create(archive)?;
    let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let mut add = |name: &str, path: &Path| -> std::io::Result<()> {
        let size = std::fs::metadata(path)?.len();
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .large_file(size >= u64::from(u32::MAX));
        zip.start_file(name, options)?;
        let mut source = std::fs::File::open(path)?;
        std::io::copy(&mut source, &mut zip)?;
        Ok(())
    };

    add("data/bloogla.db", database)?;
    if let Ok(entries) = std::fs::read_dir(uploads) {
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        files.sort();
        for path in files {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                add(&format!("uploads/{name}"), &path)?;
            }
        }
    }
    zip.finish()?.flush()
}
