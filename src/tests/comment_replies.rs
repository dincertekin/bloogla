//! Answering comments: readers under the post, and the owner in the admin.

use axum::http::StatusCode;

use super::TestSite;

/// Send a comment as a reader; `answers` is the comment it answers, or "".
async fn comment(site: &mut TestSite, name: &str, answers: &str) {
    let opened = (chrono::Utc::now().timestamp_millis() - 60_000).to_string();
    let sent = site
        .post(
            "/post/lemon-cake/comments",
            &[
                ("name", name),
                ("content", "Hello there"),
                ("ts", &opened),
                ("parent_id", answers),
            ],
        )
        .await;
    assert_eq!(sent.status, StatusCode::SEE_OTHER);
}

/// Names under the post, in order, and whether each is shown as a reply.
async fn shown(site: &mut TestSite) -> Vec<(String, bool)> {
    let page = site.get("/post/lemon-cake").await.body;
    page.split("<article class=\"comment")
        .skip(1)
        .map(|part| {
            let name = part.split("<strong>").nth(1).unwrap();
            let name = name.split("</strong>").next().unwrap();
            (name.to_string(), part.starts_with(" comment-reply"))
        })
        .collect()
}

async fn site_with_open_comments() -> TestSite {
    let mut site = TestSite::with_owner().await;
    site.publish("Lemon cake", "published").await;
    crate::db::settings::save(&site.pool, &[("comments", "open".into())])
        .await
        .unwrap();
    site
}

#[tokio::test]
async fn replies_show_under_the_comment_they_answer() {
    let mut site = site_with_open_comments().await;
    comment(&mut site, "Ada", "").await;
    comment(&mut site, "Ben", "").await;
    comment(&mut site, "Cem", "1").await;
    comment(&mut site, "Deniz", "3").await; // answers Cem's reply
    comment(&mut site, "Eva", "999").await; // answers nothing that exists
    let names = |list: &[(&str, bool)]| -> Vec<(String, bool)> {
        list.iter().map(|(n, r)| (n.to_string(), *r)).collect()
    };
    assert_eq!(
        shown(&mut site).await,
        names(&[
            ("Ada", false),
            ("Cem", true),
            ("Deniz", true),
            ("Ben", false),
            ("Eva", false)
        ])
    );
    assert!(
        site.get("/post/lemon-cake")
            .await
            .body
            .contains("Reply to Cem")
    );
    // Which comment each answers goes along in an export.
    let export = site.get("/admin/export/wordpress.xml").await.body;
    assert!(export.contains("<wp:comment_parent>3</wp:comment_parent>"));

    // Deleting a comment keeps the answers to it.
    let gone =
        axum::http::Request::delete("/admin/comments/1").header("sec-fetch-site", "same-origin");
    site.send(gone, axum::body::Body::empty()).await;
    assert_eq!(
        shown(&mut site).await,
        names(&[
            ("Ben", false),
            ("Cem", false),
            ("Deniz", true),
            ("Eva", false)
        ])
    );
}

#[tokio::test]
async fn a_reply_from_the_admin_approves_the_comment_it_answers() {
    let mut site = site_with_open_comments().await;
    crate::db::settings::save(&site.pool, &[("comments", "moderated".into())])
        .await
        .unwrap();
    comment(&mut site, "Ada", "").await;
    assert!(shown(&mut site).await.is_empty());
    assert!(
        site.get("/admin/comments")
            .await
            .body
            .contains("Approve and reply")
    );

    let empty = site
        .post("/admin/comments/1/reply", &[("content", "  ")])
        .await;
    assert_eq!(empty.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(shown(&mut site).await.is_empty());

    let answered = site
        .post("/admin/comments/1/reply", &[("content", "Thank you!")])
        .await;
    assert_eq!(answered.header("hx-refresh"), "true");
    assert_eq!(
        shown(&mut site).await,
        [("Ada".to_string(), false), ("Owner".to_string(), true)]
    );
    let missing = site
        .post("/admin/comments/99/reply", &[("content", "Hello?")])
        .await;
    assert_eq!(missing.status, StatusCode::UNPROCESSABLE_ENTITY);

    // Only admins and editors answer here.
    site.new_visitor();
    let refused = site
        .post("/admin/comments/1/reply", &[("content", "Hi")])
        .await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
    assert_eq!(shown(&mut site).await.len(), 2);
}
