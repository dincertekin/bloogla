//! Posts and pages: finding them, saving them (with revisions and redirects
//! for changed URLs) and deleting them.
//!
//! Pages are rows in the same `posts` table with `is_page = 1`.
//!
//! - `lists`: posts for listings, feeds, the archive and the sitemap
//! - `save`: creating and updating, which also hold the rules about who may
//!   change what
//! - `bulk`: publishing, trashing and deleting several posts at once
//! - `mailing`: which posts go to subscribers
//! - `transfer`: exporting posts and saving imported ones

mod bulk;
pub(crate) mod lists;
mod mailing;
mod save;
mod transfer;

pub use bulk::{
    TRASH_DAYS, delete_trashed, empty_trash, move_to_trash, publish, purge_old_trash, restore,
    unpublish,
};
pub use lists::{
    count_where, find_neighbours, find_related, list_for_admin, list_for_archive,
    list_for_news_sitemap, list_for_sitemap, list_newest, list_newest_in_category,
    list_newest_with_tag, list_public_pages, list_where, search_query, updated_dates,
};
pub use mailing::{email_state, list_due_for_subscribers, mark_emailed, set_email_subscribers};
pub use save::{
    PostError, add_old_slug, create, find_moved_slug, find_revision, list_revisions, unique_slug,
    update,
};
pub use transfer::{
    ExportedPost, ImportedPost, add_imported, list_for_export, set_content_and_cover,
};

use sqlx::SqlitePool;

use crate::app::models::{CurrentUser, Post};
use crate::db::{tags, unwrap_or_log};

/// Column list shared by every `Post` query. Keep in sync with the struct:
/// a missing column makes `FromRow` fail at runtime, not at compile time.
/// Cover image sizes come from the media library (for `/uploads/...` covers),
/// so themes can reserve the space before the image loads.
pub const POST_SELECT: &str = "SELECT id, title, slug, content, summary, cover_image,
        COALESCE((SELECT alt_text FROM media
                  WHERE media.filename = substr(posts.cover_image, 10)), '') AS cover_alt,
        (SELECT width FROM media WHERE media.filename = substr(posts.cover_image, 10)) AS cover_width,
        (SELECT height FROM media WHERE media.filename = substr(posts.cover_image, 10)) AS cover_height,
        (SELECT '/uploads/' || small_filename FROM media
         WHERE media.filename = substr(posts.cover_image, 10)) AS cover_small,
        (SELECT '/uploads/' || thumb_filename FROM media
         WHERE media.filename = substr(posts.cover_image, 10)) AS cover_thumb,
        COALESCE(views, 0) AS views, status, is_page, author_id,
        (SELECT NULLIF(name, '') FROM users WHERE users.id = posts.author_id) AS author_name,
        (SELECT slug FROM users WHERE users.id = posts.author_id AND name != '') AS author_slug,
        version, updated_at,
        COALESCE(published_at, CURRENT_TIMESTAMP) AS published_at,
        COALESCE(created_at, CURRENT_TIMESTAMP) AS created_at, trashed_at
    FROM posts";

/// Posts visitors may see: published or scheduled, with a publish date in the
/// past, and not in the trash.
pub const PUBLIC_POST_FILTER: &str = "status IN ('published', 'scheduled') \
    AND datetime(published_at) <= datetime('now') AND trashed_at IS NULL";

/// Public posts that appear in listings and feeds (standalone pages are excluded).
pub const LISTED_POST_FILTER: &str = "status IN ('published', 'scheduled') \
    AND datetime(published_at) <= datetime('now') AND trashed_at IS NULL AND is_page = 0";

/// A post or page in any status.
pub async fn find(pool: &SqlitePool, id: i64) -> Option<Post> {
    unwrap_or_log(
        sqlx::query_as::<_, Post>(&format!("{POST_SELECT} WHERE id = ?"))
            .bind(id)
            .fetch_optional(pool)
            .await,
        "find post",
    )
}

/// A post or page visitors may see.
pub async fn find_public(pool: &SqlitePool, slug: &str, is_page: bool) -> Option<Post> {
    unwrap_or_log(
        sqlx::query_as::<_, Post>(&format!(
            "{POST_SELECT} WHERE slug = ? AND is_page = ? AND {PUBLIC_POST_FILTER}"
        ))
        .bind(slug)
        .bind(is_page)
        .fetch_optional(pool)
        .await,
        "find public post",
    )
}

/// The page chosen as the home page, while it's published.
pub async fn find_public_page(pool: &SqlitePool, id: i64) -> Option<Post> {
    unwrap_or_log(
        sqlx::query_as::<_, Post>(&format!(
            "{POST_SELECT} WHERE id = ? AND is_page = 1 AND {PUBLIC_POST_FILTER}"
        ))
        .bind(id)
        .fetch_optional(pool)
        .await,
        "find home page",
    )
}

