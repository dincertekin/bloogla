//! Categories: the site's sections, set up by editors and picked by writers.

use axum::http::StatusCode;

use super::{ADMIN_EMAIL, TestSite};

/// Add a category in Admin → Categories and give back its id.
async fn add_category(site: &mut TestSite, name: &str) -> String {
    let added = site.post("/admin/categories/new", &[("name", name)]).await;
    assert_eq!(added.status, StatusCode::OK, "{}", added.body);
    let id: i64 = sqlx::query_scalar("SELECT id FROM categories WHERE name = ?")
        .bind(name)
        .fetch_one(&site.pool)
        .await
        .unwrap();
    id.to_string()
}

/// Publish a post (or save a draft) in the category `category_id`.
async fn write_in(site: &mut TestSite, title: &str, status: &str, category_id: &str) {
    let saved = site
        .post(
            "/admin/posts",
            &[
                ("title", title),
                ("content", "Patch now."),
                ("status", status),
                ("category_ids", category_id),
                ("new_tags", "OpenSSL"),
            ],
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
}

#[tokio::test]
async fn a_category_is_a_section_with_its_own_page_and_feed() {
    let mut site = TestSite::with_owner().await;
    let news = add_category(&mut site, "Security News").await;
    let leaks = add_category(&mut site, "Leaks").await;

    // The same name twice is refused, in the form.
    let again = site
        .post("/admin/categories/new", &[("name", "security news")])
        .await;
    assert!(again.body.contains("already exists"), "{}", again.body);
    assert_eq!(again.header("hx-retarget"), "#category-form-alert");

    // Writers tick categories in the editor.
    let editor = site.get("/admin/posts/new").await.body;
    assert!(editor.contains(&format!(r#"name="category_ids" value="{news}""#)));

    write_in(&mut site, "Critical OpenSSL bug", "published", &news).await;
    write_in(&mut site, "Coming leak", "draft", &leaks).await;
    let id: i64 = sqlx::query_scalar("SELECT id FROM posts WHERE slug = 'critical-openssl-bug'")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    let edit = site.get(&format!("/admin/posts/{id}/edit")).await.body;
    assert!(edit.contains(&format!(r#"name="category_ids" value="{news}" checked"#)));

    let appearance = site.get("/admin/themes").await.body;
    assert!(
        appearance.contains("/category/security-news"),
        "a menu suggestion"
    );

    site.new_visitor();
    let page = site.get("/category/security-news").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("Critical OpenSSL bug"));
    assert!(page.body.contains("/category/security-news/rss.xml"));
    let feed = site.get("/category/security-news/rss.xml").await;
    assert_eq!(feed.status, StatusCode::OK);
    assert!(feed.body.contains("Critical OpenSSL bug"));

    // The post's label is its category, linking to the section; its tag
    // still has a page of its own, apart from the category.
    let post = site.get("/post/critical-openssl-bug").await.body;
    assert!(post.contains(r#"href="/category/security-news""#), "{post}");
    assert_eq!(site.get("/tag/openssl").await.status, StatusCode::OK);
    assert_eq!(
        site.get("/tag/security-news").await.status,
        StatusCode::NOT_FOUND
    );

    // A category with only a draft in it stays private.
    assert_eq!(
        site.get("/category/leaks").await.status,
        StatusCode::NOT_FOUND
    );
    let sitemap = site.get("/sitemap.xml").await.body;
    assert!(sitemap.contains("/category/security-news"));
    assert!(!sitemap.contains("/category/leaks"));
    assert!(!site.get("/").await.body.contains("Leaks"));

    // Saved with nothing ticked, the post leaves the category.
    site.sign_in(ADMIN_EMAIL, super::ADMIN_PASSWORD).await;
    site.post(
        &format!("/admin/posts/{id}/edit"),
        &[("title", "Critical OpenSSL bug"), ("status", "published")],
    )
    .await;
    site.new_visitor();
    assert_eq!(
        site.get("/category/security-news").await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn authors_pick_categories_but_only_editors_change_the_list() {
    let mut site = TestSite::with_owner().await;
    let news = add_category(&mut site, "News").await;
    let password = "Author-Pass-123!";
    let hash = crate::app::security::hash_password(password).unwrap();
    sqlx::query("INSERT INTO users (email, password_hash, name, role) VALUES ('author@example.com', ?, 'Author', 'author')")
        .bind(hash)
        .execute(&site.pool)
        .await
        .unwrap();
    site.new_visitor();
    site.sign_in("author@example.com", password).await;

    assert_ne!(site.get("/admin/categories").await.status, StatusCode::OK);
    site.post("/admin/categories/new", &[("name", "Mine")])
        .await;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM categories")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(count, 1, "the author added nothing");

    write_in(&mut site, "My first story", "published", &news).await;
    site.new_visitor();
    assert!(
        site.get("/category/news")
            .await
            .body
            .contains("My first story")
    );
}

#[tokio::test]
async fn old_category_addresses_still_lead_to_their_tag() {
    // Before categories, imported WordPress categories became tags.
    let mut site = TestSite::with_owner().await;
    site.post(
        "/admin/posts",
        &[
            ("title", "Lemon cake"),
            ("status", "published"),
            ("new_tags", "Desserts"),
        ],
    )
    .await;
    site.new_visitor();
    let old = site.get("/category/desserts").await;
    assert_eq!(old.status, StatusCode::PERMANENT_REDIRECT);
    assert_eq!(old.location(), "/tag/desserts");
    assert_eq!(
        site.get("/category/desserts/").await.location(),
        "/tag/desserts"
    );
    assert_eq!(
        site.get("/category/nothing").await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn a_category_says_what_its_about() {
    let mut site = TestSite::with_owner().await;
    let news = add_category(&mut site, "News").await;
    write_in(&mut site, "First story", "published", &news).await;

    let address = format!("/admin/categories/{news}");
    let saved = site
        .post(
            &address,
            &[("description", "What happened <today>\nand why.")],
        )
        .await;
    assert!(saved.body.contains("alert-success"), "{}", saved.body);
    let long = site
        .post(&address, &[("description", &"a".repeat(301))])
        .await;
    assert!(long.body.contains("up to 300 characters"), "{}", long.body);

    site.new_visitor();
    let page = site.get("/category/news").await.body;
    let shown = "What happened &lt;today&gt; and why.";
    assert!(
        page.contains(&format!(r#"<p class="intro-text">{shown}</p>"#)),
        "{page}"
    );
    assert!(page.contains(&format!(r#"<meta name="description" content="{shown}">"#)));

    // Signed-out visitors can't change it.
    let refused = site.post(&address, &[("description", "Mine")]).await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
}
