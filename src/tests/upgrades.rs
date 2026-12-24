//! Opening a database from another version: a copy is saved before an update
//! changes it, sites from Windows open on Linux, and an older Bloogla says
//! plainly that it can't read a newer site.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha384};
use sqlx::SqlitePool;

/// The migrations 1.5.0 had; the ones after it are new in this update.
const LAST_IN_1_5: i64 = 20261220000001;

/// A folder for one test's `bloogla.db`.
fn new_folder() -> PathBuf {
    let name = format!(
        "bloogla-test-upgrade-{}",
        crate::app::security::random_hex(8)
    );
    let folder = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn address(folder: &Path) -> String {
    format!("sqlite://{}?mode=rwc", folder.join("bloogla.db").display())
}

/// A site as 1.5.0 left it, with one post. `windows` gives it the checksums
/// of the Windows program, which was built with `\r\n` line endings.
async fn site_from_1_5(folder: &Path, windows: bool) {
    let mut old = sqlx::migrate!("./migrations");
    old.migrations
        .to_mut()
        .retain(|migration| migration.version <= LAST_IN_1_5);
    let pool = SqlitePool::connect(&address(folder)).await.unwrap();
    old.run(&pool).await.unwrap();
    if windows {
        for migration in old.iter() {
            let sum = Sha384::digest(migration.sql.replace('\n', "\r\n").as_bytes());
            sqlx::query("UPDATE _sqlx_migrations SET checksum = ? WHERE version = ?")
                .bind(&sum[..])
                .bind(migration.version)
                .execute(&pool)
                .await
                .unwrap();
        }
    }
    sqlx::query("INSERT INTO posts (title, slug, content) VALUES ('Kept', 'kept', 'Text')")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
}

fn copies(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder.join("backups"))
        .map(|files| files.flatten().map(|file| file.path()).collect())
        .unwrap_or_default()
}

#[tokio::test]
async fn an_update_saves_a_copy_of_the_database_first() {
    let folder = new_folder();
    site_from_1_5(&folder, false).await;

    let updated = crate::db::connect(&address(&folder)).await.unwrap();
    let post = crate::db::posts::find(&updated, 1).await.unwrap();
    assert_eq!(post.title, "Kept");
    updated.close().await;

    // The copy is the database as 1.5.0 had it, so 1.5.0 can open it.
    let saved = copies(&folder);
    assert_eq!(saved.len(), 1, "{saved:?}");
    let copy = SqlitePool::connect(&format!("sqlite://{}", saved[0].display()))
        .await
        .unwrap();
    let newest: i64 = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
        .fetch_one(&copy)
        .await
        .unwrap();
    assert_eq!(newest, LAST_IN_1_5);
    let title: String = sqlx::query_scalar("SELECT title FROM posts")
        .fetch_one(&copy)
        .await
        .unwrap();
    assert_eq!(title, "Kept");
    copy.close().await;

    // An ordinary start changes nothing, so it makes no copy.
    crate::db::connect(&address(&folder))
        .await
        .unwrap()
        .close()
        .await;
    assert_eq!(copies(&folder).len(), 1);
    std::fs::remove_dir_all(&folder).ok();
}

#[tokio::test]
async fn a_new_site_makes_no_copy() {
    let folder = new_folder();
    crate::db::connect(&address(&folder))
        .await
        .unwrap()
        .close()
        .await;
    assert!(copies(&folder).is_empty());
    std::fs::remove_dir_all(&folder).ok();
}

#[tokio::test]
async fn a_site_from_the_windows_program_opens() {
    let folder = new_folder();
    site_from_1_5(&folder, true).await;
    let pool = crate::db::connect(&address(&folder)).await.unwrap();
    assert!(crate::db::posts::find(&pool, 1).await.is_some());
    pool.close().await;
    std::fs::remove_dir_all(&folder).ok();
}

#[tokio::test]
async fn an_older_program_explains_that_the_site_is_newer() {
    let folder = new_folder();
    site_from_1_5(&folder, false).await;
    let pool = crate::db::connect(&address(&folder)).await.unwrap();
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time)
         VALUES (99991231000000, 'from the future', 1, x'00', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;

    let message = crate::db::connect(&address(&folder))
        .await
        .unwrap_err()
        .to_string();
    assert!(message.contains("newer version of Bloogla"), "{message}");
    assert!(message.contains("before-update-"), "{message}");
    assert!(!message.contains("start again to create"), "{message}");
    std::fs::remove_dir_all(&folder).ok();
}
