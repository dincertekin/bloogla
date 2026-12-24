//! Creating and updating posts, with their revisions, addresses, tags and
//! categories.

use std::fmt;

use sqlx::{SqliteConnection, SqlitePool};

use super::is_live;
use super::{POST_SELECT, PUBLIC_POST_FILTER};
use crate::app::models::{CurrentUser, Post, PostForm};
use crate::content::text::{collapse_whitespace, slugify};
use crate::db::{tags, unwrap_or_log};

/// Revisions kept per post; older ones are deleted.
const MAX_REVISIONS: i64 = 25;

/// Slugs that would be hidden by built-in routes if used for a page.
const RESERVED_SLUGS: &[&str] = &[
    "admin",
    "api",
    // The list of posts when a page is the home page.
    "blog",
    "health",
    "post",
    "search",
    "setup",
    "static",
    "tag",
    "theme-assets",
    "uploads",
];

/// Where an old address leads now.
#[derive(sqlx::FromRow)]
pub struct MovedPost {
    pub slug: String,
    pub is_page: bool,
}

/// The public post or page that used to have this address.
pub async fn find_moved_slug(pool: &SqlitePool, old_slug: &str) -> Option<MovedPost> {
    unwrap_or_log(
        sqlx::query_as(&format!(
            "SELECT slug, is_page FROM posts
             WHERE id = (SELECT post_id FROM slug_redirects WHERE old_slug = ?)
               AND {PUBLIC_POST_FILTER}"
        ))
        .bind(old_slug)
        .fetch_optional(pool)
        .await,
        "slug redirect lookup",
    )
}

/// An earlier version in the editor's list.
#[derive(sqlx::FromRow)]
pub struct RevisionSummary {
    pub id: i64,
    pub saved_at: String,
}

/// The 10 newest saved versions of a post.
pub async fn list_revisions(pool: &SqlitePool, post_id: i64) -> Vec<RevisionSummary> {
    unwrap_or_log(
        sqlx::query_as(
            "SELECT id, saved_at FROM post_revisions WHERE post_id = ?
             ORDER BY id DESC LIMIT 10",
        )
        .bind(post_id)
        .fetch_all(pool)
        .await,
        "list revisions",
    )
}

/// An earlier version of a post, to restore in the editor.
#[derive(sqlx::FromRow, serde::Serialize)]
pub struct Revision {
    pub title: String,
    pub content: String,
}

pub async fn find_revision(pool: &SqlitePool, post_id: i64, id: i64) -> Option<Revision> {
    unwrap_or_log(
        sqlx::query_as("SELECT title, content FROM post_revisions WHERE id = ? AND post_id = ?")
            .bind(id)
            .bind(post_id)
            .fetch_optional(pool)
            .await,
        "load revision",
    )
}

/// Make `old_slug` lead to post `id` (unless it already leads somewhere).
pub async fn add_old_slug(pool: &SqlitePool, old_slug: &str, id: i64) {
    let _ = sqlx::query("INSERT OR IGNORE INTO slug_redirects (old_slug, post_id) VALUES (?, ?)")
        .bind(old_slug)
        .bind(id)
        .execute(pool)
        .await;
}

/// Why saving a post failed.
#[derive(Debug, PartialEq)]
pub enum PostError {
    NotFound,
    Forbidden,
    MissingTitle,
    /// Someone else saved the post after it was opened in the editor.
    Changed,
    Database,
}

impl fmt::Display for PostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotFound => "the post doesn't exist",
            Self::Forbidden => "this person may not change the post",
            Self::MissingTitle => "the post has no title",
            Self::Changed => "the post was changed by someone else",
            Self::Database => "database error",
        })
    }
}

impl std::error::Error for PostError {}

pub(super) fn database_error(context: &str, e: sqlx::Error) -> PostError {
    tracing::error!("Database error ({context}): {e}");
    PostError::Database
}

