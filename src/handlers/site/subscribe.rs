//! Subscribing to new posts by email: the form on the site (when it's on
//! in Settings → Email), the link that confirms, and unsubscribing.
//! Sending is in `services/subscriptions.rs`.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum_extra::extract::Form;
use serde::Deserialize;

use super::{base_context, private_head};
use crate::app::models::Post;
use crate::app::state::AppState;
use crate::content::text::escape_html;
use crate::db::{posts, settings, subscribers};
use crate::i18n::Lang;
use crate::server::routes::post_path;
use crate::services::themes;

/// People take longer than this between opening the page and subscribing.
const MIN_SECONDS_TO_TYPE: i64 = 2;

/// The address of the form on pages that aren't a post.
pub const ANYWHERE: &str = "/subscribe/new";

/// The form themes show as `{{ subscribe_form | safe }}`, sent to `action`.
/// It uses the comment form's classes, so every theme already styles it.
pub fn form(lang: Lang, action: &str, notice: Option<&str>) -> String {
    let notice = notice
        .and_then(notice_text)
        .map(|text| {
            format!(
                r#"<p class="comment-notice" role="status">{}</p>"#,
                escape_html(lang.t(text))
            )
        })
        .unwrap_or_default();
    // When the page was opened, encrypted so it can't be made up.
    let opened = crate::app::secrets::encrypt(&chrono::Utc::now().timestamp().to_string());
    let t = |text: &'static str| escape_html(lang.t(text));
    format!(
        r#"<div class="subscribe" id="subscribe">{notice}<form class="comment-form contact-form subscribe-form" method="POST" action="{action}">
<h2>{heading}</h2>
<label>{email}<input type="email" name="email" required maxlength="200" autocomplete="email"></label>
<div class="comment-trap" aria-hidden="true"><label>Website <input type="text" name="website" tabindex="-1" autocomplete="off"></label></div>
<input type="hidden" name="opened" value="{opened}">
<button type="submit">{button}</button>
<small>{hint}</small>
</form></div>"#,
        heading = t("Get new posts by email"),
        email = t("Email"),
        button = t("Subscribe"),
        hint = t("Unsubscribe any time."),
        opened = escape_html(&opened),
        action = escape_html(action),
    )
}

/// The message shown above the form after sending (`?subscribe=…`).
fn notice_text(code: &str) -> Option<&'static str> {
    match code {
        "check" => Some("Almost done: open the email we just sent you to confirm."),
        "invalid" => Some("Please enter your email address."),
        "slow" => Some("Please wait a few minutes and try again."),
        _ => None,
    }
}

#[derive(Deserialize)]
pub struct SubscribeForm {
    email: String,
    /// Hidden field; people never fill it in, many bots do.
    #[serde(default)]
    website: String,
    /// When the page was opened, encrypted (see [`form`]).
    #[serde(default)]
    opened: String,
}

/// POST /post/:slug/subscribe -> Add the address (unconfirmed), email the
/// link that confirms it, and go back to the post.
pub async fn submit(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(form): Form<SubscribeForm>,
) -> Response {
    let site = settings::load(&state.pool).await;
    let post = posts::find_public(&state.pool, &slug, false).await;
    let (Some(post), true) = (post, site.subscriptions_on) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let path = post_path(&post.slug, false);
    match ask(&state, peer, &headers, &form).await {
        Ok(code) => Redirect::to(&format!("{path}?subscribe={code}#subscribe")).into_response(),
        Err(status) => status.into_response(),
    }
}

/// POST /subscribe/new -> The same, from any other page (the home page, a
/// category...). The answer is a short page of its own.
pub async fn submit_anywhere(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(form): Form<SubscribeForm>,
) -> Response {
    let site = settings::load(&state.pool).await;
    if !site.subscriptions_on {
        return StatusCode::NOT_FOUND.into_response();
    }
    match ask(&state, peer, &headers, &form).await {
        Ok(code) => {
            let lang = site.language;
            message_page(
                &state,
                StatusCode::OK,
                lang.t("Get new posts by email"),
                lang.t(notice_text(code).unwrap_or_default()),
            )
            .await
        }
        Err(status) => status.into_response(),
    }
}

