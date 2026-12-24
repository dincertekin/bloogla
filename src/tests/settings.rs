//! Saving settings and your profile without reloading the page by hand.

use axum::http::StatusCode;

use super::{ADMIN_EMAIL, TestSite};

#[tokio::test]
async fn a_new_site_language_reloads_the_admin_in_that_language() {
    let mut site = TestSite::with_owner().await;

    // The owner follows the site's language, so the whole page must change.
    let saved = site
        .post(
            "/admin/settings/general",
            &[("blog_name", "Test Blog"), ("language", "tr")],
        )
        .await;
    assert_eq!(saved.header("hx-trigger"), "reload-page");
    assert!(
        saved.body.contains("Kaydedildi."),
        "message in the new language"
    );
    assert!(
        site.get("/admin/settings")
            .await
            .body
            .contains("<html lang=\"tr\">")
    );

    // Saving without changing the language just says so, no reload.
    let again = site
        .post(
            "/admin/settings/general",
            &[("blog_name", "Test Blog"), ("language", "tr")],
        )
        .await;
    assert_eq!(again.header("hx-trigger"), "");
}

#[tokio::test]
async fn people_with_their_own_language_keep_it() {
    let mut site = TestSite::with_owner().await;
    let profile = site
        .post(
            "/admin/profile",
            &[
                ("name", "Owner"),
                ("email", ADMIN_EMAIL),
                ("language", "en"),
            ],
        )
        .await;
    assert_eq!(profile.header("hx-trigger"), "reload-page");

    // A new site language doesn't change their admin panel.
    let saved = site
        .post(
            "/admin/settings/general",
            &[("blog_name", "Test Blog"), ("language", "tr")],
        )
        .await;
    assert_eq!(saved.header("hx-trigger"), "");
    assert!(saved.body.contains("Saved."));
}

#[tokio::test]
async fn daily_backups_can_be_turned_off_and_on() {
    let mut site = TestSite::with_owner().await;
    let checkbox = r#"name="auto_backup" value="1" checked"#;
    // On for a new site.
    assert!(site.get("/admin/settings").await.body.contains(checkbox));

    // An unticked checkbox isn't sent, so an empty form turns it off.
    let saved = site.post("/admin/settings/backup", &[]).await;
    assert!(saved.body.contains("Saved."));
    assert!(!site.get("/admin/settings").await.body.contains(checkbox));

    site.post("/admin/settings/backup", &[("auto_backup", "1")])
        .await;
    assert!(site.get("/admin/settings").await.body.contains(checkbox));
}

#[tokio::test]
async fn sites_that_turned_backups_off_in_1_0_keep_them_off() {
    let mut site = TestSite::with_owner().await;
    let checkbox = r#"name="auto_backup" value="1" checked"#;

    // `BLOOGLA_AUTO_BACKUP=false` from Bloogla 1.0 becomes the unticked box.
    crate::services::backup::migrate_auto_backup_variable(&site.pool, Some("false".into())).await;
    assert!(!site.get("/admin/settings").await.body.contains(checkbox));

    // Once it's ticked in the admin, the old variable no longer matters.
    site.post("/admin/settings/backup", &[("auto_backup", "1")])
        .await;
    crate::services::backup::migrate_auto_backup_variable(&site.pool, Some("false".into())).await;
    assert!(site.get("/admin/settings").await.body.contains(checkbox));
}

