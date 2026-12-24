//! Pages kept in memory for visitors: what's kept, and when it's forgotten.

use axum::http::StatusCode;

use super::TestSite;

#[tokio::test]
async fn visitors_get_a_kept_page_until_something_changes() {
    let mut site = TestSite::with_owner().await;
    site.publish("Hello", "published").await;
    assert!(site.get_as_visitor("/").await.body.contains("Hello"));

    // A change that skips Bloogla isn't seen until the page is drawn again.
    sqlx::query("UPDATE posts SET title = 'Changed quietly' WHERE slug = 'hello'")
        .execute(&site.pool)
        .await
        .unwrap();
    let kept = site.get_as_visitor("/").await.body;
    assert!(kept.contains("Hello") && !kept.contains("Changed quietly"));

    // Signed-in people and searches always get a page drawn for them.
    assert!(site.get("/").await.body.contains("Changed quietly"));
    assert!(
        site.get_as_visitor("/search?q=changed")
            .await
            .body
            .contains("Changed quietly")
    );

    // Any change made in Bloogla forgets every kept page.
    site.publish("Second post", "published").await;
    let fresh = site.get_as_visitor("/").await.body;
    assert!(fresh.contains("Changed quietly") && fresh.contains("Second post"));
}

#[tokio::test]
async fn kept_post_pages_still_count_every_view() {
    use crate::handlers::site::analytics::save_views;
    let mut site = TestSite::with_owner().await;
    let address = site.publish("Popular", "published").await;

    for _ in 0..3 {
        assert_eq!(site.get_as_visitor(&address).await.status, StatusCode::OK);
    }
    save_views(&site.pool).await;
    let views: i64 = sqlx::query_scalar("SELECT views FROM posts WHERE slug = 'popular'")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(
        views, 3,
        "the first view drew the page, the others came from memory"
    );
}

#[tokio::test]
async fn forms_on_kept_pages_get_a_fresh_opening_time() {
    let mut site = TestSite::with_owner().await;
    crate::db::settings::save(
        &site.pool,
        &[
            ("smtp_host", "mail.invalid".into()),
            ("smtp_from", "blog@example.com".into()),
        ],
    )
    .await
    .unwrap();
    site.post("/admin/settings/subscribers", &[("subscriptions_on", "1")])
        .await;
    let address = site.publish("With a form", "published").await;

    let opened = |body: &str| {
        let start = body
            .find(r#"name="opened" value=""#)
            .expect("the subscribe form")
            + 21;
        body[start..].split('"').next().unwrap().to_string()
    };
    let first = opened(&site.get_as_visitor(&address).await.body);
    let kept = opened(&site.get_as_visitor(&address).await.body);
    assert_ne!(first, kept, "the kept copy has its own opening time");
    let time: i64 = crate::app::secrets::decrypt_sealed(&kept)
        .and_then(|t| t.parse().ok())
        .expect("a valid opening time");
    assert!((chrono::Utc::now().timestamp() - time).abs() <= 2);
}

#[tokio::test]
async fn private_and_one_off_pages_are_never_kept() {
    let mut site = TestSite::with_owner().await;
    site.publish("Hello", "published").await;
    // Seen once, then changed behind Bloogla's back: kept pages would hide it.
    for path in [
        "/post/hello?comment=pending",
        "/no-such-page",
        "/admin/login",
    ] {
        site.get_as_visitor(path).await;
    }
    sqlx::query("UPDATE posts SET title = 'Changed quietly' WHERE slug = 'hello'")
        .execute(&site.pool)
        .await
        .unwrap();
    assert!(
        site.get_as_visitor("/post/hello?comment=pending")
            .await
            .body
            .contains("Changed quietly")
    );
}
