//! What a post says about itself besides its text: summary, author, updated
//! date, cover description, related posts, and being pinned to the top.

use axum::http::StatusCode;

use super::{ADMIN_PASSWORD, Page, TestSite};

/// Save post 1 from the editor, with these fields besides the usual ones.
async fn save(site: &mut TestSite, fields: &[(&str, &str)]) -> Page {
    let mut all = fields.to_vec();
    for (name, value) in [
        ("title", "Lemon cake"),
        ("content", "Mix, *bake*, eat."),
        ("status", "published"),
        ("published_at", "2026-01-05T10:00"),
    ] {
        if !fields.iter().any(|(field, _)| *field == name) {
            all.push((name, value));
        }
    }
    site.post("/admin/posts/1/edit", &all).await
}

/// Add an account (with the owner's password) and give back its id.
async fn add_person(site: &TestSite, name: &str, email: &str, role: &str) -> i64 {
    sqlx::query(
        "INSERT INTO users (name, email, role, password_hash)
         SELECT ?, ?, ?, password_hash FROM users WHERE id = 1",
    )
    .bind(name)
    .bind(email)
    .bind(role)
    .execute(&site.pool)
    .await
    .unwrap()
    .last_insert_rowid()
}

#[tokio::test]
async fn a_summary_replaces_the_beginning_of_the_text() {
    let mut site = TestSite::with_owner().await;
    site.publish("Lemon cake", "published").await;
    let description = |text: &str| format!(r#"<meta name="description" content="{text}">"#);

    // Without one, the text speaks for itself.
    save(&mut site, &[]).await;
    let post = site.get("/post/lemon-cake").await.body;
    assert!(post.contains(&description("Mix, bake, eat.")), "{post}");

    save(&mut site, &[("summary", " My gran's\n <best> cake ")]).await;
    let escaped = "My gran&apos;s &lt;best&gt; cake";
    let post = site.get("/post/lemon-cake").await.body;
    assert!(post.contains(&description(escaped)), "{post}");
    assert!(site.get("/").await.body.contains(escaped));
    assert!(
        site.get("/rss.xml")
            .await
            .body
            .contains(&format!("<description>{escaped}</description>"))
    );
    // It leaves with the export too.
    let export = site.get("/admin/export/wordpress.xml").await.body;
    assert!(
        export.contains("<excerpt:encoded><![CDATA[My gran's <best> cake]]></excerpt:encoded>")
    );
}

#[tokio::test]
async fn an_update_shows_only_when_the_writer_marks_it() {
    let mut site = TestSite::with_owner().await;
    site.publish("Lemon cake", "published").await;

    // An ordinary save, like fixing a typo, isn't an update.
    save(&mut site, &[]).await;
    let post = site.get("/post/lemon-cake").await.body;
    assert!(!post.contains("dateModified") && !post.contains("dt-updated"));

    save(&mut site, &[("mark_updated", "1")]).await;
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let post = site.get("/post/lemon-cake").await.body;
    assert!(
        post.contains(&format!(r#""dateModified":"{today}"#)),
        "{post}"
    );
    assert!(post.contains(&format!(
        r#"<meta property="article:modified_time" content="{today}"#
    )));
    assert!(post.contains("dt-updated"));
    let sitemap = site.get("/sitemap.xml").await.body;
    assert!(sitemap.contains(&format!("<lastmod>{today}</lastmod>")));

    // It stays through later saves, until it's taken away.
    save(&mut site, &[]).await;
    assert!(
        site.get("/post/lemon-cake")
            .await
            .body
            .contains("dt-updated")
    );
    save(&mut site, &[("remove_updated", "1")]).await;
    assert!(
        !site
            .get("/post/lemon-cake")
            .await
            .body
            .contains("dt-updated")
    );

    // A draft nobody has seen can't be updated.
    save(&mut site, &[("status", "draft")]).await;
    save(&mut site, &[("mark_updated", "1")]).await;
    assert!(
        !site
            .get("/post/lemon-cake")
            .await
            .body
            .contains("dt-updated")
    );
}

#[tokio::test]
async fn an_editor_can_change_who_wrote_a_post_and_an_author_cannot() {
    let mut site = TestSite::with_owner().await;
    site.publish("Lemon cake", "published").await;
    assert!(
        !site
            .get("/admin/posts/1/edit")
            .await
            .body
            .contains("author_id")
    );
    let ada = add_person(&site, "Ada", "ada@example.com", "author").await;
    let ada = ada.to_string();
    assert!(
        site.get("/admin/posts/1/edit")
            .await
            .body
            .contains(&format!(r#"<option value="{ada}" >Ada</option>"#))
    );

    save(&mut site, &[("author_id", &ada)]).await;
    let post = site.get("/post/lemon-cake").await.body;
    assert!(post.contains(r#""name":"Ada""#), "{post}");
    // Someone who has no account anymore can't be chosen.
    save(&mut site, &[("author_id", "999")]).await;
    assert!(
        site.get("/post/lemon-cake")
            .await
            .body
            .contains(r#""name":"Ada""#)
    );

    // Ada may edit her own post, but not hand it to the owner, or pin it.
    site.new_visitor();
    site.sign_in("ada@example.com", ADMIN_PASSWORD).await;
    let editor = site.get("/admin/posts/1/edit").await.body;
    assert!(!editor.contains("author_id") && !editor.contains("pin_choice"));
    let saved = save(
        &mut site,
        &[("author_id", "1"), ("pin_choice", "1"), ("pinned", "1")],
    )
    .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER);
    let author: i64 = sqlx::query_scalar("SELECT author_id FROM posts WHERE id = 1")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(author.to_string(), ada);
    let settings = crate::db::settings::load(&site.pool).await;
    assert_eq!(settings.pinned_post, None);
}

#[tokio::test]
async fn a_pinned_post_comes_first_until_another_one_is_pinned() {
    let mut site = TestSite::with_owner().await;
    site.publish("Lemon cake", "published").await;
    for title in ["Apple pie", "Plum tart"] {
        site.publish(title, "published").await;
    }
    // Two posts on a page: the old one would be on the second.
    crate::db::settings::save(&site.pool, &[("posts_per_page", "2".into())])
        .await
        .unwrap();
    let first = |body: &str| {
        ["Lemon cake", "Apple pie", "Plum tart"]
            .into_iter()
            .filter_map(|title| Some((body.find(&format!(">{title}</a>"))?, title)))
            .min()
            .map(|(_, title)| title)
    };
    save(&mut site, &[("pin_choice", "1")]).await;
    assert_eq!(first(&site.get("/").await.body), Some("Plum tart"));

    save(&mut site, &[("pin_choice", "1"), ("pinned", "1")]).await;
    let home = site.get("/").await.body;
    assert_eq!(first(&home), Some("Lemon cake"));
    assert!(home.contains(">Plum tart</a>") && home.contains(">Apple pie</a>"));
    assert_eq!(site.get("/?page=2").await.status, StatusCode::OK);
    assert!(site.get("/admin/posts").await.body.contains(">Pinned<"));

    // Another post takes its place (one that's on the first page anyway).
    let other = [
        ("title", "Apple pie"),
        ("status", "published"),
        ("pin_choice", "1"),
        ("pinned", "1"),
    ];
    site.post("/admin/posts/2/edit", &other).await;
    let home = site.get("/").await.body;
    assert_eq!(first(&home), Some("Apple pie"));
    assert!(!home.contains(">Lemon cake</a>"));

    // In the trash, it isn't first anymore (or anywhere).
    site.post("/admin/posts/2/trash", &[]).await;
    assert_eq!(first(&site.get("/").await.body), Some("Plum tart"));
}

#[tokio::test]
async fn related_posts_share_a_tag_and_are_public() {
    let mut site = TestSite::with_owner().await;
    // Newest last. The posts next to one are linked already ("Previous").
    for (title, tags, status) in [
        ("Shares two", "cake,lemon", "published"),
        ("Shares one", "cake", "published"),
        ("Shares nothing", "travel", "published"),
        ("Not finished", "cake,lemon", "draft"),
        ("Next door", "cake", "published"),
        ("Lemon cake", "cake,lemon", "published"),
    ] {
        let fields = [("title", title), ("new_tags", tags), ("status", status)];
        site.post("/admin/posts", &fields).await;
    }
    let page = site.get("/post/lemon-cake").await.body;
    let start = page
        .find(r#"class="related-posts""#)
        .expect("related posts");
    let end = start + page[start..].find("</section>").unwrap();
    let related = &page[start..end];
    let two = related.find("Shares two").expect("shares two tags");
    let one = related.find("Shares one").expect("shares one tag");
    assert!(two < one, "{related}");
    for title in ["Shares nothing", "Not finished", "Next door", "Lemon cake"] {
        assert!(!related.contains(title), "{title}: {related}");
    }
    // Nothing in common: no empty section.
    let alone = site.get("/post/shares-nothing").await.body;
    assert!(!alone.contains("related-posts"));
}

#[tokio::test]
async fn a_covers_description_comes_from_media() {
    let mut site = TestSite::with_owner().await;
    site.publish("Lemon cake", "published").await;
    sqlx::query(
        "INSERT INTO media (filename, original_name, mime_type, size_bytes)
         VALUES ('cake.jpg', 'cake.jpg', 'image/jpeg', 1)",
    )
    .execute(&site.pool)
    .await
    .unwrap();
    save(&mut site, &[("cover_image", "/uploads/cake.jpg")]).await;
    let reminder = "This picture has no description";
    assert!(
        site.get("/admin/posts/1/edit")
            .await
            .body
            .contains(reminder)
    );

    sqlx::query("UPDATE media SET alt_text = 'A \"tall\" cake'")
        .execute(&site.pool)
        .await
        .unwrap();
    let post = site.get("/post/lemon-cake").await.body;
    assert!(post.contains(r#"alt="A &quot;tall&quot; cake""#), "{post}");
    assert!(
        !site
            .get("/admin/posts/1/edit")
            .await
            .body
            .contains(reminder)
    );
}

#[tokio::test]
async fn themes_get_the_writer_and_full_cards_for_related_posts() {
    let mut site = TestSite::with_owner().await;
    let related = [
        ("title", "Plum tart"),
        ("content", "Six plums."),
        ("new_tags", "cake"),
        ("cover_image", "https://example.com/plum.jpg"),
        ("status", "published"),
    ];
    site.post("/admin/posts", &related).await;
    site.publish("In between", "published").await;
    let fields = [
        ("title", "Lemon cake"),
        ("new_tags", "cake"),
        ("status", "published"),
    ];
    site.post("/admin/posts", &fields).await;
    sqlx::query("UPDATE users SET name = 'Ada', slug = 'ada', bio = 'Bakes <a lot>.', photo = '/uploads/ada.jpg'")
        .execute(&site.pool)
        .await
        .unwrap();
    let post = "{% if author %}[{{ author.name }}|{{ author.bio }}|{{ author.photo | safe }}]{% endif %}\
        {% for p in related_posts %}({{ p.title }}|{{ p.url | safe }}|{{ p.cover_image | safe }}|{{ p.content | safe }}|{{ p.tags.0.name }}){% endfor %}";
    site.use_theme(&[
        ("templates/index.html", ""),
        ("templates/tag.html", ""),
        ("templates/post.html", post),
    ])
    .await;

    let page = site.get("/post/lemon-cake").await.body;
    assert!(
        page.contains("[Ada|Bakes &lt;a lot&gt;.|/uploads/ada.jpg]"),
        "{page}"
    );
    let card = "(Plum tart|/post/plum-tart|https://example.com/plum.jpg|Six plums.|cake)";
    assert!(page.contains(card), "{page}");
}

#[tokio::test]
async fn google_may_show_a_public_cover_large() {
    let mut site = TestSite::with_owner().await;
    let url = site.publish("Lemon cake", "published").await;
    let large = r#"<meta name="robots" content="max-image-preview:large">"#;
    assert!(site.get(&url).await.body.contains(large));
    // Pages search engines skip still say only that.
    assert!(!site.get("/search?q=cake").await.body.contains(large));
}
