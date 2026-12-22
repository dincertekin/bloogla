//! Posts and pages: finding them, saving them (with revisions and redirects
//! for changed URLs) and deleting them.
//!
//! Pages are rows in the same `posts` table with `is_page = 1`.
//!
//! The admin editor saves through [`create`] and [`update`], which also hold
//! the rules about who may change what.

use crate::app::models::{CurrentUser, Post, PostForm};
use crate::content::text::{one_line, slugify};
use crate::db::{or_log, tags};

use sqlx::{SqliteConnection, SqlitePool};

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

/// Newest first, the way `idx_posts_listed` is sorted, so a page of posts
/// reads only its own few posts instead of sorting them all first. The id
/// puts posts published at the same moment in a fixed order.
const NEWEST_FIRST: &str = "ORDER BY datetime(published_at) DESC, id DESC";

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

/// A post or page in any status.
pub async fn find(pool: &SqlitePool, id: i64) -> Option<Post> {
    or_log(
        sqlx::query_as::<_, Post>(&format!("{POST_SELECT} WHERE id = ?"))
            .bind(id)
            .fetch_optional(pool)
            .await,
        "find post",
    )
}

/// A post or page visitors may see.
pub async fn find_public(pool: &SqlitePool, slug: &str, is_page: bool) -> Option<Post> {
    or_log(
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
    or_log(
        sqlx::query_as::<_, Post>(&format!(
            "{POST_SELECT} WHERE id = ? AND is_page = 1 AND {PUBLIC_POST_FILTER}"
        ))
        .bind(id)
        .fetch_optional(pool)
        .await,
        "find home page",
    )
}

/// A link to another post, for "Previous post" and "Next post".
#[derive(Debug, serde::Serialize)]
pub struct PostLink {
    pub title: String,
    pub url: String,
}

/// The listed posts just before (older) and after (newer) `post`, by publish
/// date; the id breaks ties between posts published at the same moment.
pub async fn neighbours(pool: &SqlitePool, post: &Post) -> (Option<PostLink>, Option<PostLink>) {
    let mut links = Vec::new();
    for newer in [false, true] {
        let row: Option<(String, String)> = or_log(
            sqlx::query_as(&neighbour_query(newer))
                .bind(&post.published_at)
                .bind(&post.published_at)
                .bind(post.id)
                .fetch_optional(pool)
                .await,
            "find neighbouring post",
        );
        links.push(row.map(|(title, slug)| PostLink {
            title,
            url: crate::server::routes::post_path(&slug, false),
        }));
    }
    let next = links.pop().flatten();
    let previous = links.pop().flatten();
    (previous, next)
}

/// The query for the newer (or older) post next to one: its publish date
/// twice, then its id. Written exactly like `idx_posts_listed`
/// (`datetime(published_at)`), so SQLite reads only that small index.
pub(crate) fn neighbour_query(newer: bool) -> String {
    let (compare, order) = if newer { (">", "ASC") } else { ("<", "DESC") };
    format!(
        "SELECT title, slug FROM posts WHERE {LISTED_POST_FILTER}
           AND (datetime(published_at) {compare} datetime(?)
                OR (datetime(published_at) = datetime(?) AND id {compare} ?))
         ORDER BY datetime(published_at) {order}, id {order} LIMIT 1"
    )
}

/// Tags and categories of a post that [`related`] looks at, at most, and the
/// posts it considers from each. They keep it quick on a site with thousands
/// of posts in one category.
const RELATED_TERMS: usize = 20;
const RELATED_FROM_EACH: i64 = 50;

/// Other listed posts that share the most tags and categories with `post`
/// (which has its own loaded), the newest first among equals.
pub async fn related(pool: &SqlitePool, post: &Post, limit: i64) -> Vec<PostLink> {
    let tags = post.tags.iter().map(|tag| ("post_tags", "tag_id", tag.id));
    let categories = post
        .categories
        .iter()
        .map(|category| ("post_categories", "category_id", category.id));
    // Each of these reads only the newest few rows of an index. The ids come
    // from the database, so they're safe to write into the query.
    let sources: Vec<String> = categories
        .chain(tags)
        .take(RELATED_TERMS)
        .map(|(table, column, id)| {
            format!(
                "SELECT * FROM (SELECT post_id FROM {table} WHERE {column} = {id}
                 ORDER BY post_id DESC LIMIT {RELATED_FROM_EACH})"
            )
        })
        .collect();
    if sources.is_empty() {
        return Vec::new();
    }
    let rows: Vec<(String, String)> = or_log(
        sqlx::query_as(&format!(
            "SELECT title, slug FROM posts
             JOIN (SELECT post_id, COUNT(*) AS shared FROM ({}) GROUP BY post_id) ON post_id = id
             WHERE {LISTED_POST_FILTER} AND id != ?
             ORDER BY shared DESC, datetime(published_at) DESC, id DESC LIMIT ?",
            sources.join(" UNION ALL ")
        ))
        .bind(post.id)
        .bind(limit)
        .fetch_all(pool)
        .await,
        "related posts",
    );
    rows.into_iter()
        .map(|(title, slug)| PostLink {
            title,
            url: crate::server::routes::post_path(&slug, false),
        })
        .collect()
}

