//! Reader comments: the form under each post, and the approved comments
//! shown there. Moderation is in `handlers/admin/comments.rs`.

use std::collections::HashMap;
use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum_extra::extract::Form;
use serde::{Deserialize, Serialize};

use crate::app::state::AppState;
use crate::content::markdown::excerpt;
use crate::content::text::{display_date, escape_html};
use crate::db::comments::{self, NewComment};
use crate::db::posts;
use crate::db::settings::{self, CommentMode};
use crate::i18n::Lang;
use crate::server::routes::post_path;

/// Humans take longer than this between opening a post and sending a comment.
const MIN_SECONDS_TO_WRITE: i64 = 3;
/// Comments with more links than this always wait for approval.
const MAX_LINKS_WITHOUT_REVIEW: usize = 2;

/// An approved comment, ready for themes.
#[derive(Serialize)]
pub struct PublicComment {
    pub id: i64,
    pub author: String,
    pub date: String,
    /// Escaped text with paragraphs; safe to print with `| safe`.
    pub html: String,
    /// The name on the comment this one answers (`None` when it answers none).
    pub reply_to: Option<String>,
}

/// Approved comments on a post, oldest first, each followed by its replies.
/// Replies to a reply join the same conversation, so there's one level.
pub async fn approved_for(state: &AppState, post_id: i64, lang: Lang) -> Vec<PublicComment> {
    let tz = settings::load(&state.pool).await.timezone;
    // Every comment's name, and the comment its conversation started with. A
    // reply always comes after what it answers, so that one is known already.
    // (If it was deleted or isn't approved, the reply stands on its own.)
    let mut seen: HashMap<i64, (String, i64)> = HashMap::new();
    let mut list = Vec::new();
    for comment in comments::list_approved_for_post(&state.pool, post_id).await {
        let answers = comment.parent_id.and_then(|parent| seen.get(&parent));
        let (reply_to, start) = match answers {
            Some((name, start)) => (Some(name.clone()), *start),
            None => (None, comment.id),
        };
        seen.insert(comment.id, (comment.author_name.clone(), start));
        list.push((
            start,
            PublicComment {
                id: comment.id,
                author: comment.author_name,
                date: display_date(lang, tz, &comment.created_at),
                html: paragraphs(&comment.content),
                reply_to,
            },
        ));
    }
    // Sorting keeps the order inside each conversation.
    list.sort_by_key(|(start, _)| *start);
    list.into_iter().map(|(_, comment)| comment).collect()
}

/// Plain text to escaped HTML paragraphs (blank lines split paragraphs).
pub fn paragraphs(text: &str) -> String {
    text.split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| format!("<p>{}</p>", escape_html(p).replace('\n', "<br>")))
        .collect()
}

/// Message shown above the comment form after submitting.
pub fn notice(code: Option<&str>) -> Option<&'static str> {
    match code? {
        "pending" => Some("Thanks! Your comment will appear once it's approved."),
        "slow" => Some("You've sent several comments in a short time. Please wait a few minutes."),
        "invalid" => Some("Please add your name and a comment (up to 5,000 characters)."),
        _ => None,
    }
}

#[derive(Deserialize)]
pub struct CommentForm {
    name: String,
    #[serde(default)]
    email: String,
    content: String,
    /// The comment this one answers ("Reply" fills it in).
    parent_id: Option<i64>,
    /// Hidden field; people never fill it in, many bots do.
    #[serde(default)]
    website: String,
    /// Set by the page's script when the post was opened (Unix milliseconds).
    #[serde(default)]
    ts: String,
}

/// POST /post/:slug/comments -> Add a comment.
pub async fn submit(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(form): Form<CommentForm>,
) -> Response {
    let mode = settings::load(&state.pool).await.comments;
    let post_id = posts::find_public_post_id(&state.pool, &slug).await;
    let (Some(post_id), false) = (post_id, mode == CommentMode::Off) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let back = |query: &str, anchor: &str| {
        let path = post_path(&slug, false);
        Redirect::to(&format!("{path}{query}#{anchor}")).into_response()
    };

    // Bots: act as if it worked, store nothing.
    let opened_at = form.ts.trim().parse::<i64>().ok();
    let too_fast =
        opened_at.is_some_and(|t| chrono::Utc::now().timestamp() - t / 1000 < MIN_SECONDS_TO_WRITE);
    if !form.website.trim().is_empty() || too_fast {
        return back("?comment=pending", "comments");
    }

    let name = form.name.trim();
    let content = form.content.trim();
    let email = form.email.trim();
    let valid = (1..=80).contains(&name.chars().count())
        && (2..=5000).contains(&content.chars().count())
        && email.len() <= 200
        && (email.is_empty() || email.contains('@'));
    if !valid {
        return back("?comment=invalid", "comments");
    }

    if !super::is_within_rate_limit(&state, peer, &headers) {
        return back("?comment=slow", "comments");
    }

    let links = content.matches("http://").count() + content.matches("https://").count();
    let needs_review =
        mode == CommentMode::Moderated || opened_at.is_none() || links > MAX_LINKS_WITHOUT_REVIEW;
    let status = if needs_review { "pending" } else { "approved" };

    // An answer to a comment that's gone becomes a comment of its own.
    let parent_id = match form.parent_id {
        Some(id) if comments::is_approved_on(&state.pool, id, post_id).await => Some(id),
        _ => None,
    };
    let comment = NewComment {
        post_id,
        author_name: name,
        author_email: email,
        content,
        status,
        created_at: None,
        parent_id,
    };
    let id = match comments::create(&state.pool, &comment).await {
        Ok(id) => id,
        Err(e) => {
            tracing::error!("Failed to save comment: {e}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };

    if needs_review {
        let title = posts::find_title(&state.pool, post_id).await;
        crate::app::console::activity_tv(
            crate::app::console::ActivityKind::Note,
            "A comment is waiting for approval on “{title}”.",
            &title,
        );
        crate::services::email::notify_new_comment(
            &state,
            title,
            name.to_string(),
            excerpt(content, 300),
        );
        back("?comment=pending", "comments")
    } else {
        back("", &format!("comment-{id}"))
    }
}

#[cfg(test)]
mod tests {
    use super::paragraphs;

    #[test]
    fn comment_text_is_escaped_into_paragraphs() {
        assert_eq!(
            paragraphs("Hi <b>there</b>\nline two\n\n\nNext & last"),
            "<p>Hi &lt;b&gt;there&lt;/b&gt;<br>line two</p><p>Next &amp; last</p>"
        );
    }
}
