//! Writing posts, and what visitors (and search engines) see.

use axum::body::Body;
use axum::http::{Request, StatusCode};

use super::{ADMIN_EMAIL, ADMIN_PASSWORD, TestSite};

#[tokio::test]
async fn a_published_post_shows_up_everywhere() {
    let mut site = TestSite::with_owner().await;
    let url = site.publish("Hello World", "published").await;
    site.new_visitor();

    let post = site.get(&url).await;
    assert_eq!(post.status, StatusCode::OK);
    assert!(
        post.body.contains("<strong>text</strong>"),
        "Markdown is rendered"
    );
    assert!(
        post.body.contains("rel=\"canonical\""),
        "SEO tags are there"
    );
    assert!(
        post.body
            .contains(r#"<meta name="generator" content="Bloogla">"#),
        "says it runs Bloogla, without the version"
    );

    for (path, what) in [
        ("/", "home page"),
        ("/rss.xml", "feed"),
        ("/sitemap.xml", "sitemap"),
        ("/search?q=hello", "search"),
    ] {
        let page = site.get(path).await;
        assert_eq!(page.status, StatusCode::OK, "{what}");
        assert!(
            page.body.contains("hello-world"),
            "the post is in the {what}"
        );
    }
}

#[tokio::test]
async fn drafts_stay_hidden() {
    let mut site = TestSite::with_owner().await;
    let url = site.publish("Secret Plans", "draft").await;
    site.new_visitor();

    assert_eq!(site.get(&url).await.status, StatusCode::NOT_FOUND);
    for path in ["/", "/rss.xml", "/sitemap.xml", "/search?q=secret"] {
        assert!(
            !site.get(path).await.body.contains("secret-plans"),
            "{path}"
        );
    }
}

#[tokio::test]
async fn a_changed_address_redirects_to_the_new_one() {
    let mut site = TestSite::with_owner().await;
    site.publish("First Title", "published").await;
    let id: i64 = sqlx::query_scalar("SELECT id FROM posts")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    site.post(
        &format!("/admin/posts/{id}/edit"),
        &[
            ("title", "Better Title"),
            ("slug", "better-title"),
            ("content", "Text"),
            ("status", "published"),
        ],
    )
    .await;

    let old = site.get("/post/first-title").await;
    assert_eq!(old.status, StatusCode::PERMANENT_REDIRECT);
    assert_eq!(old.location(), "/post/better-title");
}

#[tokio::test]
async fn comments_wait_for_approval() {
    let mut site = TestSite::with_owner().await;
    let url = site.publish("Talk To Me", "published").await;
    site.new_visitor();

    // The form notes when the page was opened; people take a few seconds.
    let opened = (chrono::Utc::now().timestamp() - 30) * 1000;
    let sent = site
        .post(
            &format!("{url}/comments"),
            &[
                ("name", "Reader"),
                ("content", "Nice post, thanks!"),
                ("ts", &opened.to_string()),
            ],
        )
        .await;
    assert!(sent.location().contains("comment=pending"));
    assert!(!site.get(&url).await.body.contains("Nice post, thanks!"));

    let waiting: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM comments WHERE status = 'pending'")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(waiting, 1);
}

#[tokio::test]
async fn unknown_addresses_get_a_404_page() {
    let mut site = TestSite::with_owner().await;
    let page = site.get("/no/such/page").await;
    assert_eq!(page.status, StatusCode::NOT_FOUND);
    assert!(
        page.body.contains("<html"),
        "the theme's page, not a bare error"
    );
}

#[tokio::test]
async fn tags_typed_in_the_editor_are_created_once() {
    let mut site = TestSite::with_owner().await;
    for title in ["Ferry Day", "Ferry Night"] {
        let page = site
            .post(
                "/admin/posts",
                &[
                    ("title", title),
                    ("content", "Text"),
                    ("status", "published"),
                    // "travel" is the same tag as "Travel".
                    ("new_tags", "Travel, Istanbul"),
                    ("new_tags", "travel"),
                ],
            )
            .await;
        assert_eq!(page.status, StatusCode::SEE_OTHER);
    }
    let tags: Vec<String> = sqlx::query_scalar("SELECT name FROM tags ORDER BY name")
        .fetch_all(&site.pool)
        .await
        .unwrap();
    assert_eq!(tags, ["Istanbul", "Travel"]);
    site.new_visitor();
    let tag_page = site.get("/tag/travel").await;
    assert!(tag_page.body.contains("ferry-day") && tag_page.body.contains("ferry-night"));
}

#[tokio::test]
async fn tags_used_only_by_drafts_stay_private() {
    let mut site = TestSite::with_owner().await;
    for (title, status, tag) in [
        ("Hello world", "published", "Travel"),
        ("Announcing Project Falcon", "draft", "Project Falcon"),
    ] {
        let page = site
            .post(
                "/admin/posts",
                &[
                    ("title", title),
                    ("content", "Text"),
                    ("status", status),
                    ("new_tags", tag),
                ],
            )
            .await;
        assert_eq!(page.status, StatusCode::SEE_OTHER);
    }

    // Only tags the site shows are suggested for the menu.
    let settings = site.get("/admin/themes").await;
    assert!(settings.body.contains("/tag/travel"));
    assert!(!settings.body.contains("/tag/project-falcon"));

    site.new_visitor();
    let home = site.get("/").await;
    assert!(home.body.contains("/tag/travel"));
    assert!(
        !home.body.contains("Project Falcon"),
        "a draft's tag is shown on the site"
    );
    assert_eq!(site.get("/tag/travel").await.status, StatusCode::OK);
    assert_eq!(
        site.get("/tag/project-falcon").await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn publish_times_are_typed_in_the_site_time_zone() {
    let mut site = TestSite::with_owner().await;
    let saved = site
        .post(
            "/admin/settings/general",
            &[("blog_name", "Test Blog"), ("timezone", "Europe/Istanbul")],
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK);

    // Scheduled for 09:00 in Istanbul (UTC+3).
    site.post(
        "/admin/posts",
        &[
            ("title", "Morning Post"),
            ("content", "Text"),
            // What the Publish button sends: the date makes it wait.
            ("status", "published"),
            ("published_at", "2030-06-01T09:00"),
        ],
    )
    .await;
    let stored: String = sqlx::query_scalar("SELECT published_at FROM posts")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(stored, "2030-06-01 06:00:00");
    let status: String = sqlx::query_scalar("SELECT status FROM posts")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(status, "scheduled");

    let id: i64 = sqlx::query_scalar("SELECT id FROM posts")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    let editor = site.get(&format!("/admin/posts/{id}/edit")).await;
    assert!(
        editor.body.contains("value=\"2030-06-01T09:00\""),
        "shown in local time"
    );

    // Saved again with a date that has passed, it's out.
    site.post(
        &format!("/admin/posts/{id}/edit"),
        &[
            ("title", "Morning Post"),
            ("content", "Text"),
            ("status", "published"),
            ("published_at", "2020-06-01T09:00"),
        ],
    )
    .await;
    let status: String = sqlx::query_scalar("SELECT status FROM posts")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(status, "published");
}

#[tokio::test]
async fn views_are_counted_and_saved_together() {
    use crate::handlers::site::analytics::{record_view, save_views};
    let mut site = TestSite::with_owner().await;
    site.publish("Popular Post", "published").await;
    let id: i64 = sqlx::query_scalar("SELECT id FROM posts WHERE slug = 'popular-post'")
        .fetch_one(&site.pool)
        .await
        .unwrap();

    // Many visitors at once only change memory; one save writes them all.
    for _ in 0..250 {
        record_view(id, Some("news.example".to_string()));
    }
    save_views(&site.pool).await;

    let views: i64 = sqlx::query_scalar("SELECT views FROM posts WHERE id = ?")
        .bind(id)
        .fetch_one(&site.pool)
        .await
        .unwrap();
    let today: i64 = sqlx::query_scalar("SELECT views FROM daily_views WHERE post_id = ?")
        .bind(id)
        .fetch_one(&site.pool)
        .await
        .unwrap();
    let referred: i64 =
        sqlx::query_scalar("SELECT views FROM daily_referrers WHERE host = 'news.example'")
            .fetch_one(&site.pool)
            .await
            .unwrap();
    assert_eq!((views, today, referred), (250, 250, 250));
}

/// A tag page, or a later page of the home page, names itself as its real
/// address; pointing search engines at the home page would hide it from them.
#[tokio::test]
async fn lists_of_posts_have_their_own_canonical_address() {
    let mut site = TestSite::with_owner().await;
    site.post(
        "/admin/settings/general",
        &[("posts_per_page", "1"), ("nav_menu", "")],
    )
    .await;
    for title in ["First", "Second"] {
        site.post(
            "/admin/posts",
            &[
                ("title", title),
                ("content", "Text."),
                ("status", "published"),
                ("new_tags", "Recipes"),
            ],
        )
        .await;
    }
    site.new_visitor();
    let canonical = |body: &str| {
        let start = body
            .find(r#"<link rel="canonical" href=""#)
            .expect("a canonical link")
            + 28;
        body[start..start + body[start..].find('"').unwrap()].to_string()
    };
    let home = canonical(&site.get("/").await.body);
    assert!(!home.contains("page="), "{home}");
    let page_two = canonical(&site.get("/?page=2").await.body);
    assert!(page_two.ends_with("/?page=2"), "{page_two}");
    let tag = canonical(&site.get("/tag/recipes").await.body);
    assert!(tag.ends_with("/tag/recipes"), "{tag}");
    let tag_two = canonical(&site.get("/tag/recipes?page=2").await.body);
    assert!(tag_two.ends_with("/tag/recipes?page=2"), "{tag_two}");
}

/// The editor's writing area has a name for screen readers ("Post text" or
/// "Page text"; editor.js puts it on the writing area).
#[tokio::test]
async fn the_writing_area_is_named_for_screen_readers() {
    let mut site = TestSite::with_owner().await;
    let post = site.get("/admin/posts/new").await.body;
    assert!(post.contains(r#"data-text-writing-area="Post text""#));
    let page = site.get("/admin/pages/new").await.body;
    assert!(page.contains(r#"data-text-writing-area="Page text""#));
}

/// Formulas are drawn by KaTeX, which comes with Bloogla and loads only on
/// pages that have a formula.
#[tokio::test]
async fn posts_with_formulas_load_katex_and_others_dont() {
    let mut site = TestSite::with_owner().await;
    for (title, content) in [
        ("Water", "Water is $H_2O$.\n\n$$\nE = mc^2\n$$"),
        ("Prices", "It costs $5 and $10."),
    ] {
        site.post(
            "/admin/posts",
            &[
                ("title", title),
                ("content", content),
                ("status", "published"),
            ],
        )
        .await;
    }
    site.new_visitor();

    let water = site.get("/post/water").await;
    assert!(
        water
            .body
            .contains(r#"<span data-math-style="inline">H_2O</span>"#)
    );
    assert!(
        water
            .body
            .contains(r#"<script defer src="/static/katex/katex.min.js"></script>"#)
    );
    let prices = site.get("/post/prices").await;
    assert!(prices.body.contains("It costs $5 and $10."));
    assert!(!prices.body.contains("katex"));

    // Everything it needs is served by Bloogla itself.
    for file in [
        "/static/katex/katex.min.js",
        "/static/katex/katex.min.css",
        "/static/katex/fonts/KaTeX_Main-Regular.woff2",
        "/static/js/math.js",
    ] {
        assert_eq!(site.get(file).await.status, StatusCode::OK, "{file}");
    }
}

#[tokio::test]
async fn a_draft_can_be_shared_with_a_private_link() {
    let mut site = TestSite::with_owner().await;
    let address = site.publish("Spring menu", "draft").await;
    let id: i64 = sqlx::query_scalar("SELECT id FROM posts WHERE slug = 'spring-menu'")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    let editor = format!("/admin/posts/{id}/edit");
    assert!(site.get(&editor).await.body.contains("Create a link"));

    assert_eq!(
        site.post(&format!("/admin/posts/{id}/share"), &[])
            .await
            .status,
        StatusCode::OK
    );
    let editor_page = site.get(&editor).await.body;
    let start = editor_page
        .find("/preview/")
        .expect("the editor shows the link");
    let link: String = editor_page[start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '/')
        .collect();

    // A visitor with the link reads the draft; nobody else finds it.
    site.new_visitor();
    let preview = site.get(&link).await;
    assert_eq!(preview.status, StatusCode::OK);
    assert!(preview.body.contains("Spring menu"));
    assert!(
        preview
            .body
            .contains(r#"<meta name="robots" content="noindex">"#)
    );
    assert_eq!(preview.header("cache-control"), "no-store");
    assert_eq!(preview.header("referrer-policy"), "no-referrer");
    assert_eq!(site.get(&address).await.status, StatusCode::NOT_FOUND);
    assert_eq!(
        site.get("/preview/0123456789abcdef0123456789abcdef")
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    // Reading it isn't a view.
    crate::handlers::site::analytics::save_views(&site.pool).await;
    let views: i64 = sqlx::query_scalar("SELECT views FROM posts WHERE id = ?")
        .bind(id)
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(views, 0);

    // Stop sharing: the link stops working.
    site.sign_in(ADMIN_EMAIL, ADMIN_PASSWORD).await;
    let stop =
        Request::delete(format!("/admin/posts/{id}/share")).header("sec-fetch-site", "same-origin");
    assert_eq!(site.send(stop, Body::empty()).await.status, StatusCode::OK);
    site.new_visitor();
    assert_eq!(site.get(&link).await.status, StatusCode::NOT_FOUND);

    // Shared again and then published: the link leads to the post itself.
    site.sign_in(ADMIN_EMAIL, ADMIN_PASSWORD).await;
    site.post(&format!("/admin/posts/{id}/share"), &[]).await;
    let token: String = sqlx::query_scalar("SELECT preview_token FROM posts WHERE id = ?")
        .bind(id)
        .fetch_one(&site.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE posts SET status = 'published' WHERE id = ?")
        .bind(id)
        .execute(&site.pool)
        .await
        .unwrap();
    site.new_visitor();
    let published = site.get(&format!("/preview/{token}")).await;
    assert_eq!(published.status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(published.location(), address);
}

#[tokio::test]
async fn authors_cant_share_someone_elses_draft() {
    let mut site = TestSite::with_owner().await;
    site.publish("Owner's draft", "draft").await;
    let id: i64 = sqlx::query_scalar("SELECT id FROM posts WHERE slug = 'owner-s-draft'")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    let password = "Author-Pass-123!";
    let hash = crate::app::security::hash_password(password).unwrap();
    sqlx::query("INSERT INTO users (email, password_hash, name, role) VALUES ('author@example.com', ?, 'Author', 'author')")
        .bind(hash)
        .execute(&site.pool)
        .await
        .unwrap();
    site.new_visitor();
    site.sign_in("author@example.com", password).await;

    let shared = site.post(&format!("/admin/posts/{id}/share"), &[]).await;
    assert_eq!(shared.status, StatusCode::NOT_FOUND);
    let token: Option<String> = sqlx::query_scalar("SELECT preview_token FROM posts WHERE id = ?")
        .bind(id)
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert!(token.is_none());
}

#[tokio::test]
async fn the_archive_lists_every_post_by_year() {
    let mut site = TestSite::with_owner().await;
    site.publish("Winter <soup>", "published").await;
    site.publish("Hidden draft", "draft").await;
    sqlx::query("UPDATE posts SET published_at = '2019-03-04 10:00:00' WHERE slug = 'winter-soup'")
        .execute(&site.pool)
        .await
        .unwrap();
    site.publish("This year", "published").await;
    site.new_visitor();

    let archive = site.get("/archive").await;
    assert_eq!(archive.status, StatusCode::OK);
    let body = archive.body;
    assert!(body.contains("<h2>2019</h2>"));
    assert!(body.contains(r#"<a href="/post/winter-soup">Winter &lt;soup&gt;</a> · Mar 4"#));
    assert!(body.contains("This year"));
    assert!(!body.contains("Hidden draft"));
    // Newest first.
    assert!(body.find("This year") < body.find("Winter &lt;soup&gt;"));
    assert!(body.contains(r#"<link rel="canonical" href="#));
}

#[tokio::test]
async fn a_page_called_archive_keeps_its_address() {
    let mut site = TestSite::with_owner().await;
    site.post(
        "/admin/pages",
        &[
            ("title", "Archive"),
            ("content", "Our own list of old things."),
            ("status", "published"),
        ],
    )
    .await;
    site.new_visitor();
    assert!(
        site.get("/archive")
            .await
            .body
            .contains("Our own list of old things.")
    );
}

#[tokio::test]
async fn lists_of_posts_always_have_a_description_for_search_results() {
    let mut site = TestSite::with_owner().await;
    site.post(
        "/admin/posts",
        &[
            ("title", "Basil"),
            ("content", "Green."),
            ("status", "published"),
            ("new_tags", "Garden"),
        ],
    )
    .await;
    site.new_visitor();

    // A new site has no description yet: the home page still gets one.
    let home = site.get("/").await.body;
    assert!(home.contains(r#"<meta name="description" content="The latest posts on Test Blog.">"#));
    // Each tag page describes itself, instead of repeating the site's.
    let tag = site.get("/tag/garden").await.body;
    assert!(
        tag.contains(r#"<meta name="description" content="Posts about Garden on Test Blog.">"#)
    );
}

#[tokio::test]
async fn each_tag_has_its_own_feed() {
    let mut site = TestSite::with_owner().await;
    for (title, tag) in [("Lemon Cake", "Recipes"), ("Rainy Lisbon", "Travel")] {
        site.post(
            "/admin/posts",
            &[
                ("title", title),
                ("content", "Text"),
                ("status", "published"),
                ("new_tags", tag),
            ],
        )
        .await;
    }
    site.new_visitor();

    let feed = site.get("/tag/recipes/rss.xml").await;
    assert_eq!(feed.status, StatusCode::OK);
    assert!(feed.header("content-type").starts_with("application/xml"));
    assert!(feed.body.contains("lemon-cake"));
    assert!(!feed.body.contains("rainy-lisbon"), "only the tag's posts");
    assert!(feed.body.contains("/tag/recipes/rss.xml\" rel=\"self\""));

    let tag_page = site.get("/tag/recipes").await;
    assert!(
        tag_page.body.contains("/tag/recipes/rss.xml\">"),
        "feed readers can find it from the tag page"
    );
    assert_eq!(
        site.get("/tag/no-such-tag/rss.xml").await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn the_editor_reminds_about_pictures_without_a_description() {
    let mut site = TestSite::with_owner().await;
    site.post(
        "/admin/posts",
        &[
            ("title", "Holiday"),
            (
                "content",
                "![](/uploads/a.jpg)\n\n![The sea at dawn](/uploads/b.jpg)",
            ),
            ("status", "draft"),
        ],
    )
    .await;
    let reminder = "1 picture in this post has no description";
    assert!(
        site.get("/admin/posts/1/edit")
            .await
            .body
            .contains(reminder)
    );

    site.post(
        "/admin/posts/1/edit",
        &[
            ("title", "Holiday"),
            ("content", "![A beach](/uploads/a.jpg)"),
            ("status", "draft"),
        ],
    )
    .await;
    assert!(
        !site
            .get("/admin/posts/1/edit")
            .await
            .body
            .contains(reminder)
    );
}

#[tokio::test]
async fn a_site_without_an_icon_shows_bloogla_s_logo() {
    let mut site = TestSite::with_owner().await;
    site.new_visitor();
    let home = site.get("/").await.body;
    assert!(home.contains(r#"<link rel="icon" href="/static/img/logo.svg" type="image/svg+xml">"#));
    assert!(home.contains(r#"<link rel="apple-touch-icon" href="/static/img/logo-180.png">"#));

    let favicon = site.get("/favicon.ico").await;
    assert_eq!(favicon.status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(favicon.location(), "/static/img/logo-180.png");
    for (path, kind) in [
        ("/static/img/logo.svg", "image/svg+xml"),
        ("/static/img/logo-180.png", "image/png"),
    ] {
        let file = site.get(path).await;
        assert_eq!(file.status, StatusCode::OK, "{path}");
        assert!(file.header("content-type").starts_with(kind), "{path}");
    }

    // An icon chosen in Settings takes its place.
    site.sign_in(ADMIN_EMAIL, ADMIN_PASSWORD).await;
    let saved = site
        .post(
            "/admin/settings/general",
            &[
                ("blog_name", "Test Blog"),
                ("language", "en"),
                ("site_icon", "/uploads/icon.png"),
            ],
        )
        .await;
    assert!(saved.body.contains("Saved."), "{}", saved.body);
    site.new_visitor();
    assert!(!site.get("/").await.body.contains("logo.svg"));
    assert_eq!(
        site.get("/favicon.ico").await.location(),
        "/uploads/icon.png"
    );
}

#[tokio::test]
async fn a_post_links_to_the_older_and_newer_post() {
    let mut site = TestSite::with_owner().await;
    // Saved within the same second, so the order also checks the tie-break.
    // (Themes write addresses with `/` escaped as `&#x2F;`.)
    site.publish("First post", "published").await;
    site.publish("Hidden draft", "draft").await;
    let middle = site.publish("Second post", "published").await;
    site.publish("Third post", "published").await;
    site.new_visitor();

    let page = site.get(&middle).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(
        page.body
            .contains(r#"href="&#x2F;post&#x2F;first-post" rel="prev""#),
        "links to the older post"
    );
    assert!(
        page.body
            .contains(r#"href="&#x2F;post&#x2F;third-post" rel="next""#),
        "links to the newer post, skipping the draft"
    );
    assert!(!page.body.contains("hidden-draft"));

    let first = site.get("/post/first-post").await;
    assert!(!first.body.contains(r#"rel="prev""#), "nothing is older");
}

/// What SQLite plans to do for a query, one step per line.
async fn query_plan(site: &TestSite, query: &str) -> String {
    let steps: Vec<(i64, i64, i64, String)> =
        sqlx::query_as(&format!("EXPLAIN QUERY PLAN {query}"))
            .fetch_all(&site.pool)
            .await
            .expect("query plan");
    steps
        .into_iter()
        .map(|(_, _, _, step)| step)
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn post_pages_read_small_indexes_not_every_post() {
    // Each post page runs these. Reading the posts table itself means reading
    // every post's whole text, which once limited a small server to about 60
    // pages a second.
    let site = TestSite::with_owner().await;
    for newer in [false, true] {
        let plan = query_plan(&site, &crate::db::posts::lists::neighbour_query(newer)).await;
        assert!(
            plan.contains("COVERING INDEX idx_posts_listed"),
            "older/newer post: {plan}"
        );
    }
    let plan = query_plan(&site, &crate::db::tags::list_public_query()).await;
    assert!(
        plan.contains("COVERING INDEX idx_posts_listed"),
        "tags in use: {plan}"
    );
    // A page of posts reads only its own posts, in the index's order,
    // instead of reading and sorting them all first.
    let plan = query_plan(
        &site,
        &crate::db::posts::lists::list_query(crate::db::posts::LISTED_POST_FILTER),
    )
    .await;
    assert!(
        plan.contains("idx_posts_listed") && !plan.contains("TEMP B-TREE"),
        "a page of posts: {plan}"
    );
    let plan = query_plan(&site, "SELECT post_id FROM post_tags WHERE tag_id = 1").await;
    assert!(plan.contains("idx_post_tags_tag"), "a tag's posts: {plan}");
}

#[tokio::test]
async fn a_news_site_is_ready_for_google_news() {
    let mut site = TestSite::with_owner().await;
    let breaking = site.publish("Breaking story", "published").await;
    site.publish("Old story", "published").await;
    sqlx::query(
        "UPDATE posts SET published_at = datetime('now', '-3 days') WHERE slug = 'old-story'",
    )
    .execute(&site.pool)
    .await
    .unwrap();

    // Off until the owner says the site publishes news.
    assert_eq!(
        site.get_as_visitor("/news-sitemap.xml").await.status,
        StatusCode::NOT_FOUND
    );
    assert!(
        site.get_as_visitor(&breaking)
            .await
            .body
            .contains(r#""BlogPosting""#)
    );
    assert!(
        !site
            .get_as_visitor("/robots.txt")
            .await
            .body
            .contains("news-sitemap")
    );

    let saved = site
        .post(
            "/admin/settings/general",
            &[
                ("blog_name", "Tech News"),
                ("language", "en"),
                ("news_site", "1"),
            ],
        )
        .await;
    assert!(saved.body.contains("Saved."), "{}", saved.body);

    assert!(
        site.get_as_visitor(&breaking)
            .await
            .body
            .contains(r#""NewsArticle""#)
    );
    let news = site.get_as_visitor("/news-sitemap.xml").await;
    assert_eq!(news.status, StatusCode::OK);
    assert!(news.header("content-type").contains("xml"));
    for part in [
        "<news:name>Tech News</news:name>",
        "<news:language>en</news:language>",
        "<news:title>Breaking story</news:title>",
        "/post/breaking-story</loc>",
    ] {
        assert!(news.body.contains(part), "{part}");
    }
    assert!(!news.body.contains("old-story"), "only the last two days");
    assert!(
        site.get_as_visitor("/robots.txt")
            .await
            .body
            .contains("/news-sitemap.xml")
    );
}

/// Save post 1 as someone who opened it when it had this `version`.
async fn save_opened_at(site: &mut TestSite, version: &str, content: &str) -> super::Page {
    site.post(
        "/admin/posts/1/edit",
        &[
            ("title", "Shared story"),
            ("content", content),
            ("status", "published"),
            ("new_tags", content),
            ("version", version),
        ],
    )
    .await
}

#[tokio::test]
async fn saving_over_someone_elses_changes_asks_first() {
    let mut site = TestSite::with_owner().await;
    site.publish("Shared story", "published").await;
    let editor = site.get("/admin/posts/1/edit").await.body;
    assert!(editor.contains(r#"name="version" value="0""#), "{editor}");

    // Two people opened it; the first one saves.
    let first = save_opened_at(&mut site, "0", "Adas").await;
    assert_eq!(first.status, StatusCode::SEE_OTHER);

    // The second is told, keeps their text, and nothing is changed: not the
    // tags either.
    let second = save_opened_at(&mut site, "0", "Bens").await;
    assert_eq!(second.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        second.body.contains("saved somewhere else"),
        "{}",
        second.body
    );
    assert!(second.body.contains(">Bens</textarea>"));
    assert!(second.body.contains(r#"name="version" value="1""#));
    assert!(site.get("/post/shared-story").await.body.contains("Adas"));
    assert_eq!(site.get("/tag/bens").await.status, StatusCode::NOT_FOUND);

    // Saving again goes through; the other text stays as an earlier version.
    let again = save_opened_at(&mut site, "1", "Bens").await;
    assert_eq!(again.status, StatusCode::SEE_OTHER);
    let kept: Vec<String> =
        sqlx::query_scalar("SELECT content FROM post_revisions ORDER BY id DESC LIMIT 1")
            .fetch_all(&site.pool)
            .await
            .unwrap();
    assert_eq!(kept, ["Adas"]);
}

#[tokio::test]
async fn unpublishing_from_the_list_counts_as_a_change() {
    let mut site = TestSite::with_owner().await;
    site.publish("Shared story", "published").await;
    site.post("/admin/posts/bulk", &[("action", "draft"), ("ids", "1")])
        .await;
    let status: String = sqlx::query_scalar("SELECT status FROM posts")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(status, "draft");
    // An editor opened before doesn't publish it again unnoticed.
    let saved = save_opened_at(&mut site, "0", "Text").await;
    assert_eq!(saved.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn a_post_is_saved_completely_or_not_at_all() {
    let mut site = TestSite::with_owner().await;
    site.publish("Shared story", "published").await;
    // Keeping the earlier version fails, like on a full disk.
    sqlx::query(
        "CREATE TRIGGER full_disk BEFORE INSERT ON post_revisions
         BEGIN SELECT RAISE(ABORT, 'full'); END",
    )
    .execute(&site.pool)
    .await
    .unwrap();
    let saved = save_opened_at(&mut site, "0", "New text").await;
    assert_eq!(saved.status, StatusCode::INTERNAL_SERVER_ERROR);
    let (content, version): (String, i64) = sqlx::query_as("SELECT content, version FROM posts")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!((content.as_str(), version), ("Some **text** to read.", 0));
    assert_eq!(
        site.get("/tag/new-text").await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn a_title_with_line_breaks_becomes_one_line() {
    let mut site = TestSite::with_owner().await;
    site.post(
        "/admin/posts",
        &[("title", " A long\r\n title "), ("status", "published")],
    )
    .await;
    let title: String = sqlx::query_scalar("SELECT title FROM posts")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(title, "A long title");
}

#[tokio::test]
async fn a_draft_opened_again_is_published_with_todays_date() {
    let mut site = TestSite::with_owner().await;
    site.publish("Slow story", "draft").await;
    sqlx::query("UPDATE posts SET published_at = '2026-01-05 10:00:00'")
        .execute(&site.pool)
        .await
        .unwrap();
    // The day it was first saved isn't offered as its publish date...
    let editor = site.get("/admin/posts/1/edit").await.body;
    assert!(!editor.contains("2026-01-05T"), "{editor}");
    // ...but a published post keeps its own.
    sqlx::query("UPDATE posts SET status = 'published'")
        .execute(&site.pool)
        .await
        .unwrap();
    let editor = site.get("/admin/posts/1/edit").await.body;
    assert!(editor.contains(r#"value="2026-01-05T10:00""#));
}

#[tokio::test]
async fn the_editor_shows_the_active_themes_boxes() {
    let mut site = TestSite::with_owner().await;
    site.post(
        "/admin/posts",
        &[
            ("title", "Boxes"),
            ("content", "[recipe \"Two <b>eggs</b>\" serves=\"4\"]"),
            ("status", "published"),
        ],
    )
    .await;
    let before = site.get("/admin/posts/1/edit").await.body;
    assert!(!before.contains("recipe&quot;"), "Default has no such box");

    site.use_theme(&[(
        "shortcodes/recipe.html",
        "<aside>{% for line in args %}{{ line }}{% endfor %} for {{ params.serves }}</aside>",
    )])
    .await;
    let editor = site.get("/admin/posts/1/edit").await.body;
    let boxes = editor
        .split("data-theme-boxes=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("the editor gets the theme's boxes")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    let boxes: serde_json::Value =
        serde_json::from_str(&boxes).unwrap_or_else(|e| panic!("{e}: {boxes}"));
    let recipe = boxes["boxes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["name"] == "recipe")
        .expect("a box from the active theme");
    assert_eq!(recipe["lines"], true);
    assert_eq!(recipe["settings"][0]["label"], "Serves");
    let drawn = &boxes["drawn"]["[recipe \"Two <b>eggs</b>\" serves=\"4\"]"];
    assert_eq!(
        drawn.as_str().map(str::trim),
        Some("<aside>Two eggs for 4</aside>"),
        "drawn by the theme, without the HTML in its text"
    );
}
