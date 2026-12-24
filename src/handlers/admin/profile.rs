//! Your own account: name, email, language, password and two-factor login.

use askama::Template;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum_extra::extract::Form;
use serde::Deserialize;
use tower_sessions::Session;

use super::{alert, saved_and_reload};
use crate::app::models::CurrentUser;
use crate::app::security::{
    PASSWORD_RULES, PasswordRule, from_hex, generate_recovery_codes, hash_password,
    hash_recovery_code, log_event, to_hex, unmet_password_rules, verify_password,
};
use crate::app::state::AppState;
use crate::db::{settings, users};
use crate::i18n::Lang;

/// The signed-in person's own name, email and password.
#[derive(Template)]
#[template(path = "profile.html")]
pub struct ProfileTemplate {
    pub blog_name: String,
    pub me: CurrentUser,
    /// The person's own language choice (`""` = the site's).
    pub language: String,
    pub languages: Vec<Lang>,
    /// The password checklist.
    pub password_rules: &'static [PasswordRule],
    /// Whether two-factor login is on, and how many recovery codes are unused.
    pub two_factor: bool,
    pub recovery_codes_left: i64,
    /// What their page on the site shows (`/author/name`).
    pub bio: String,
    pub photo: String,
    /// Address of that page, once they have a public post.
    pub author_page: Option<String>,
}

/// Longest bio accepted.
const MAX_BIO_CHARS: usize = 500;

/// Turning on two-factor login (`codes` empty), or the recovery codes to save
/// (shown once, right after turning it on or making new ones).
#[derive(Template)]
#[template(path = "two_factor.html")]
pub struct TwoFactorTemplate {
    pub blog_name: String,
    pub me: CurrentUser,
    /// QR code (SVG) with the setup link for the app.
    pub qr_svg: String,
    /// The key in Base32, for typing into the app instead of scanning.
    pub secret_text: String,
    pub error: Option<String>,
    pub codes: Vec<String>,
}

/// Session key holding the new key while two-factor login is being set up.
const TWO_FACTOR_SETUP: &str = "two_factor_setup";
/// Session key holding new recovery codes until their page shows them, once.
const NEW_RECOVERY_CODES: &str = "new_recovery_codes";

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[derive(Deserialize)]
pub struct ProfileForm {
    name: String,
    email: String,
    /// `en`, `tr`, or empty for the site's language.
    #[serde(default)]
    language: String,
    #[serde(default)]
    bio: String,
    /// A picture from Media (its address), or empty.
    #[serde(default)]
    photo: String,
    /// Asked for only when the email changes.
    #[serde(default)]
    current_password: String,
}

#[derive(Deserialize)]
pub struct PasswordForm {
    current_password: String,
    new_password: String,
    confirm_password: String,
}

/// Count failed password confirmations with sign-in failures. Checks already
/// in progress are not reserved; only completed failures affect later requests.
///
/// Gives back `None` when the password is right, or the refusal to send.
/// (An `Option` rather than a `Result`: a `Response` is large, and clippy
/// warns about large error values.)
async fn confirm_password(
    state: &AppState,
    me: &CurrentUser,
    password: String,
) -> Option<Response> {
    let (status, message) = check_password(state, me, password).await?;
    Some((status, alert(me.lang, "error", message)).into_response())
}

/// Like [`confirm_password`], for pages that show the refusal themselves:
/// gives back its status and (English) message.
async fn check_password(
    state: &AppState,
    me: &CurrentUser,
    password: String,
) -> Option<(StatusCode, &'static str)> {
    if super::auth::is_throttled(&me.email) {
        return Some((
            StatusCode::TOO_MANY_REQUESTS,
            "Too many failed sign-ins for this account. Wait a minute and try again.",
        ));
    }
    let stored = users::find_password_hash(&state.pool, me.id).await;
    let valid = tokio::task::spawn_blocking(move || verify_password(&password, stored.as_deref()))
        .await
        .unwrap_or(false);
    if !valid {
        super::auth::record_failure(&me.email);
        log_event("password_confirmation_failed", &[("user", &me.email)]);
        return Some((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Your current password isn't right.",
        ));
    }
    None
}