/// Create a post or page written by `me`. Returns the new id.
pub async fn create(
    pool: &SqlitePool,
    me: &CurrentUser,
    is_page: bool,
    form: &PostForm,
) -> Result<i64, PostError> {
    if is_page && !me.can_edit_all() {
        return Err(PostError::Forbidden);
    }
    let title = collapse_whitespace(&form.title);
    if title.is_empty() {
        return Err(PostError::MissingTitle);
    }

    let tz = crate::db::settings::load(pool).await.timezone;

    // Everything is saved together, or nothing is.
    let mut tx = begin_immediate(pool).await?;
    let slug_source = match form.slug.as_deref().map(str::trim) {
        Some(custom) if !custom.is_empty() => custom,
        _ => title.as_str(),
    };
    let slug = unique_slug(&mut tx, slug_source, None)
        .await
        .map_err(|e| database_error("generate slug", e))?;
    let author_id = resolve_author(&mut tx, me, form, Some(me.id))
        .await
        .map_err(|e| database_error("find author", e))?;
    let post = form.to_post(0, is_page, author_id, slug, tz);
    let id = sqlx::query(
        "INSERT INTO posts (title, slug, content, cover_image, status, published_at, is_page,
                            author_id, summary)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&title)
    .bind(&post.slug)
    .bind(&post.content)
    .bind(&post.cover_image)
    .bind(&post.status)
    .bind(&post.published_at)
    .bind(post.is_page)
    .bind(post.author_id)
    .bind(&post.summary)
    .execute(&mut *tx)
    .await
    .map_err(|e| database_error("insert post", e))?
    .last_insert_rowid();

    save_tags_and_categories(&mut tx, id, form)
        .await
        .map_err(|e| database_error("save tags and categories", e))?;
    tx.commit()
        .await
        .map_err(|e| database_error("save post", e))?;
    Ok(id)
}

/// Save changes to a post `me` may edit, keeping the previous version as a
/// revision and redirecting the old address if the slug changed.
///
/// Refused with [`PostError::Changed`] when someone else saved the post
/// after `form` was opened, so nobody's work is replaced unnoticed.
pub async fn update(
    pool: &SqlitePool,
    me: &CurrentUser,
    id: i64,
    form: &PostForm,
) -> Result<(), PostError> {
    let tz = crate::db::settings::load(pool).await.timezone;

    // Everything is saved together, or nothing is. Other saves wait until
    // this one is done, so what's read here can't change before it's written.
    let mut tx = begin_immediate(pool).await?;
    let existing: Option<Post> = sqlx::query_as(&format!("{POST_SELECT} WHERE id = ?"))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| database_error("load post", e))?;
    let existing = existing.ok_or(PostError::NotFound)?;
    let was_public = is_live(&existing);
    let (old_slug, old_title, old_content) = (existing.slug, existing.title, existing.content);
    let (is_page, author_id) = (existing.is_page, existing.author_id);
    if !me.can_edit(author_id, is_page) {
        return Err(PostError::Forbidden);
    }
    let title = collapse_whitespace(&form.title);
    if title.is_empty() {
        return Err(PostError::MissingTitle);
    }
    if form
        .version
        .is_some_and(|opened| opened != existing.version)
    {
        return Err(PostError::Changed);
    }

    // The URL only changes when the slug is edited, so links keep working.
    let slug = match form.slug.as_deref().map(str::trim) {
        Some(custom) if !custom.is_empty() && custom != old_slug => {
            unique_slug(&mut tx, custom, Some(id))
                .await
                .map_err(|e| database_error("generate slug", e))?
        }
        _ => old_slug.clone(),
    };

    let author_id = resolve_author(&mut tx, me, form, author_id)
        .await
        .map_err(|e| database_error("find author", e))?;
    let post = form.to_post(id, is_page, author_id, slug, tz);
    if old_title != title || old_content != post.content {
        save_revision(&mut tx, id, &old_title, &old_content)
            .await
            .map_err(|e| database_error("save revision", e))?;
    }

    sqlx::query(
        "UPDATE posts SET title = ?, slug = ?, content = ?, cover_image = ?, status = ?,
                published_at = ?, author_id = ?, summary = ?, version = version + 1,
                updated_at = CASE WHEN ? THEN CURRENT_TIMESTAMP WHEN ? THEN NULL
                                  ELSE updated_at END
         WHERE id = ?",
    )
    .bind(&title)
    .bind(&post.slug)
    .bind(&post.content)
    .bind(&post.cover_image)
    .bind(&post.status)
    .bind(&post.published_at)
    .bind(post.author_id)
    .bind(&post.summary)
    // Only something readers could already see can be an update.
    .bind(form.mark_updated.is_some() && was_public)
    .bind(form.remove_updated.is_some())
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(|e| database_error("update post", e))?;

    if post.slug != old_slug {
        save_old_slug(&mut tx, id, &old_slug, &post.slug)
            .await
            .map_err(|e| database_error("redirect old address", e))?;
    }
    save_tags_and_categories(&mut tx, id, form)
        .await
        .map_err(|e| database_error("save tags and categories", e))?;
    tx.commit()
        .await
        .map_err(|e| database_error("save post", e))
}

