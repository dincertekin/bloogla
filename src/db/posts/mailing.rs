//! Which posts are emailed to subscribers, and which were sent already.

use sqlx::SqlitePool;

use super::{LISTED_POST_FILTER, POST_SELECT};
use crate::app::models::Post;
use crate::db::unwrap_or_log;

/// Where a post stands with being emailed to subscribers.
#[derive(Default, sqlx::FromRow)]
pub struct EmailState {
    /// The editor's checkbox is ticked.
    pub is_wanted: bool,
    pub is_sent: bool,
}

pub async fn email_state(pool: &SqlitePool, id: i64) -> EmailState {
    unwrap_or_log(
        sqlx::query_as(
            "SELECT email_subscribers != 0 AS is_wanted, emailed_at IS NOT NULL AS is_sent
             FROM posts WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(pool)
        .await,
        "post email state",
    )
    .unwrap_or_default()
}

/// Save the editor's "Email this post to subscribers" checkbox. A post
/// that was already sent, and a page, keep theirs.
pub async fn set_email_subscribers(pool: &SqlitePool, id: i64, ticked: bool) {
    let result = sqlx::query(
        "UPDATE posts SET email_subscribers = ? WHERE id = ? AND emailed_at IS NULL AND is_page = 0",
    )
    .bind(ticked)
    .bind(id)
    .execute(pool)
    .await;
    if let Err(e) = result {
        tracing::error!("Could not save the subscribers checkbox: {e}");
    }
}

/// Posts ticked for subscribers that are public now and weren't sent yet.
/// Only posts published in the last day: turning subscriptions on later
/// never sends old posts.
pub async fn list_due_for_subscribers(pool: &SqlitePool) -> Vec<Post> {
    unwrap_or_log(
        sqlx::query_as::<_, Post>(&format!(
            "{POST_SELECT} WHERE {LISTED_POST_FILTER}
               AND email_subscribers != 0 AND emailed_at IS NULL
               AND datetime(published_at) >= datetime('now', '-1 day')
             ORDER BY published_at"
        ))
        .fetch_all(pool)
        .await,
        "posts for subscribers",
    )
}

/// Mark a post as sent to subscribers. `false` when it already was, so a
/// post never goes out twice (even if two rounds overlap).
pub async fn mark_emailed(pool: &SqlitePool, id: i64) -> bool {
    let result = sqlx::query(
        "UPDATE posts SET emailed_at = CURRENT_TIMESTAMP WHERE id = ? AND emailed_at IS NULL",
    )
    .bind(id)
    .execute(pool)
    .await;
    unwrap_or_log(result.map(|r| r.rows_affected() > 0), "mark post emailed")
}