/// The id of a public post (not a page) by its address.
pub async fn find_public_post_id(pool: &SqlitePool, slug: &str) -> Option<i64> {
    unwrap_or_log(
        sqlx::query_scalar(&format!(
            "SELECT id FROM posts WHERE slug = ? AND is_page = 0 AND {PUBLIC_POST_FILTER}"
        ))
        .bind(slug)
        .fetch_optional(pool)
        .await,
        "find post",
    )
}

/// A post's title.
pub async fn find_title(pool: &SqlitePool, id: i64) -> String {
    unwrap_or_log(
        sqlx::query_scalar("SELECT title FROM posts WHERE id = ?")
            .bind(id)
            .fetch_optional(pool)
            .await,
        "post title",
    )
    .unwrap_or_default()
}

/// A public post or page that holds a contact form.
#[derive(sqlx::FromRow)]
pub struct ContactFormPage {
    pub slug: String,
    pub is_page: bool,
    pub title: String,
}

pub async fn find_contact_form_page(pool: &SqlitePool, id: i64) -> Option<ContactFormPage> {
    unwrap_or_log(
        sqlx::query_as(&format!(
            "SELECT slug, is_page, title FROM posts
             WHERE id = ? AND content LIKE '%[contact-form%' AND {PUBLIC_POST_FILTER}"
        ))
        .bind(id)
        .fetch_optional(pool)
        .await,
        "find the contact form's page",
    )
}

/// Whether a page (not in the trash) has this address.
pub async fn page_exists(pool: &SqlitePool, slug: &str) -> bool {
    let found: Option<i64> = unwrap_or_log(
        sqlx::query_scalar(
            "SELECT id FROM posts WHERE slug = ? AND is_page = 1 AND trashed_at IS NULL",
        )
        .bind(slug)
        .fetch_optional(pool)
        .await,
        "find a page",
    );
    found.is_some()
}

/// Whether the owner wrote a post of their own. Sample posts are added at
/// setup, so a post written more than a few minutes after the first account
/// was made is theirs.
pub async fn has_post_by_owner(pool: &SqlitePool) -> bool {
    unwrap_or_log(
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM posts WHERE is_page = 0
             AND created_at > (SELECT datetime(MIN(created_at), '+5 minutes') FROM users))",
        )
        .fetch_one(pool)
        .await,
        "checklist posts",
    )
}

// ---- Private preview links ----

/// The code in a post's private preview link, if it's shared.
pub async fn find_preview_token(pool: &SqlitePool, id: i64) -> Option<String> {
    unwrap_or_log(
        sqlx::query_scalar("SELECT preview_token FROM posts WHERE id = ?")
            .bind(id)
            .fetch_optional(pool)
            .await,
        "load preview link",
    )
    .flatten()
}

/// Share a post with a private link (`Some(code)`), or stop (`None`).
pub async fn set_preview_token(
    pool: &SqlitePool,
    id: i64,
    token: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE posts SET preview_token = ? WHERE id = ?")
        .bind(token)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// The post a private preview link shows (not one in the trash).
pub async fn find_by_preview_token(pool: &SqlitePool, token: &str) -> Option<Post> {
    unwrap_or_log(
        sqlx::query_as::<_, Post>(&format!(
            "{POST_SELECT} WHERE preview_token = ? AND trashed_at IS NULL"
        ))
        .bind(token)
        .fetch_optional(pool)
        .await,
        "find previewed post",
    )
}

/// Fill in `tags` and `categories` for several posts, with one query each.
pub async fn load_tags_and_categories(pool: &SqlitePool, posts: &mut [Post]) {
    let ids: Vec<i64> = posts.iter().map(|p| p.id).collect();
    let mut tag_map = tags::list_for_posts(pool, &ids).await;
    let mut category_map = crate::db::categories::list_for_posts(pool, &ids).await;
    for post in posts {
        post.tags = tag_map.remove(&post.id).unwrap_or_default();
        post.categories = category_map.remove(&post.id).unwrap_or_default();
    }
}

/// True when a post is visible to visitors right now.
pub fn is_live(post: &Post) -> bool {
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    post.status != "draft"
        && post.trashed_at.is_none()
        && post.published_at.replace('T', " ") <= now
}

/// What decides who may change a post.
#[derive(Default, sqlx::FromRow)]
pub struct PostOwner {
    pub author_id: Option<i64>,
    pub is_page: bool,
}

pub async fn find_owner(pool: &SqlitePool, id: i64) -> Option<PostOwner> {
    unwrap_or_log(
        sqlx::query_as("SELECT author_id, is_page FROM posts WHERE id = ?")
            .bind(id)
            .fetch_optional(pool)
            .await,
        "load post owner",
    )
}

/// Whether `me` may change the post with `id` (false if it doesn't exist).
pub async fn can_edit_post(pool: &SqlitePool, me: &CurrentUser, id: i64) -> bool {
    find_owner(pool, id)
        .await
        .is_some_and(|post| me.can_edit(post.author_id, post.is_page))
}