/// Pages visitors may see, for the menu editor in Settings:
/// in the order they were published (oldest first), so a new page goes last.
pub async fn public_pages(pool: &SqlitePool) -> Vec<Post> {
    or_log(
        sqlx::query_as::<_, Post>(&format!(
            "{POST_SELECT} WHERE is_page = 1 AND {PUBLIC_POST_FILTER}
             ORDER BY published_at, title COLLATE NOCASE"
        ))
        .fetch_all(pool)
        .await,
        "list public pages",
    )
}

/// Every post (or every page) in the admin lists, newest first, trash
/// included. People who may only edit their own get only theirs.
pub async fn for_admin_list(pool: &SqlitePool, me: &CurrentUser, is_page: bool) -> Vec<Post> {
    or_log(
        sqlx::query_as::<_, Post>(&format!(
            "{POST_SELECT} WHERE is_page = ? AND (? OR author_id = ?)
             ORDER BY published_at DESC, id DESC"
        ))
        .bind(is_page)
        .bind(me.can_edit_all())
        .bind(me.id)
        .fetch_all(pool)
        .await,
        "list posts",
    )
}

/// How many posts match `filter` (an SQL condition, with `binds` for its `?`s).
pub async fn count_where(pool: &SqlitePool, filter: &str, binds: &[&str]) -> i64 {
    let sql = format!("SELECT COUNT(*) FROM posts WHERE {filter}");
    let mut query = sqlx::query_scalar::<_, i64>(&sql);
    for bind in binds {
        query = query.bind(*bind);
    }
    or_log(query.fetch_one(pool).await, "count listing")
}

/// Posts matching `filter` (as in [`count_where`]), newest first: `limit`
/// of them, after skipping `offset`.
pub async fn list_where(
    pool: &SqlitePool,
    filter: &str,
    binds: &[&str],
    limit: i64,
    offset: i64,
) -> Vec<Post> {
    let sql = list_query(filter);
    let mut query = sqlx::query_as::<_, Post>(&sql);
    for bind in binds {
        query = query.bind(*bind);
    }
    or_log(
        query.bind(limit).bind(offset).fetch_all(pool).await,
        "fetch listing",
    )
}

/// The query behind [`list_where`]: its `?`s are the filter's, then the
/// limit and the offset.
pub(crate) fn list_query(filter: &str) -> String {
    format!("{POST_SELECT} WHERE {filter} {NEWEST_FIRST} LIMIT ? OFFSET ?")
}

