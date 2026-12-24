//! The health of the site in the Dashboard's "To do": what to fix, and
//! what's fine folded away under it.

use axum::http::StatusCode;

use super::TestSite;

#[tokio::test]
async fn site_health_says_what_to_fix() {
    let mut site = TestSite::with_owner().await;
    let dashboard = site.get("/admin").await.body;
    assert!(dashboard.contains("To do"));
    // The first steps already ask for email, so it isn't asked twice.
    let no_email = "so you won&#x27;t hear about new comments";
    assert!(!dashboard.contains(no_email));
    site.post("/admin/checklist/hide", &[]).await;
    let dashboard = site.get("/admin").await.body;
    assert!(dashboard.contains(no_email));
    assert!(dashboard.contains("Checking for new versions is off."));
    // Tried out on this computer: HTTPS isn't needed, so it isn't mentioned.
    assert!(!dashboard.contains("HTTPS"));

    crate::db::settings::save(
        &site.pool,
        &[
            ("smtp_host", "mail.example.com".into()),
            ("auto_backup", "false".into()),
        ],
    )
    .await
    .unwrap();
    let dashboard = site.get("/admin").await.body;
    assert!(dashboard.contains("Email is set up."));
    assert!(dashboard.contains("Everything else is fine"));
    assert!(dashboard.contains("Daily backups are off."));
    assert!(dashboard.contains("/admin/settings#backup"));
}

#[tokio::test]
async fn only_admins_see_site_health() {
    let mut site = TestSite::with_owner().await;
    let password = "Author-Pass-123!";
    let hash = crate::app::security::hash_password(password).unwrap();
    sqlx::query("INSERT INTO users (email, password_hash, name, role) VALUES ('author@example.com', ?, 'Author', 'author')")
        .bind(hash)
        .execute(&site.pool)
        .await
        .unwrap();
    site.new_visitor();
    site.sign_in("author@example.com", password).await;
    let dashboard = site.get("/admin").await.body;
    assert!(
        dashboard.contains("How your site is doing."),
        "signed in as the author"
    );
    assert!(!dashboard.contains("To do"));
}

#[tokio::test]
async fn the_health_address_notices_a_broken_database() {
    let mut site = TestSite::with_owner().await;
    assert_eq!(site.get("/health").await.status, StatusCode::OK);
    sqlx::query("ALTER TABLE settings RENAME TO gone")
        .execute(&site.pool)
        .await
        .unwrap();
    assert_eq!(
        site.get("/health").await.status,
        StatusCode::SERVICE_UNAVAILABLE
    );
}