#[derive(Deserialize)]
pub struct ColorSchemeForm {
    scheme: String,
}

/// POST /admin/profile/color-scheme -> Remember light, dark or "like my
/// device" for this person's admin panel (the switch at the bottom of the
/// sidebar). admin.js has already changed the page; this keeps it for next
/// time, on every device they sign in from.
pub async fn set_color_scheme(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Form(form): Form<ColorSchemeForm>,
) -> StatusCode {
    let Some(scheme) = crate::app::models::ColorScheme::parse(&form.scheme) else {
        return StatusCode::UNPROCESSABLE_ENTITY;
    };
    match users::set_color_scheme(&state.pool, me.id, scheme).await {
        Ok(()) => StatusCode::NO_CONTENT,
        Err(e) => {
            tracing::error!("Failed to save the light or dark choice: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

/// GET /admin/profile -> Your own name, email and password.
pub async fn page(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
) -> impl IntoResponse {
    let language = users::find_language(&state.pool, me.id).await;
    let (bio, photo) = users::find_bio_and_photo(&state.pool, me.id).await;
    ProfileTemplate {
        blog_name: settings::load(&state.pool).await.blog_name.clone(),
        language,
        languages: Lang::all(),
        password_rules: PASSWORD_RULES,
        two_factor: users::find_two_factor(&state.pool, me.id).await.is_some(),
        recovery_codes_left: users::count_recovery_codes(&state.pool, me.id).await,
        bio,
        photo,
        author_page: users::list_public_authors(&state.pool)
            .await
            .iter()
            .find(|author| author.id == me.id)
            .map(|author| crate::handlers::site::pages::author_path(&author.slug)),
        me,
    }
}

/// POST /admin/profile -> Update your name and email. A new email asks for
/// the password: reset links go to that address, so whoever changes it could
/// otherwise take over the account from a computer left signed in.
pub async fn update(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    session: Session,
    Form(form): Form<ProfileForm>,
) -> Response {
    let email = form.email.trim();
    if form.name.trim().is_empty() {
        return alert(me.lang, "error", "Add your name. It's shown on your posts.");
    }
    if !email.contains('@') {
        return alert(me.lang, "error", "Enter a valid email address.");
    }
    let bio = form.bio.split_whitespace().collect::<Vec<_>>().join(" ");
    if bio.chars().count() > MAX_BIO_CHARS {
        return alert(
            me.lang,
            "error",
            "The text about you is too long. It can have up to 500 characters.",
        );
    }
    let photo = form.photo.trim();
    if !photo.is_empty() && !crate::content::text::is_image_url(photo) {
        return alert(
            me.lang,
            "error",
            "Choose an image from the media library or use an https:// address.",
        );
    }
    let taken = users::find_id_by_email(&state.pool, email)
        .await
        .filter(|id| *id != me.id);
    if taken.is_some() {
        return alert(me.lang, "error", "Someone else already uses this email.");
    }
    let email_changes = !email.eq_ignore_ascii_case(&me.email);
    if email_changes {
        // An empty field is a typing mistake like a wrong password: 422.
        if form.current_password.is_empty() {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                alert(
                    me.lang,
                    "error",
                    "Enter your current password to change your email.",
                ),
            )
                .into_response();
        }
        if let Some(refusal) = confirm_password(&state, &me, form.current_password).await {
            return refusal;
        }
    }

    let language = Lang::parse(&form.language).map_or("", Lang::code);
    let previous_language = users::find_language(&state.pool, me.id).await;
    let saved = users::update_profile(
        &state.pool,
        &me,
        form.name.trim(),
        email,
        language,
        &bio,
        photo,
    )
    .await;
    match saved {
        // A new language applies to the whole page, so reload it. A new
        // email too: it empties the password field and shows the new address.
        Ok(version) if language != previous_language || email_changes => {
            if email_changes {
                log_event(
                    "email_changed",
                    &[("user", &me.email), ("new_email", email)],
                );
                // Other devices are signed out; this one stays signed in.
                crate::handlers::admin::auth::sign_in(&session, me.id, version).await;
            }
            let site_language = settings::load(&state.pool).await.language;
            saved_and_reload(Lang::parse(language).unwrap_or(site_language))
        }
        Ok(_) => alert(me.lang, "success", "Saved."),
        Err(e) => {
            tracing::error!("Failed to update profile: {e}");
            alert(
                me.lang,
                "error",
                "Couldn't save your changes. Please try again.",
            )
        }
    }
}

/// POST /admin/profile/password -> Change your own password.
pub async fn update_password(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    session: Session,
    Form(form): Form<PasswordForm>,
) -> Response {
    let missing = unmet_password_rules(&form.new_password);
    if !missing.is_empty() {
        let items: String = missing
            .iter()
            .map(|rule| format!("<li>{}</li>", me.lang.t_owned(rule.text)))
            .collect();
        return Html(format!(
            r#"<div class="alert alert-error">{}<ul class="password-missing">{items}</ul></div>"#,
            me.t("Your password still needs:")
        ))
        .into_response();
    }
    if form.new_password != form.confirm_password {
        return alert(me.lang, "error", "The new passwords don't match.");
    }

    if let Some(refusal) = confirm_password(&state, &me, form.current_password).await {
        return refusal;
    }

    let Ok(hash) = hash_password(&form.new_password) else {
        return alert(
            me.lang,
            "error",
            "Couldn't change your password. Please try again.",
        );
    };
    match users::set_password(&state.pool, me.id, &hash).await {
        Ok(new_version) => {
            log_event("password_changed", &[("user", &me.email)]);
            // Every other device is now signed out; this one stays signed in.
            crate::handlers::admin::auth::sign_in(&session, me.id, new_version).await;
            alert(
                me.lang,
                "success",
                "Password updated. Other devices have been signed out.",
            )
        }
        Err(e) => {
            tracing::error!("Failed to update password: {e}");
            alert(
                me.lang,
                "error",
                "Couldn't change your password. Please try again.",
            )
        }
    }
}

// ---- Two-factor login (optional, recommended) ----

async fn setup_page(
    state: &AppState,
    me: CurrentUser,
    secret: &[u8],
    error: Option<String>,
) -> Response {
    let blog_name = settings::load(&state.pool).await.blog_name.clone();
    let uri = crate::app::totp::setup_uri(secret, &blog_name, &me.email);
    TwoFactorTemplate {
        blog_name,
        me,
        qr_svg: crate::app::totp::qr_svg(&uri),
        secret_text: crate::app::totp::display_secret(secret),
        error,
        codes: Vec::new(),
    }
    .into_response()
}

/// Make new recovery codes for `me` and store their hashes; with `secret`,
/// also turn two-factor login on. Other devices are signed out, this one
/// stays signed in, and the codes wait in the session for their page
/// (`codes_page`). Gives back `None` when saved, or the error to send.
async fn save_new_codes(
    state: &AppState,
    me: &CurrentUser,
    session: &Session,
    secret: Option<(&[u8], u64)>,
) -> Option<Response> {
    let codes = generate_recovery_codes();
    let hashes: Vec<String> = codes.iter().map(|c| hash_recovery_code(c)).collect();
    let saved = match secret {
        Some((secret, step)) => {
            users::enable_two_factor(&state.pool, me.id, secret, step, &hashes).await
        }
        None => users::set_recovery_codes(&state.pool, me.id, &hashes).await,
    };
    let version = match saved {
        Ok(version) => version,
        Err(e) => {
            tracing::error!("Failed to save two-factor login: {e}");
            return Some(
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    alert(
                        me.lang,
                        "error",
                        "Couldn't save your changes. Please try again.",
                    ),
                )
                    .into_response(),
            );
        }
    };
    crate::handlers::admin::auth::sign_in(session, me.id, version).await;
    if let Err(e) = session.insert(NEW_RECOVERY_CODES, codes).await {
        tracing::error!("Failed to save session: {e}");
    }
    None
}

/// GET /admin/profile/two-factor/codes -> The new recovery codes, shown once.
/// They're shown after a redirect, so reloading the page can't make new ones.
pub async fn codes_page(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    session: Session,
) -> Response {
    let codes: Option<Vec<String>> = session.remove(NEW_RECOVERY_CODES).await.ok().flatten();
    let Some(codes) = codes else {
        return Redirect::to("/admin/profile#two-factor").into_response();
    };
    TwoFactorTemplate {
        blog_name: settings::load(&state.pool).await.blog_name.clone(),
        me,
        qr_svg: String::new(),
        secret_text: String::new(),
        error: None,
        codes,
    }
    .into_response()
}

/// GET /admin/profile/two-factor -> Scan a QR code to turn on two-factor login.
pub async fn two_factor_page(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    session: Session,
) -> Response {
    if users::find_two_factor(&state.pool, me.id).await.is_some() {
        return Redirect::to("/admin/profile#two-factor").into_response();
    }
    // A new key each time the page opens; it's saved only once confirmed.
    let secret = crate::app::totp::generate_secret();
    if let Err(e) = session.insert(TWO_FACTOR_SETUP, to_hex(&secret)).await {
        tracing::error!("Failed to save session: {e}");
    }
    setup_page(&state, me, &secret, None).await
}

#[derive(Deserialize)]
pub struct CodeForm {
    code: String,
    #[serde(default)]
    password: String,
}

/// POST /admin/profile/two-factor -> Confirm with the password and a code from
/// the app, and turn it on.
pub async fn enable_two_factor(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    session: Session,
    Form(form): Form<CodeForm>,
) -> Response {
    let hex: Option<String> = session.get(TWO_FACTOR_SETUP).await.ok().flatten();
    let secret = hex.as_deref().and_then(from_hex);
    let Some(secret) = secret else {
        return Redirect::to("/admin/profile/two-factor").into_response();
    };
    if let Some((status, message)) = check_password(&state, &me, form.password).await {
        let error = me.t(message).to_string();
        return (status, setup_page(&state, me, &secret, Some(error)).await).into_response();
    }
    let Some(step) = crate::app::totp::verify(&secret, &form.code, unix_now(), 0) else {
        let error = me
            .t("That code isn't right. Try the newest one from your app.")
            .to_string();
        return setup_page(&state, me, &secret, Some(error)).await;
    };
    if let Some(error) = save_new_codes(&state, &me, &session, Some((&secret, step))).await {
        return error;
    }
    let _ = session.remove::<String>(TWO_FACTOR_SETUP).await;
    log_event("two_factor_enabled", &[("user", &me.email)]);
    Redirect::to("/admin/profile/two-factor/codes").into_response()
}

/// POST /admin/profile/two-factor/recovery -> Replace the recovery codes
/// (asks for the password).
pub async fn new_recovery_codes_page(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    session: Session,
    Form(form): Form<ConfirmPasswordForm>,
) -> Response {
    if users::find_two_factor(&state.pool, me.id).await.is_none() {
        return ([("HX-Redirect", "/admin/profile#two-factor")], ()).into_response();
    }
    if let Some(refusal) = confirm_password(&state, &me, form.password).await {
        return refusal;
    }
    if let Some(error) = save_new_codes(&state, &me, &session, None).await {
        return error;
    }
    log_event("recovery_codes_replaced", &[("user", &me.email)]);
    // The form is sent by htmx, which opens the codes' page from this header.
    ([("HX-Redirect", "/admin/profile/two-factor/codes")], ()).into_response()
}

#[derive(Deserialize)]
pub struct ConfirmPasswordForm {
    password: String,
}

/// POST /admin/profile/two-factor/off -> Turn it off (asks for the password).
pub async fn disable_two_factor(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Form(form): Form<ConfirmPasswordForm>,
) -> Response {
    if let Some(refusal) = confirm_password(&state, &me, form.password).await {
        return refusal;
    }
    match users::disable_two_factor(&state.pool, me.id).await {
        Ok(_) => {
            log_event("two_factor_disabled", &[("user", &me.email)]);
            saved_and_reload(me.lang)
        }
        Err(e) => {
            tracing::error!("Failed to turn off two-factor login: {e}");
            alert(
                me.lang,
                "error",
                "Couldn't save your changes. Please try again.",
            )
        }
    }
}