/// The id of a public post (not a page) by its address.
pub async fn public_post_id(pool: &SqlitePool, slug: &str) -> Option<i64> {
    or_log(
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
pub async fn title_of(pool: &SqlitePool, id: i64) -> String {
    or_log(
        sqlx::query_scalar("SELECT title FROM posts WHERE id = ?")
            .bind(id)
            .fetch_optional(pool)
            .await,
        "post title",
    )
    .unwrap_or_default()
}

/// A public post or page that holds a contact form: `(slug, is_page, title)`.
pub async fn with_contact_form(pool: &SqlitePool, id: i64) -> Option<(String, bool, String)> {
    or_log(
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
    let found: Option<i64> = or_log(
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

/// Where an old address of a public post or page moved to:
/// `(current slug, is_page)`.
pub async fn moved_to(pool: &SqlitePool, old_slug: &str) -> Option<(String, bool)> {
    or_log(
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

/// The newest listed posts, for the RSS feed.
pub async fn newest_listed(pool: &SqlitePool, limit: i64) -> Vec<Post> {
    or_log(
        sqlx::query_as::<_, Post>(&format!(
            "{POST_SELECT} WHERE {LISTED_POST_FILTER} {NEWEST_FIRST} LIMIT ?"
        ))
        .bind(limit)
        .fetch_all(pool)
        .await,
        "rss posts",
    )
}

/// The newest listed posts with one tag, for that tag's feed.
pub async fn newest_listed_with_tag(pool: &SqlitePool, tag_id: i64, limit: i64) -> Vec<Post> {
    or_log(
        sqlx::query_as::<_, Post>(&format!(
            "{POST_SELECT} WHERE {LISTED_POST_FILTER}
               AND id IN (SELECT post_id FROM post_tags WHERE tag_id = ?)
             {NEWEST_FIRST} LIMIT ?"
        ))
        .bind(tag_id)
        .bind(limit)
        .fetch_all(pool)
        .await,
        "tag feed posts",
    )
}

/// The newest listed posts in one category, for that category's feed.
pub async fn newest_listed_in_category(
    pool: &SqlitePool,
    category_id: i64,
    limit: i64,
) -> Vec<Post> {
    or_log(
        sqlx::query_as::<_, Post>(&format!(
            "{POST_SELECT} WHERE {LISTED_POST_FILTER}
               AND id IN (SELECT post_id FROM post_categories WHERE category_id = ?)
             {NEWEST_FIRST} LIMIT ?"
        ))
        .bind(category_id)
        .bind(limit)
        .fetch_all(pool)
        .await,
        "category feed posts",
    )
}

/// Whether a post is to be emailed to subscribers (the editor's checkbox),
/// and whether it already was: `(ticked, sent)`.
pub async fn email_state(pool: &SqlitePool, id: i64) -> (bool, bool) {
    or_log(
        sqlx::query_as(
            "SELECT email_subscribers != 0, emailed_at IS NOT NULL FROM posts WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(pool)
        .await,
        "post email state",
    )
    .unwrap_or((false, false))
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
pub async fn due_for_subscribers(pool: &SqlitePool) -> Vec<Post> {
    or_log(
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
    or_log(result.map(|r| r.rows_affected() > 0), "mark post emailed")
}

/// Every listed post for the archive page, newest first:
/// `(title, slug, published_at)`. Only what the list shows is read.
pub async fn for_archive(pool: &SqlitePool) -> Vec<(String, String, String)> {
    or_log(
        sqlx::query_as(&format!(
            "SELECT title, slug, published_at FROM posts
             WHERE {LISTED_POST_FILTER} ORDER BY published_at DESC"
        ))
        .fetch_all(pool)
        .await,
        "archive posts",
    )
}

/// Every public post and page for the sitemap: `(id, slug, is_page, published_at)`.
pub async fn for_sitemap(pool: &SqlitePool) -> Vec<(i64, String, bool, String)> {
    or_log(
        sqlx::query_as(&format!(
            "SELECT id, slug, is_page, published_at FROM posts
             WHERE {PUBLIC_POST_FILTER} ORDER BY published_at DESC"
        ))
        .fetch_all(pool)
        .await,
        "sitemap posts",
    )
}

/// When posts were marked as updated, by id (only those that were), for the
/// sitemap.
pub async fn updated_dates(pool: &SqlitePool) -> std::collections::HashMap<i64, String> {
    let rows: Vec<(i64, String)> = or_log(
        sqlx::query_as("SELECT id, updated_at FROM posts WHERE updated_at IS NOT NULL")
            .fetch_all(pool)
            .await,
        "updated posts",
    );
    rows.into_iter().collect()
}

/// Posts published in the last two days, newest first, for Google News
/// (which only takes those, up to 1,000): title, slug and publish time.
pub async fn for_news_sitemap(pool: &SqlitePool) -> Vec<(String, String, String)> {
    or_log(
        sqlx::query_as(&format!(
            "SELECT title, slug, published_at FROM posts
             WHERE {LISTED_POST_FILTER}
               AND datetime(published_at) >= datetime('now', '-2 days')
             {NEWEST_FIRST} LIMIT 1000"
        ))
        .fetch_all(pool)
        .await,
        "news sitemap posts",
    )
}

/// Whether the owner wrote a post of their own. Sample posts are added at
/// setup, so a post written more than a few minutes after the first account
/// was made is theirs.
pub async fn owner_wrote_a_post(pool: &SqlitePool) -> bool {
    or_log(
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM posts WHERE is_page = 0
             AND created_at > (SELECT datetime(MIN(created_at), '+5 minutes') FROM users))",
        )
        .fetch_one(pool)
        .await,
        "checklist posts",
    )
}

/// The 10 newest saved versions of a post: `(revision id, saved at)`.
pub async fn revisions(pool: &SqlitePool, post_id: i64) -> Vec<(i64, String)> {
    or_log(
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

/// One saved version of a post: `(title, content)`.
pub async fn revision(pool: &SqlitePool, post_id: i64, id: i64) -> Option<(String, String)> {
    or_log(
        sqlx::query_as("SELECT title, content FROM post_revisions WHERE id = ? AND post_id = ?")
            .bind(id)
            .bind(post_id)
            .fetch_optional(pool)
            .await,
        "load revision",
    )
}

// ---- Private preview links ----

/// The code in a post's private preview link, if it's shared.
pub async fn preview_token(pool: &SqlitePool, id: i64) -> Option<String> {
    or_log(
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
    or_log(
        sqlx::query_as::<_, Post>(&format!(
            "{POST_SELECT} WHERE preview_token = ? AND trashed_at IS NULL"
        ))
        .bind(token)
        .fetch_optional(pool)
        .await,
        "find previewed post",
    )
}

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
pub async fn all_for_export(pool: &SqlitePool) -> Vec<ExportedPost> {
    or_log(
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

/// Make `old_slug` lead to post `id` (unless it already leads somewhere).
pub async fn add_old_slug(pool: &SqlitePool, old_slug: &str, id: i64) {
    let _ = sqlx::query("INSERT OR IGNORE INTO slug_redirects (old_slug, post_id) VALUES (?, ?)")
        .bind(old_slug)
        .bind(id)
        .execute(pool)
        .await;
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

/// Fill in `tags` and `categories` for several posts, with one query each.
pub async fn load_tags_and_categories(pool: &SqlitePool, posts: &mut [Post]) {
    let ids: Vec<i64> = posts.iter().map(|p| p.id).collect();
    let mut tag_map = tags::for_posts(pool, &ids).await;
    let mut category_map = crate::db::categories::for_posts(pool, &ids).await;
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

/// Why saving a post failed.
#[derive(Debug, PartialEq)]
pub enum SaveError {
    NotFound,
    Forbidden,
    MissingTitle,
    /// Someone else saved the post after it was opened in the editor.
    Changed,
    Database,
}

fn database_error(context: &str, e: sqlx::Error) -> SaveError {
    tracing::error!("Database error ({context}): {e}");
    SaveError::Database
}

/// Author and kind (`is_page`) of a post, if it exists.
pub async fn owner(pool: &SqlitePool, id: i64) -> Option<(Option<i64>, bool)> {
    or_log(
        sqlx::query_as("SELECT author_id, is_page FROM posts WHERE id = ?")
            .bind(id)
            .fetch_optional(pool)
            .await,
        "load post owner",
    )
}

/// Whether `me` may change the post with `id` (false if it doesn't exist).
pub async fn may_edit(pool: &SqlitePool, me: &CurrentUser, id: i64) -> bool {
    owner(pool, id)
        .await
        .is_some_and(|(author_id, is_page)| me.can_edit(author_id, is_page))
}

/// Create a post or page written by `me`. Returns the new id.
pub async fn create(
    pool: &SqlitePool,
    me: &CurrentUser,
    is_page: bool,
    form: &PostForm,
) -> Result<i64, SaveError> {
    if is_page && !me.can_edit_all() {
        return Err(SaveError::Forbidden);
    }
    let title = one_line(&form.title);
    if title.is_empty() {
        return Err(SaveError::MissingTitle);
    }

    let tz = crate::db::settings::load(pool).await.timezone;

    // Everything is saved together, or nothing is.
    let mut tx = start_saving(pool).await?;
    let slug_source = match form.slug.as_deref().map(str::trim) {
        Some(custom) if !custom.is_empty() => custom,
        _ => title.as_str(),
    };
    let slug = unique_slug(&mut tx, slug_source, None)
        .await
        .map_err(|e| database_error("generate slug", e))?;
    let author_id = chosen_author(&mut tx, me, form, Some(me.id))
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
/// Refused with [`SaveError::Changed`] when someone else saved the post
/// after `form` was opened, so nobody's work is replaced unnoticed.
pub async fn update(
    pool: &SqlitePool,
    me: &CurrentUser,
    id: i64,
    form: &PostForm,
) -> Result<(), SaveError> {
    let tz = crate::db::settings::load(pool).await.timezone;

    // Everything is saved together, or nothing is. Other saves wait until
    // this one is done, so what's read here can't change before it's written.
    let mut tx = start_saving(pool).await?;
    let existing: Option<Post> = sqlx::query_as(&format!("{POST_SELECT} WHERE id = ?"))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| database_error("load post", e))?;
    let existing = existing.ok_or(SaveError::NotFound)?;
    let was_public = is_live(&existing);
    let (old_slug, old_title, old_content) = (existing.slug, existing.title, existing.content);
    let (is_page, author_id) = (existing.is_page, existing.author_id);
    if !me.can_edit(author_id, is_page) {
        return Err(SaveError::Forbidden);
    }
    let title = one_line(&form.title);
    if title.is_empty() {
        return Err(SaveError::MissingTitle);
    }
    if form
        .version
        .is_some_and(|opened| opened != existing.version)
    {
        return Err(SaveError::Changed);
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

    let author_id = chosen_author(&mut tx, me, form, author_id)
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
        redirect_slug(&mut tx, id, &old_slug, &post.slug)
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
async fn start_saving(
    pool: &SqlitePool,
) -> Result<sqlx::Transaction<'static, sqlx::Sqlite>, SaveError> {
    pool.begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| database_error("start saving", e))
}

/// Who a post is by: the person an admin or editor chose, if they still
/// have an account, or else `current`.
async fn chosen_author(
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

async fn redirect_slug(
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
    let tag_ids = tags::with_new(connection, &form.tag_ids, &form.new_tags).await?;
    tags::set_for_post(connection, id, &tag_ids).await?;
    crate::db::categories::set_for_post(connection, id, &form.category_ids).await
}

// ---- The trash, and changing many posts at once ----
// Each of these takes a list of posts (one, or the ones ticked in the list)
// and changes only those `me` may edit; it gives back how many changed.

/// Of `ids`, the posts and pages `me` may change.
async fn editable(pool: &SqlitePool, me: &CurrentUser, ids: &[i64]) -> Vec<i64> {
    let mut allowed = Vec::new();
    for &id in ids {
        if may_edit(pool, me, id).await && !allowed.contains(&id) {
            allowed.push(id);
        }
    }
    allowed
}

/// Run `sql` (with one `?` for the id) for each post `me` may change.
async fn change_each(
    pool: &SqlitePool,
    me: &CurrentUser,
    ids: &[i64],
    sql: &str,
    context: &str,
) -> Result<u64, SaveError> {
    let allowed = editable(pool, me, ids).await;
    if allowed.is_empty() {
        // One post asked for: say whether it's missing or someone else's.
        return match ids {
            [id] if owner(pool, *id).await.is_some() => Err(SaveError::Forbidden),
            _ => Err(SaveError::NotFound),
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
) -> Result<u64, SaveError> {
    let sql = "UPDATE posts SET trashed_at = CURRENT_TIMESTAMP WHERE id = ? AND trashed_at IS NULL";
    change_each(pool, me, ids, sql, "move to trash").await
}

/// Take posts out of the trash, as they were before.
pub async fn restore(pool: &SqlitePool, me: &CurrentUser, ids: &[i64]) -> Result<u64, SaveError> {
    let sql = "UPDATE posts SET trashed_at = NULL WHERE id = ? AND trashed_at IS NOT NULL";
    change_each(pool, me, ids, sql, "restore from trash").await
}

/// Delete posts in the trash for good (posts not in the trash stay).
pub async fn delete_forever(
    pool: &SqlitePool,
    me: &CurrentUser,
    ids: &[i64],
) -> Result<u64, SaveError> {
    let sql = "DELETE FROM posts WHERE id = ? AND trashed_at IS NOT NULL";
    change_each(pool, me, ids, sql, "delete post").await
}

/// Publish posts. A draft dated in the past gets today's date, so it shows
/// up as new instead of hidden among old posts; one dated in the future is
/// scheduled for then.
pub async fn publish(pool: &SqlitePool, me: &CurrentUser, ids: &[i64]) -> Result<u64, SaveError> {
    let sql = "UPDATE posts SET
           published_at = CASE WHEN status = 'draft' AND datetime(published_at) <= datetime('now')
                               THEN datetime('now') ELSE published_at END,
           status = CASE WHEN datetime(published_at) > datetime('now')
                         THEN 'scheduled' ELSE 'published' END,
           version = version + 1
         WHERE id = ? AND trashed_at IS NULL";
    change_each(pool, me, ids, sql, "publish").await
}

/// Make posts drafts (off the site until published again).
pub async fn make_draft(
    pool: &SqlitePool,
    me: &CurrentUser,
    ids: &[i64],
) -> Result<u64, SaveError> {
    let sql = "UPDATE posts SET status = 'draft', version = version + 1
         WHERE id = ? AND trashed_at IS NULL";
    change_each(pool, me, ids, sql, "make draft").await
}

/// Delete everything in the posts' (or pages') trash that `me` may change.
pub async fn empty_trash(
    pool: &SqlitePool,
    me: &CurrentUser,
    is_page: bool,
) -> Result<u64, SaveError> {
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
pub async fn delete_old_trash(pool: &SqlitePool) {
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

/// Turn free text into a safe SQLite full-text (FTS5) query: every word must
/// appear, and each word also matches longer words starting with it
/// ("istan" → "istanbul").
///
/// Returns `None` when the text has no searchable words.
pub fn search_query(input: &str) -> Option<String> {
    let terms: Vec<String> = input
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(12)
        .map(|w| format!("\"{}\"*", w.to_lowercase()))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

#[cfg(test)]
mod tests {
    use super::search_query;

    #[test]
    fn search_query_quotes_words_and_drops_syntax() {
        assert_eq!(search_query("Rust  web"), Some("\"rust\"* \"web\"*".into()));
        assert_eq!(
            search_query("a\" OR b*"),
            Some("\"a\"* \"or\"* \"b\"*".into())
        );
        assert_eq!(search_query("!!! ---"), None);
    }
}
