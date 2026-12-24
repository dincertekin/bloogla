//! Every post for an export, and posts brought in by an import.

use sqlx::SqlitePool;

use crate::db::unwrap_or_log;

// ---- Import and export ----

/// A post or page as it's exported.
#[derive(sqlx::FromRow)]
pub struct ExportedPost {
    pub id: i64,
    pub title: String,
    pub slug: String,
    pub content: String,
    pub cover_image: Option<String>,
    pub status: String,
    pub published_at: String,
    pub is_page: bool,
    pub author_id: Option<i64>,
    pub summary: String,
    pub updated_at: Option<String>,
}

/// Every post and page outside the trash, drafts too, oldest first.
pub async fn list_for_export(pool: &SqlitePool) -> Vec<ExportedPost> {
    unwrap_or_log(
        sqlx::query_as(
            "SELECT id, title, slug, content, cover_image, status, published_at, is_page,
                    author_id, summary, updated_at
             FROM posts WHERE trashed_at IS NULL ORDER BY published_at",
        )
        .fetch_all(pool)
        .await,
        "load posts for export",
    )
}

/// A post or page brought in from another blog, saved as it was there.
pub struct ImportedPost<'a> {
    pub title: &'a str,
    pub slug: &'a str,
    pub content: &'a str,
    pub cover_image: Option<&'a str>,
    pub status: &'a str,
    pub published_at: &'a str,
    pub is_page: bool,
    pub author_id: i64,
    pub summary: &'a str,
}

/// Save an imported post or page and return its id.
pub async fn add_imported(pool: &SqlitePool, post: &ImportedPost<'_>) -> Result<i64, sqlx::Error> {
    let result = sqlx::query(
        "INSERT INTO posts (title, slug, content, cover_image, status, published_at, is_page,
                            author_id, summary)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(post.title)
    .bind(post.slug)
    .bind(post.content)
    .bind(post.cover_image)
    .bind(post.status)
    .bind(post.published_at)
    .bind(post.is_page)
    .bind(post.author_id)
    .bind(post.summary)
    .execute(pool)
    .await?;
    Ok(result.last_insert_rowid())
}

/// Replace a post's text and cover (after its images were copied).
pub async fn set_content_and_cover(pool: &SqlitePool, id: i64, content: &str, cover: Option<&str>) {
    let saved = sqlx::query("UPDATE posts SET content = ?, cover_image = ? WHERE id = ?")
        .bind(content)
        .bind(cover)
        .bind(id)
        .execute(pool)
        .await;
    if let Err(e) = saved {
        tracing::error!("Failed to save post {id}: {e}");
    }
}