#[tokio::test]
async fn backups_stay_on_without_the_old_variable() {
    let mut site = TestSite::with_owner().await;
    crate::services::backup::migrate_auto_backup_variable(&site.pool, None).await;
    crate::services::backup::migrate_auto_backup_variable(&site.pool, Some("true".into())).await;
    let page = site.get("/admin/settings").await;
    assert!(
        page.body
            .contains(r#"name="auto_backup" value="1" checked"#)
    );
}

#[tokio::test]
async fn each_person_chooses_light_or_dark_for_the_admin() {
    let mut site = TestSite::with_owner().await;
    // Like the device at first: no choice on <html>.
    assert!(
        site.get("/admin")
            .await
            .body
            .contains(r#"<html lang="en">"#)
    );

    for (scheme, expected) in [
        ("dark", r#" data-scheme="dark""#),
        ("light", r#" data-scheme="light""#),
    ] {
        let saved = site
            .post("/admin/profile/color-scheme", &[("scheme", scheme)])
            .await;
        assert_eq!(saved.status, StatusCode::NO_CONTENT);
        let page = site.get("/admin").await.body;
        assert!(
            page.contains(&format!(r#"<html lang="en"{expected}>"#)),
            "{scheme}"
        );
        assert!(page.contains(&format!(r#"data-scheme-switch data-state="{scheme}""#)));
    }

    // Back to the device; something else is refused.
    site.post("/admin/profile/color-scheme", &[("scheme", "device")])
        .await;
    assert!(
        site.get("/admin")
            .await
            .body
            .contains(r#"<html lang="en">"#)
    );
    let refused = site
        .post("/admin/profile/color-scheme", &[("scheme", "purple")])
        .await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn verification_tags_go_on_every_page_and_scripts_dont() {
    let mut site = TestSite::with_owner().await;
    let page = site.get("/admin/settings").await.body;
    assert!(page.contains(r#"<label for="head_code">Code for every page</label>"#));

    let saved = site
        .post(
            "/admin/settings/general",
            &[
                ("code_card", "1"),
                (
                    "head_code",
                    "<meta name=\"google-site-verification\" content=\"x7Gm\" />",
                ),
            ],
        )
        .await;
    assert!(saved.body.contains("Saved."), "{}", saved.body);
    let address = site.publish("Hello", "published").await;
    site.new_visitor();
    for path in ["/", address.as_str(), "/no-such-page"] {
        let page = site.get(path).await.body;
        assert!(
            page.contains(r#"<meta name="google-site-verification" content="x7Gm">"#),
            "{path}"
        );
    }

    site.sign_in(ADMIN_EMAIL, super::ADMIN_PASSWORD).await;
    let refused = site
        .post(
            "/admin/settings/general",
            &[
                ("code_card", "1"),
                (
                    "head_code",
                    "<script src=\"https://tracker.example/t.js\"></script>",
                ),
            ],
        )
        .await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        refused.body.contains("To use it, turn on"),
        "points to the switch: {}",
        refused.body
    );
    // The tags saved before stay.
    site.new_visitor();
    let home = site.get("/").await.body;
    assert!(home.contains("google-site-verification"));
    assert!(!home.contains("tracker.example"));
}

/// Google's analytics snippet, as Google gives it.
const ANALYTICS: &str = r#"<!-- Google tag (gtag.js) -->
<script async src="https://www.googletagmanager.com/gtag/js?id=G-ABC123"></script>
<script>
  window.dataLayer = window.dataLayer || [];
  function gtag(){dataLayer.push(arguments);}
  gtag('js', new Date());
  gtag('config', 'G-ABC123');
</script>"#;

#[tokio::test]
async fn analytics_code_runs_once_the_owner_allows_it_but_not_on_private_pages() {
    let mut site = TestSite::with_owner().await;
    let save = |allow: &'static str| {
        [
            ("code_card", "1"),
            ("head_code", ANALYTICS),
            ("allow_outside_code", allow),
        ]
    };
    let saved = site.post("/admin/settings/general", &save("1")).await;
    assert!(saved.body.contains("Saved."), "{}", saved.body);
    assert!(
        site.get("/admin/settings")
            .await
            .body
            .contains(r#"name="allow_outside_code" value="1" checked"#)
    );

    let address = site.publish("Hello", "published").await;
    site.publish("Spring menu", "draft").await;
    let id: i64 = sqlx::query_scalar("SELECT id FROM posts WHERE slug = 'spring-menu'")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    site.post(&format!("/admin/posts/{id}/share"), &[]).await;
    let token: String = sqlx::query_scalar("SELECT preview_token FROM posts WHERE id = ?")
        .bind(id)
        .fetch_one(&site.pool)
        .await
        .unwrap();

    site.new_visitor();
    for path in ["/", address.as_str(), "/search?q=hello", "/no-such-page"] {
        let page = site.get(path).await.body;
        assert!(
            page.contains("https://www.googletagmanager.com/gtag/js?id=G-ABC123"),
            "{path}"
        );
        assert!(page.contains("gtag('config', 'G-ABC123');"), "{path}");
        assert!(!page.contains("<!-- Google tag"), "comments are left out");
    }
    // Addresses that are someone's secret never reach the analytics service.
    let preview = format!("/preview/{token}");
    for path in [
        preview.as_str(),
        "/subscribe/not-a-token",
        "/unsubscribe/not-a-token",
    ] {
        let page = site.get(path).await;
        assert!(page.body.contains("<html"), "{path} is drawn");
        assert!(!page.body.contains("googletagmanager"), "{path}");
    }

    // Turning the switch off while the script is there is refused, so the
    // site never ends up with code that silently stopped working.
    site.sign_in(ADMIN_EMAIL, super::ADMIN_PASSWORD).await;
    let refused = site.post("/admin/settings/general", &save("")).await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(refused.body.contains("To use it, turn on"));
    site.new_visitor();
    assert!(site.get("/").await.body.contains("googletagmanager"));
}

#[tokio::test]
async fn only_admins_change_the_code_for_every_page() {
    let mut site = TestSite::with_owner().await;
    let password = "Editor-Pass-123!";
    let hash = crate::app::security::hash_password(password).unwrap();
    sqlx::query("INSERT INTO users (email, password_hash, name, role) VALUES ('editor@example.com', ?, 'Editor', 'editor')")
        .bind(hash)
        .execute(&site.pool)
        .await
        .unwrap();
    site.new_visitor();
    site.sign_in("editor@example.com", password).await;
    let refused = site
        .post(
            "/admin/settings/general",
            &[
                ("code_card", "1"),
                ("head_code", ANALYTICS),
                ("allow_outside_code", "1"),
            ],
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    site.new_visitor();
    assert!(!site.get("/").await.body.contains("googletagmanager"));
}

#[tokio::test]
async fn the_site_and_code_cards_dont_touch_each_other() {
    let mut site = TestSite::with_owner().await;
    site.post(
        "/admin/settings/general",
        &[
            ("code_card", "1"),
            ("head_code", "<meta name=\"check\" content=\"x7Gm\">"),
        ],
    )
    .await;
    site.post(
        "/admin/settings/general",
        &[("blog_name", "New name"), ("language", "en")],
    )
    .await;
    let home = site.get("/").await.body;
    assert!(home.contains("New name"));
    assert!(home.contains("x7Gm"), "saving the title keeps the code");

    site.post(
        "/admin/settings/general",
        &[("code_card", "1"), ("head_code", "")],
    )
    .await;
    let home = site.get("/").await.body;
    assert!(home.contains("New name"), "saving the code keeps the title");
    assert!(!home.contains("x7Gm"));
}

#[tokio::test]
async fn ads_txt_is_shown_once_it_has_lines() {
    let mut site = TestSite::with_owner().await;
    assert_eq!(site.get("/ads.txt").await.status, StatusCode::NOT_FOUND);

    let saved = site
        .post(
            "/admin/settings/general",
            &[
                ("code_card", "1"),
                (
                    "ads_txt",
                    "google.com, pub-1234, DIRECT, f08c47fec0942fa0  \r\n\r\n",
                ),
            ],
        )
        .await;
    assert!(saved.body.contains("Saved."), "{}", saved.body);
    site.new_visitor();
    let ads = site.get("/ads.txt").await;
    assert_eq!(ads.status, StatusCode::OK);
    assert!(ads.header("content-type").starts_with("text/plain"));
    assert_eq!(ads.body, "google.com, pub-1234, DIRECT, f08c47fec0942fa0\n");

    site.sign_in(ADMIN_EMAIL, super::ADMIN_PASSWORD).await;
    let too_long = "x".repeat(10_001);
    let refused = site
        .post(
            "/admin/settings/general",
            &[
                ("code_card", "1"),
                ("head_code", ""),
                ("ads_txt", &too_long),
            ],
        )
        .await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(refused.body.contains("too long"));
}

#[tokio::test]
async fn backup_storage_is_saved_with_its_secret_locked() {
    let mut site = TestSite::with_owner().await;
    let fields = |endpoint: &'static str| {
        [
            ("storage_on", "1"),
            ("storage_endpoint", endpoint),
            ("storage_region", "eu-central-003"),
            ("storage_bucket", "my-backups"),
            ("storage_access_key", "key-id"),
            ("storage_secret_key", "very-secret"),
        ]
    };

    // Keys never travel without HTTPS.
    let refused = site
        .post("/admin/settings/storage", &fields("http://s3.example.com"))
        .await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(refused.body.contains("must start with https://"));
    assert!(!crate::db::settings::load(&site.pool).await.storage_on);

    // Saving off needs nothing else and checks nothing.
    let saved = site
        .post(
            "/admin/settings/storage",
            &[("storage_bucket", "my-backups")],
        )
        .await;
    assert!(saved.body.contains("Saved."), "{}", saved.body);

    // Saved on: the secret key is stored encrypted and read back.
    site.post(
        "/admin/settings/storage",
        &fields("https://storage.invalid"),
    )
    .await;
    let stored: String =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = 'storage_secret_key'")
            .fetch_one(&site.pool)
            .await
            .unwrap();
    assert!(!stored.contains("very-secret"));
    let settings = crate::db::settings::load(&site.pool).await;
    assert!(settings.storage_on);
    assert_eq!(settings.storage_secret_key, "very-secret");
    // The address doesn't exist, so the check failed, and the Dashboard says so.
    assert_ne!(settings.storage_last_problem, "");
    assert!(
        site.get("/admin")
            .await
            .body
            .contains("The last copy to your storage failed.")
    );

    let page = site.get("/admin/settings").await.body;
    assert!(page.contains("Copy backups to storage"));
    assert!(
        !page.contains("very-secret"),
        "the secret isn't shown again"
    );
}

#[tokio::test]
async fn the_menu_is_saved_in_appearance_and_other_settings_leave_it_alone() {
    let mut site = TestSite::with_owner().await;
    let menu = "/admin/settings/general";
    let saved = site
        .post(menu, &[("menu_card", "1"), ("nav_menu", "Bread | /bread")])
        .await;
    assert!(saved.body.contains("Saved."), "{}", saved.body);
    let refused = site
        .post(menu, &[("menu_card", "1"), ("nav_menu", "Bread | bread")])
        .await;
    assert!(refused.body.contains("alert-error"));
    site.post(menu, &[("posts_per_page", "5")]).await;
    assert!(site.get("/").await.body.contains(">Bread</a>"));

    // Emptied, it's gone.
    site.post(menu, &[("menu_card", "1"), ("nav_menu", "")])
        .await;
    assert!(!site.get("/").await.body.contains(">Bread</a>"));
}

#[tokio::test]
async fn parts_of_settings_keep_their_old_addresses() {
    let mut site = TestSite::with_owner().await;
    let page = site.get("/admin/settings").await.body;
    for part in [
        "subscribers",
        "import-export",
        "redirects",
        "code",
        "updates",
    ] {
        assert!(page.contains(&format!(r#"id="{part}""#)), "{part}");
    }
}
