//! Author pages: someone's posts, photo and a few words about them.

use axum::http::StatusCode;

use super::{ADMIN_EMAIL, TestSite};

/// Save the profile with this name, text and photo.
async fn save_profile(site: &mut TestSite, name: &str, bio: &str, photo: &str) -> String {
    let saved = site
        .post(
            "/admin/profile",
            &[
                ("name", name),
                ("email", ADMIN_EMAIL),
                ("bio", bio),
                ("photo", photo),
            ],
        )
        .await;
    saved.body
}

#[tokio::test]
async fn an_author_has_a_page_with_their_posts() {
    let mut site = TestSite::with_owner().await;
    // Nobody has a page before their first public post.
    site.publish("Secret plans", "draft").await;
    assert_eq!(
        site.get("/author/owner").await.status,
        StatusCode::NOT_FOUND
    );
    assert!(!site.get("/sitemap.xml").await.body.contains("/author/"));

    site.publish("Lemon cake", "published").await;
    let saved = save_profile(&mut site, "Ada <b>", "I bake & write.", "/uploads/ada.jpg").await;
    assert!(saved.contains("alert-success"), "{saved}");

    let profile = site.get("/admin/profile").await.body;
    assert!(profile.contains(r#"href="/author/owner""#), "{profile}");

    site.new_visitor();
    // The address stays when the name changes, so links keep working.
    let page = site.get("/author/owner").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("Lemon cake"));
    assert!(!page.body.contains("Secret plans"));
    assert!(page.body.contains("I bake &amp; write."), "{}", page.body);
    assert!(page.body.contains("Ada &lt;b&gt;") && !page.body.contains("Ada <b>"));
    assert!(page.body.contains("ada.jpg"));

    let post = site.get("/post/lemon-cake").await.body;
    assert!(post.contains(r#"href="/author/owner""#), "{post}");
    assert!(post.contains(r#"/author/owner","#) || post.contains(r#"/author/owner"}"#));
    assert!(
        site.get("/sitemap.xml")
            .await
            .body
            .contains("/author/owner")
    );
    // WordPress addresses end with a slash.
    assert_eq!(site.get("/author/owner/").await.location(), "/author/owner");
    assert_eq!(
        site.get("/author/nobody").await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn a_photo_or_text_that_cant_be_used_is_refused() {
    let mut site = TestSite::with_owner().await;
    let photo = save_profile(&mut site, "Ada", "", "javascript:alert(1)").await;
    assert!(photo.contains("alert-error"), "{photo}");
    let long = save_profile(&mut site, "Ada", &"a".repeat(501), "").await;
    assert!(long.contains("up to 500 characters"), "{long}");
}

#[tokio::test]
async fn people_with_the_same_name_get_their_own_address() {
    let site = TestSite::with_owner().await;
    sqlx::query(
        "INSERT INTO users (email, password_hash, name) VALUES
         ('a@example.com', 'x', 'Owner'), ('b@example.com', 'x', '東京'), ('c@example.com', 'x', '')",
    )
    .execute(&site.pool)
    .await
    .unwrap();
    crate::db::users::assign_missing_slugs(&site.pool).await;
    let slugs: Vec<Option<String>> = sqlx::query_scalar("SELECT slug FROM users ORDER BY id")
        .fetch_all(&site.pool)
        .await
        .unwrap();
    assert_eq!(slugs[0].as_deref(), Some("owner"));
    assert_eq!(slugs[1].as_deref(), Some("owner-2"));
    assert!(slugs[2].is_some());
    assert_eq!(slugs[3], None, "no name, no page");
}
