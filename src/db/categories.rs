//! Categories: a site's sections, set up in Admin → Categories and picked
//! from a list in the editor. Tags are the free-form keywords next to them.

use std::collections::HashMap;

use sqlx::{SqliteConnection, SqlitePool};

use crate::app::models::Category;

/// URL slug for a category name.
pub fn slugify(name: &str) -> String {
    crate::content::text::slugify_or(name, "category")
}

/// Every category, by name (for the editor's list).
pub async fn list(pool: &SqlitePool) -> Vec<Category> {
    crate::db::unwrap_or_log(
        sqlx::query_as::<_, Category>(
            "SELECT id, name, slug, description FROM categories ORDER BY name ASC",
        )
        .fetch_all(pool)
        .await,
        "list categories",
    )
}

/// Categories with at least one public post, by name: the ones the site
/// shows. Read like [`crate::db::tags::list_public`], for the same reason.
pub async fn list_public(pool: &SqlitePool) -> Vec<Category> {
    let filter = crate::db::posts::LISTED_POST_FILTER;
    crate::db::unwrap_or_log(
        sqlx::query_as::<_, Category>(&format!(
            "SELECT id, name, slug, description FROM categories
             WHERE id IN (SELECT pc.category_id FROM post_categories pc
                          JOIN posts ON posts.id = pc.post_id
                          WHERE {filter})
             ORDER BY name ASC"
        ))
        .fetch_all(pool)
        .await,
        "list shown categories",
    )
}

/// A category with at least one public post, for its page on the site.
pub async fn find_public_by_slug(pool: &SqlitePool, slug: &str) -> Option<Category> {
    let filter = crate::db::posts::LISTED_POST_FILTER;
    crate::db::unwrap_or_log(
        sqlx::query_as::<_, Category>(&format!(
            "SELECT id, name, slug, description FROM categories
             WHERE slug = ? AND EXISTS (SELECT 1 FROM post_categories pc
                                        JOIN posts ON posts.id = pc.post_id
                                        WHERE pc.category_id = categories.id AND {filter})"
        ))
        .bind(slug)
        .fetch_optional(pool)
        .await,
        "find category",
    )
}

/// Categories of several posts, keyed by post id.
pub async fn list_for_posts(pool: &SqlitePool, post_ids: &[i64]) -> HashMap<i64, Vec<Category>> {
    if post_ids.is_empty() {
        return HashMap::new();
    }

    let placeholders = vec!["?"; post_ids.len()].join(",");
    let sql = format!(
        "SELECT pc.post_id, c.id, c.name, c.slug, c.description FROM post_categories pc
         INNER JOIN categories c ON c.id = pc.category_id
         WHERE pc.post_id IN ({placeholders})
         ORDER BY c.name ASC"
    );
    let mut query = sqlx::query_as::<_, (i64, i64, String, String, String)>(&sql);
    for id in post_ids {
        query = query.bind(id);
    }

    let mut map: HashMap<i64, Vec<Category>> = HashMap::new();
    for (post_id, id, name, slug, description) in query.fetch_all(pool).await.unwrap_or_default() {
        map.entry(post_id).or_default().push(Category {
            id,
            name,
            slug,
            description,
        });
    }
    map
}

/// Every category with how many posts are in it, by name (Admin → Categories).
pub async fn list_with_post_counts(pool: &SqlitePool) -> Vec<(Category, i64)> {
    let rows: Vec<(i64, String, String, String, i64)> = crate::db::unwrap_or_log(
        sqlx::query_as(
            "SELECT c.id, c.name, c.slug, c.description, COUNT(pc.post_id)
             FROM categories c LEFT JOIN post_categories pc ON pc.category_id = c.id
             GROUP BY c.id ORDER BY c.name ASC",
        )
        .fetch_all(pool)
        .await,
        "list categories",
    );
    rows.into_iter()
        .map(|(id, name, slug, description, post_count)| {
            let category = Category {
                id,
                name,
                slug,
                description,
            };
            (category, post_count)
        })
        .collect()
}

/// Add a category and return its id, or `None` when one with this name or
/// address already exists.
pub async fn create(
    pool: &SqlitePool,
    name: &str,
    slug: &str,
    description: &str,
) -> Result<Option<i64>, sqlx::Error> {
    let result =
        sqlx::query("INSERT OR IGNORE INTO categories (name, slug, description) VALUES (?, ?, ?)")
            .bind(name)
            .bind(slug)
            .bind(description)
            .execute(pool)
            .await?;
    Ok((result.rows_affected() > 0).then(|| result.last_insert_rowid()))
}

/// Save what a category is about. `false` when there is no such category.
pub async fn set_description(
    pool: &SqlitePool,
    id: i64,
    description: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("UPDATE categories SET description = ? WHERE id = ?")
        .bind(description)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Remove a category (its posts stay). `false` when there is no such category.
pub async fn delete(pool: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("DELETE FROM categories WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Ids of the categories named `names`, adding the ones that don't exist yet
/// (for imports). A name that matches an existing category reuses it.
pub async fn find_or_create_ids(pool: &SqlitePool, names: &[String]) -> Vec<i64> {
    let mut ids = Vec::new();
    for name in names {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            continue;
        }
        let slug = slugify(&name);
        let _ = create(pool, &name, &slug, "").await;
        let id: Option<i64> = crate::db::unwrap_or_log(
            sqlx::query_scalar("SELECT id FROM categories WHERE slug = ? OR name = ?")
                .bind(&slug)
                .bind(&name)
                .fetch_optional(pool)
                .await,
            "find category",
        );
        if let Some(id) = id.filter(|id| !ids.contains(id)) {
            ids.push(id);
        }
    }
    ids
}

/// Replace the categories of a post. Ids of categories that don't exist
/// (deleted while the editor was open) are left out.
pub async fn set_for_post(
    connection: &mut SqliteConnection,
    post_id: i64,
    category_ids: &[i64],
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM post_categories WHERE post_id = ?")
        .bind(post_id)
        .execute(&mut *connection)
        .await?;
    for category_id in category_ids {
        sqlx::query(
            "INSERT OR IGNORE INTO post_categories (post_id, category_id)
             SELECT ?, id FROM categories WHERE id = ?",
        )
        .bind(post_id)
        .bind(category_id)
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}