/// Add the address (unconfirmed) and email the link that confirms it. Gives
/// back what to tell the reader, as a code for [`notice_text`].
async fn ask(
    state: &AppState,
    peer: SocketAddr,
    headers: &HeaderMap,
    form: &SubscribeForm,
) -> Result<&'static str, StatusCode> {
    // Bots: act as if it worked, keep nothing.
    let opened =
        crate::app::secrets::decrypt_sealed(&form.opened).and_then(|t| t.parse::<i64>().ok());
    let too_fast = opened.is_none_or(|t| chrono::Utc::now().timestamp() - t < MIN_SECONDS_TO_TYPE);
    if !form.website.trim().is_empty() || too_fast {
        return Ok("check");
    }

    let email = form.email.trim();
    if !crate::services::subscriber_list::is_address(email) {
        return Ok("invalid");
    }
    if !super::is_within_rate_limit(state, peer, headers) {
        return Ok("slow");
    }

    let token = crate::app::security::random_hex(24);
    match subscribers::request(&state.pool, email, &token).await {
        Ok(subscribers::RequestOutcome::Confirm(token)) => {
            crate::services::subscriptions::send_confirmation(state, email.to_string(), token);
        }
        // Said the same way, so the form doesn't tell who's subscribed.
        Ok(subscribers::RequestOutcome::AlreadyConfirmed) => {}
        Err(e) => {
            tracing::error!("Failed to save a subscriber: {e}");
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    }
    Ok("check")
}

/// GET /subscribe/:token -> The link in the confirmation email.
pub async fn confirm(State(state): State<AppState>, Path(token): Path<String>) -> Response {
    let lang = settings::load(&state.pool).await.language;
    if !subscribers::confirm(&state.pool, &token).await {
        return message_page(
            &state,
            StatusCode::NOT_FOUND,
            lang.t("This link doesn't work anymore"),
            lang.t("It may be more than a week old. Subscribe again under any post."),
        )
        .await;
    }
    crate::app::console::activity_t(
        crate::app::console::ActivityKind::Note,
        "Someone subscribed to new posts.",
    );
    message_page(
        &state,
        StatusCode::OK,
        lang.t("You're subscribed"),
        lang.t("New posts will come to your inbox. Every email has a link to unsubscribe."),
    )
    .await
}

/// GET /unsubscribe/:token -> Ask before unsubscribing: links in emails are
/// sometimes opened by mail scanners, which must not unsubscribe anyone.
pub async fn unsubscribe_page(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> Response {
    let lang = settings::load(&state.pool).await.language;
    if !subscribers::token_exists(&state.pool, &token).await {
        return message_page(
            &state,
            StatusCode::OK,
            lang.t("You're unsubscribed"),
            lang.t("You won't get any more emails about new posts."),
        )
        .await;
    }
    let button = format!(
        r#"<form class="comment-form contact-form" method="POST" action="/unsubscribe/{}"><button type="submit">{}</button></form>"#,
        escape_html(&token),
        escape_html(lang.t("Unsubscribe")),
    );
    message_page_html(
        &state,
        StatusCode::OK,
        lang.t("Unsubscribe from new posts?"),
        &format!(
            "<p>{}</p>{button}",
            escape_html(lang.t("You won't get any more emails about new posts."))
        ),
    )
    .await
}

/// POST /unsubscribe/:token -> The button on that page, or the
/// "Unsubscribe" button email apps show (it posts here directly).
pub async fn unsubscribe(State(state): State<AppState>, Path(token): Path<String>) -> Response {
    if let Err(e) = subscribers::unsubscribe(&state.pool, &token).await {
        tracing::error!("Failed to unsubscribe: {e}");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let lang = settings::load(&state.pool).await.language;
    message_page(
        &state,
        StatusCode::OK,
        lang.t("You're unsubscribed"),
        lang.t("You won't get any more emails about new posts."),
    )
    .await
}

/// A short themed page with a title and one sentence.
async fn message_page(state: &AppState, status: StatusCode, title: &str, text: &str) -> Response {
    message_page_html(
        state,
        status,
        title,
        &format!("<p>{}</p>", escape_html(text)),
    )
    .await
}

/// A short themed page, drawn like a page of the site. `html` must be safe.
async fn message_page_html(
    state: &AppState,
    status: StatusCode,
    title: &str,
    html: &str,
) -> Response {
    let site = settings::load(&state.pool).await;
    let page = Post {
        title: title.to_string(),
        status: "published".to_string(),
        is_page: true,
        ..Post::default()
    };
    let mut context = base_context(state, &site).await;
    // The page is about subscribing already.
    context.insert("subscribe_form", "");
    // Personal links: search engines and the owner's code stay away.
    context.insert("seo_head", &private_head(state, &site));
    context.insert("content_html", html);
    context.insert("post", &page);
    context.insert("comments_enabled", &false);
    context.insert("previous_post", &None::<()>);
    context.insert("next_post", &None::<()>);
    let mut response = themes::render(
        state,
        &["templates/page.html", "templates/post.html"],
        context,
        status,
    )
    .await;
    // The address holds someone's secret link: never kept, never passed on.
    let headers = response.headers_mut();
    headers.insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    headers.insert(
        axum::http::header::REFERRER_POLICY,
        axum::http::HeaderValue::from_static("no-referrer"),
    );
    response
}
