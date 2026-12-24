//! Lists of posts: listings, feeds, the archive, the sitemap and search.

use sqlx::SqlitePool;

use super::{LISTED_POST_FILTER, POST_SELECT, PUBLIC_POST_FILTER};
use crate::app::models::{CurrentUser, Post};
use crate::db::unwrap_or_log;

/// Newest first, the way `idx_posts_listed` is sorted, so a page of posts
/// reads only its own few posts instead of sorting them all first. The id
/// puts posts published at the same moment in a fixed order.
const NEWEST_FIRST: &str = "ORDER BY datetime(published_at) DESC, id DESC";

/// A link to another post, for "Previous post" and "Next post".
#[derive(Debug, serde::Serialize)]
pub struct PostLink {
    pub title: String,
    pub url: String,
}

/// The listed posts just before (older) and after (newer) `post`, by publish
/// date; the id breaks ties between posts published at the same moment.
pub async fn find_neighbours(
    pool: &SqlitePool,
    post: &Post,
) -> (Option<PostLink>, Option<PostLink>) {
    let mut links = Vec::new();
    for newer in [false, true] {
        let row: Option<(String, String)> = unwrap_or_log(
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

/// Tags and categories of a post that [`find_related`] looks at, at most, and the
/// posts it considers from each. They keep it quick on a site with thousands
/// of posts in one category.
const RELATED_TERMS: usize = 20;
const RELATED_FROM_EACH: i64 = 50;

/// Other listed posts that share the most tags and categories with `post`
/// (which has its own loaded), the newest first among equals.
pub async fn find_related(pool: &SqlitePool, post: &Post, limit: i64) -> Vec<Post> {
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
    unwrap_or_log(
        sqlx::query_as::<_, Post>(&format!(
            "{POST_SELECT}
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
    )
}

/// Pages visitors may see, for the menu editor in Settings:
/// in the order they were published (oldest first), so a new page goes last.
pub async fn list_public_pages(pool: &SqlitePool) -> Vec<Post> {
    unwrap_or_log(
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
pub async fn list_for_admin(pool: &SqlitePool, me: &CurrentUser, is_page: bool) -> Vec<Post> {
    unwrap_or_log(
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
    unwrap_or_log(query.fetch_one(pool).await, "count listing")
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
    unwrap_or_log(
        query.bind(limit).bind(offset).fetch_all(pool).await,
        "fetch listing",
    )
}

/// The query behind [`list_where`]: its `?`s are the filter's, then the
/// limit and the offset.
pub(crate) fn list_query(filter: &str) -> String {
    format!("{POST_SELECT} WHERE {filter} {NEWEST_FIRST} LIMIT ? OFFSET ?")
}

/// The newest listed posts, for the RSS feed.
pub async fn list_newest(pool: &SqlitePool, limit: i64) -> Vec<Post> {
    unwrap_or_log(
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
pub async fn list_newest_with_tag(pool: &SqlitePool, tag_id: i64, limit: i64) -> Vec<Post> {
    unwrap_or_log(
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
pub async fn list_newest_in_category(pool: &SqlitePool, category_id: i64, limit: i64) -> Vec<Post> {
    unwrap_or_log(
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

/// A post in a plain list of titles. Only what such a list shows is read.
#[derive(sqlx::FromRow)]
pub struct PostTitle {
    pub title: String,
    pub slug: String,
    pub published_at: String,
}

/// Every listed post for the archive page, newest first.
pub async fn list_for_archive(pool: &SqlitePool) -> Vec<PostTitle> {
    unwrap_or_log(
        sqlx::query_as(&format!(
            "SELECT title, slug, published_at FROM posts
             WHERE {LISTED_POST_FILTER} ORDER BY published_at DESC"
        ))
        .fetch_all(pool)
        .await,
        "archive posts",
    )
}

/// A post or page in the sitemap.
#[derive(sqlx::FromRow)]
pub struct SitemapEntry {
    pub id: i64,
    pub slug: String,
    pub is_page: bool,
    pub published_at: String,
}

/// Every public post and page for the sitemap, newest first.
pub async fn list_for_sitemap(pool: &SqlitePool) -> Vec<SitemapEntry> {
    unwrap_or_log(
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
    let rows: Vec<(i64, String)> = unwrap_or_log(
        sqlx::query_as("SELECT id, updated_at FROM posts WHERE updated_at IS NOT NULL")
            .fetch_all(pool)
            .await,
        "updated posts",
    );
    rows.into_iter().collect()
}

/// Posts published in the last two days, newest first, for Google News
/// (which only takes those, up to 1,000).
pub async fn list_for_news_sitemap(pool: &SqlitePool) -> Vec<PostTitle> {
    unwrap_or_log(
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
