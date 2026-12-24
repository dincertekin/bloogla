//! "Forgot password?": email a link that lets someone choose a new password.
//!
//! 1. `GET /admin/forgot-password` asks for the email address.
//! 2. `POST` to it emails a link with a random code, valid for an hour and
//!    usable once. Only the code's hash is stored. The page says the same
//!    whether or not the address has an account, so it can't be used to find
//!    out who has one.
//! 3. `GET /admin/reset-password?token=...` asks for the new password, and
//!    `POST` to it saves it and signs the account out everywhere.
//!
//! Without a mail server the page explains who can help instead.

use std::net::SocketAddr;

use askama::Template;
use axum::extract::{ConnectInfo, Form, Query, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use sqlx::SqlitePool;

use crate::app::security::{
    PASSWORD_RULES, PasswordRule, hash_password, hash_token, log_event, random_hex,
    unmet_password_rules,
};
use crate::app::state::AppState;
use crate::content::text::escape_html;
use crate::db::{settings, users};
use crate::i18n::Lang;

/// How long a reset link works.
const LINK_MINUTES: i64 = 60;

#[derive(Template)]
#[template(path = "forgot_password.html")]
pub struct ForgotTemplate {
    pub lang: Lang,
    /// False when no mail server is set up, so no link can be sent.
    pub is_email_set_up: bool,
    /// True after the form was sent.
    pub sent: bool,
    pub error: Option<String>,
}

#[derive(Template)]
#[template(path = "reset_password.html")]
pub struct ResetTemplate {
    pub lang: Lang,
    /// The code from the link; `None` when the link isn't valid (anymore).
    pub token: Option<String>,
    pub password_rules: &'static [PasswordRule],
    pub error: Option<String>,
}

#[derive(Deserialize)]
pub struct ForgotForm {
    email: String,
}

#[derive(Deserialize)]
pub struct TokenQuery {
    #[serde(default)]
    token: String,
}

#[derive(Deserialize)]
pub struct ResetForm {
    token: String,
    password: String,
    confirm_password: String,
}

async fn is_email_set_up(state: &AppState) -> bool {
    crate::services::email::smtp_settings(state).await.is_some()
}

/// GET /admin/forgot-password -> Ask for the email address.
pub async fn forgot_page(State(state): State<AppState>) -> Response {
    ForgotTemplate {
        lang: settings::load(&state.pool).await.language,
        is_email_set_up: is_email_set_up(&state).await,
        sent: false,
        error: None,
    }
    .into_response()
}

/// POST /admin/forgot-password -> Email a reset link, if the account exists.
pub async fn send_link(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(form): Form<ForgotForm>,
) -> Response {
    let lang = settings::load(&state.pool).await.language;
    let is_email_set_up = is_email_set_up(&state).await;
    let page = |sent, error: Option<&str>| {
        ForgotTemplate {
            lang,
            is_email_set_up,
            sent,
            error: error.map(|e| lang.t_owned(e)),
        }
        .into_response()
    };
    if !is_email_set_up {
        return page(false, None);
    }
    // The same limit as public forms, so nobody can flood an inbox.
    if !crate::handlers::site::is_within_rate_limit(&state, peer, &headers) {
        return page(
            false,
            Some("Too many tries from your connection. Wait a few minutes and try again."),
        );
    }

    let email = form.email.trim().to_lowercase();
    let user = users::find_id_by_email(&state.pool, &email).await;
    if let Some(user_id) = user {
        match create_link(&state.pool, user_id).await {
            Ok(token) => {
                let link = format!(
                    "{}/admin/reset-password?token={token}",
                    state.config.base_url
                );
                send_email(&state, email.clone(), link);
                log_event("password_reset_requested", &[("user", &email)]);
            }
            Err(e) => tracing::error!("Could not save password reset link: {e}"),
        }
    }
    page(true, None)
}

/// Save a new reset code for `user_id` (replacing older ones) and return it.
pub async fn create_link(pool: &SqlitePool, user_id: i64) -> Result<String, sqlx::Error> {
    let token = random_hex(32);
    users::add_reset_link(pool, user_id, &hash_token(&token), LINK_MINUTES).await?;
    Ok(token)
}

/// Send the link in the background, so the page answers just as fast for
/// addresses without an account.
fn send_email(state: &AppState, to: String, link: String) {
    let state = state.clone();
    tokio::spawn(async move {
        let site = settings::load(&state.pool).await;
        let (lang, blog_name) = (site.language, site.blog_name.clone());
        let text = format!(
            "{}\n\n{link}\n\n{}\n",
            lang.tv("Someone asked to reset your password on {site}.", &blog_name),
            lang.t("The link works for one hour. If it wasn't you, ignore this email: your password stays the same.")
        );
        let html = crate::services::email::layout(
            &blog_name,
            &format!(
                r#"<p style="margin:0 0 16px">{}</p>
<p style="margin:0 0 20px"><a href="{}" style="display:inline-block;background:#111827;color:#ffffff;text-decoration:none;padding:10px 16px;border-radius:8px;font-size:14px">{}</a></p>
<p style="margin:0;color:#6b7280;font-size:14px">{}</p>"#,
                lang.tv("Someone asked to reset your password on {site}.", escape_html(&blog_name)),
                escape_html(&link),
                lang.t("Choose a new password"),
                lang.t("The link works for one hour. If it wasn't you, ignore this email: your password stays the same."),
            ),
            "",
        );
        let email = crate::services::email::Email {
            to,
            subject: lang.tv("Reset your password on {site}", &blog_name),
            text,
            html,
            reply_to: None,
            unsubscribe: None,
        };
        if let Err(e) = crate::services::email::send(&state, &email).await {
            tracing::warn!("Password reset email to {} failed: {e}", email.to);
        }
    });
}

/// The account a reset code belongs to, if the code is valid and unused.
async fn find_token_user(pool: &SqlitePool, token: &str) -> Option<i64> {
    if token.len() != 64 {
        return None;
    }
    users::find_reset_link_user(pool, &hash_token(token)).await
}

/// Reset pages carry the code in their address: never keep them, and never
/// pass the address on to other sites.
fn with_private_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// GET /admin/reset-password?token=... -> Choose a new password.
pub async fn reset_page(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
) -> Response {
    let valid = find_token_user(&state.pool, &query.token).await.is_some();
    with_private_headers(
        ResetTemplate {
            lang: settings::load(&state.pool).await.language,
            token: valid.then_some(query.token),
            password_rules: PASSWORD_RULES,
            error: None,
        }
        .into_response(),
    )
}

/// POST /admin/reset-password -> Save the new password.
pub async fn reset(State(state): State<AppState>, Form(form): Form<ResetForm>) -> Response {
    let lang = settings::load(&state.pool).await.language;
    // The "this link doesn't work any more" page.
    let used_up = || {
        with_private_headers(
            ResetTemplate {
                lang,
                token: None,
                password_rules: PASSWORD_RULES,
                error: None,
            }
            .into_response(),
        )
    };
    if find_token_user(&state.pool, &form.token).await.is_none() {
        return used_up();
    }
    let error = |message: String| {
        with_private_headers(
            ResetTemplate {
                lang,
                token: Some(form.token.clone()),
                password_rules: PASSWORD_RULES,
                error: Some(message),
            }
            .into_response(),
        )
    };
    let missing = unmet_password_rules(&form.password);
    if !missing.is_empty() {
        let rules: Vec<String> = missing.iter().map(|r| lang.t_owned(r.text)).collect();
        return error(lang.tv("Your password still needs: {rules}", rules.join(", ")));
    }
    if form.password != form.confirm_password {
        return error(lang.t("The passwords don't match.").to_string());
    }

    let password = form.password.clone();
    let Ok(Ok(hash)) = tokio::task::spawn_blocking(move || hash_password(&password)).await else {
        return error(
            lang.t("Couldn't save the password. Please try again.")
                .to_string(),
        );
    };
    // The link is checked again as it's used up: another request may have
    // used it while the password was being hashed.
    let user_id = match users::reset_password(&state.pool, &hash_token(&form.token), &hash).await {
        Ok(Some(id)) => id,
        Ok(None) => return used_up(),
        Err(e) => {
            tracing::error!("Failed to reset password: {e}");
            return error(
                lang.t("Couldn't save the password. Please try again.")
                    .to_string(),
            );
        }
    };
    let email = users::find_email(&state.pool, user_id).await;
    log_event("password_reset", &[("user", &email)]);
    with_private_headers(Redirect::to("/admin/login?reset=1").into_response())
}