/// Start saving a post. `IMMEDIATE` makes a second save wait here for the
/// first one, instead of failing halfway.
async fn begin_immediate(
    pool: &SqlitePool,
) -> Result<sqlx::Transaction<'static, sqlx::Sqlite>, PostError> {
    pool.begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| database_error("start saving", e))
}

/// Who a post is by: the person an admin or editor chose, if they still
/// have an account, or else `current`.
async fn resolve_author(
    connection: &mut SqliteConnection,
    me: &CurrentUser,
    form: &PostForm,
    current: Option<i64>,
) -> Result<Option<i64>, sqlx::Error> {
    if !me.can_edit_all() {
        return Ok(current);
    }
    let chosen: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE id = ?")
        .bind(form.author_id)
        .fetch_optional(connection)
        .await?;
    Ok(chosen.or(current))
}

async fn save_old_slug(
    connection: &mut SqliteConnection,
    id: i64,
    old_slug: &str,
    new_slug: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM slug_redirects WHERE old_slug = ?")
        .bind(new_slug)
        .execute(&mut *connection)
        .await?;
    sqlx::query(
        "INSERT INTO slug_redirects (old_slug, post_id) VALUES (?, ?)
         ON CONFLICT(old_slug) DO UPDATE SET post_id = excluded.post_id",
    )
    .bind(old_slug)
    .bind(id)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

async fn save_tags_and_categories(
    connection: &mut SqliteConnection,
    id: i64,
    form: &PostForm,
) -> Result<(), sqlx::Error> {
    let tag_ids = tags::create_missing(connection, &form.tag_ids, &form.new_tags).await?;
    tags::set_for_post(connection, id, &tag_ids).await?;
    crate::db::categories::set_for_post(connection, id, &form.category_ids).await
}

/// Keep the version of a post that is about to be overwritten.
async fn save_revision(
    connection: &mut SqliteConnection,
    post_id: i64,
    title: &str,
    content: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO post_revisions (post_id, title, content) VALUES (?, ?, ?)")
        .bind(post_id)
        .bind(title)
        .bind(content)
        .execute(&mut *connection)
        .await?;
    sqlx::query(
        "DELETE FROM post_revisions WHERE post_id = ? AND id NOT IN
           (SELECT id FROM post_revisions WHERE post_id = ? ORDER BY id DESC LIMIT ?)",
    )
    .bind(post_id)
    .bind(post_id)
    .bind(MAX_REVISIONS)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// A slug for `text` that no other post uses, adding `-2`, `-3`... if needed.
pub async fn unique_slug(
    connection: &mut SqliteConnection,
    text: &str,
    exclude_id: Option<i64>,
) -> Result<String, sqlx::Error> {
    let base = slugify(text);
    let mut candidate = base.clone();
    let mut counter = 2;

    loop {
        let exists: Option<i64> =
            sqlx::query_scalar("SELECT id FROM posts WHERE slug = ? AND (? IS NULL OR id != ?)")
                .bind(&candidate)
                .bind(exclude_id)
                .bind(exclude_id)
                .fetch_optional(&mut *connection)
                .await?;

        if exists.is_none() && !RESERVED_SLUGS.contains(&candidate.as_str()) {
            return Ok(candidate);
        }
        candidate = format!("{base}-{counter}");
        counter += 1;
    }
}
