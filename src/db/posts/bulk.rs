//! Changes to several posts at once: publishing them, and the trash.

use sqlx::SqlitePool;

use super::save::{PostError, database_error};
use super::{can_edit_post, find_owner};
use crate::app::models::CurrentUser;

// ---- The trash, and changing many posts at once ----
// Each of these takes a list of posts (one, or the ones ticked in the list)
// and changes only those `me` may edit; it gives back how many changed.

/// Of `ids`, the posts and pages `me` may change.
async fn filter_editable(pool: &SqlitePool, me: &CurrentUser, ids: &[i64]) -> Vec<i64> {
    let mut allowed = Vec::new();
    for &id in ids {
        if can_edit_post(pool, me, id).await && !allowed.contains(&id) {
            allowed.push(id);
        }
    }
    allowed
}

/// Run `sql` (with one `?` for the id) for each post `me` may change.
async fn update_each(
    pool: &SqlitePool,
    me: &CurrentUser,
    ids: &[i64],
    sql: &str,
    context: &str,
) -> Result<u64, PostError> {
    let allowed = filter_editable(pool, me, ids).await;
    if allowed.is_empty() {
        // One post asked for: say whether it's missing or someone else's.
        return match ids {
            [id] if find_owner(pool, *id).await.is_some() => Err(PostError::Forbidden),
            _ => Err(PostError::NotFound),
        };
    }
    let mut changed = 0;
    for id in allowed {
        changed += sqlx::query(sql)
            .bind(id)
            .execute(pool)
            .await
            .map_err(|e| database_error(context, e))?
            .rows_affected();
    }
    Ok(changed)
}

/// Move posts to the trash: off the site, and back with [`restore`].
pub async fn move_to_trash(
    pool: &SqlitePool,
    me: &CurrentUser,
    ids: &[i64],
) -> Result<u64, PostError> {
    let sql = "UPDATE posts SET trashed_at = CURRENT_TIMESTAMP WHERE id = ? AND trashed_at IS NULL";
    update_each(pool, me, ids, sql, "move to trash").await
}

/// Take posts out of the trash, as they were before.
pub async fn restore(pool: &SqlitePool, me: &CurrentUser, ids: &[i64]) -> Result<u64, PostError> {
    let sql = "UPDATE posts SET trashed_at = NULL WHERE id = ? AND trashed_at IS NOT NULL";
    update_each(pool, me, ids, sql, "restore from trash").await
}

/// Delete posts in the trash for good (posts not in the trash stay).
pub async fn delete_trashed(
    pool: &SqlitePool,
    me: &CurrentUser,
    ids: &[i64],
) -> Result<u64, PostError> {
    let sql = "DELETE FROM posts WHERE id = ? AND trashed_at IS NOT NULL";
    update_each(pool, me, ids, sql, "delete post").await
}

/// Publish posts. A draft dated in the past gets today's date, so it shows
/// up as new instead of hidden among old posts; one dated in the future is
/// scheduled for then.
pub async fn publish(pool: &SqlitePool, me: &CurrentUser, ids: &[i64]) -> Result<u64, PostError> {
    let sql = "UPDATE posts SET
           published_at = CASE WHEN status = 'draft' AND datetime(published_at) <= datetime('now')
                               THEN datetime('now') ELSE published_at END,
           status = CASE WHEN datetime(published_at) > datetime('now')
                         THEN 'scheduled' ELSE 'published' END,
           version = version + 1
         WHERE id = ? AND trashed_at IS NULL";
    update_each(pool, me, ids, sql, "publish").await
}

/// Make posts drafts (off the site until published again).
pub async fn unpublish(pool: &SqlitePool, me: &CurrentUser, ids: &[i64]) -> Result<u64, PostError> {
    let sql = "UPDATE posts SET status = 'draft', version = version + 1
         WHERE id = ? AND trashed_at IS NULL";
    update_each(pool, me, ids, sql, "make draft").await
}

/// Delete everything in the posts' (or pages') trash that `me` may change.
pub async fn empty_trash(
    pool: &SqlitePool,
    me: &CurrentUser,
    is_page: bool,
) -> Result<u64, PostError> {
    sqlx::query(
        "DELETE FROM posts WHERE trashed_at IS NOT NULL AND is_page = ? AND (? OR author_id = ?)",
    )
    .bind(is_page)
    .bind(me.can_edit_all())
    .bind(me.id)
    .execute(pool)
    .await
    .map(|done| done.rows_affected())
    .map_err(|e| database_error("empty trash", e))
}

/// How long posts stay in the trash before they're deleted by themselves.
pub const TRASH_DAYS: i64 = 30;

/// Delete posts that have been in the trash longer than [`TRASH_DAYS`]
/// (run by the hourly housekeeping).
pub async fn purge_old_trash(pool: &SqlitePool) {
    let deleted = sqlx::query("DELETE FROM posts WHERE trashed_at <= datetime('now', ?)")
        .bind(format!("-{TRASH_DAYS} days"))
        .execute(pool)
        .await;
    match deleted {
        Ok(done) if done.rows_affected() > 0 => {
            tracing::info!(
                "Deleted {} posts that were in the trash for {TRASH_DAYS} days",
                done.rows_affected()
            );
        }
        Ok(_) => {}
        Err(e) => tracing::error!("Couldn't empty old trash: {e}"),
    }
}
