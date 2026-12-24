//! First-run setup: create the admin account and default settings.
//!
//! Like WordPress, the first visit to a new site opens a setup page in the
//! browser. It's the only way to set up a site.
//!
//! So that a stranger who finds a fresh server first can't claim it, setup
//! needs a one-time code. Bloogla prints it at start as a ready-made link
//! (`https://example.com/setup?code=...`; with Docker, `docker logs` shows
//! it), so for the owner it's still one click.

use std::fmt;
use std::sync::atomic::Ordering;

use askama::Template;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum_extra::extract::Form;
use serde::Deserialize;
use sqlx::SqlitePool;
use tower_sessions::Session;

use crate::app::security::{PASSWORD_RULES, PasswordRule, hash_password, unmet_password_rules};
use crate::app::state::AppState;
use crate::i18n::Lang;

#[derive(Template)]
#[template(path = "setup.html")]
pub struct SetupTemplate {
    pub lang: Lang,
    /// Choices for the language picker.
    pub languages: Vec<Lang>,
    pub blog_name: String,
    pub name: String,
    pub email: String,
    pub error: Option<String>,
    /// The setup code, when it came with the link (then the field is hidden).
    pub code: String,
    pub code_from_link: bool,
    /// The password checklist.
    pub password_rules: &'static [PasswordRule],
    /// What the submitted password still needs (translated).
    pub password_missing: Vec<String>,
    /// The step to show first (1 the site, 2 the account): after a
    /// refused try, the one with the problem.
    pub step: u8,
    /// "Bring my posts from another site" was chosen.
    pub bring_posts: bool,
}

impl SetupTemplate {
    /// An empty form in `lang`.
    fn new(lang: Lang) -> Self {
        Self {
            lang,
            languages: Lang::all(),
            blog_name: String::new(),
            name: String::new(),
            email: String::new(),
            error: None,
            code: String::new(),
            code_from_link: false,
            password_rules: PASSWORD_RULES,
            password_missing: Vec::new(),
            step: 1,
            bring_posts: false,
        }
    }
}

/// True until the first admin account exists.
async fn needs_setup(pool: &SqlitePool) -> Result<bool, sqlx::Error> {
    Ok(crate::db::users::count(pool).await? == 0)
}

/// Why setup can't be finished with what was typed.
#[derive(Debug)]
enum SetupError {
    Code,
    AlreadySetUp,
    SiteTitle,
    Name,
    Email,
    PasswordsDiffer,
    /// The rules the password doesn't meet.
    Password(Vec<&'static PasswordRule>),
    Hash(argon2::password_hash::Error),
    Database(sqlx::Error),
}

impl SetupError {
    /// The setup step the problem belongs to, so the form opens there.
    fn step(&self) -> u8 {
        match self {
            Self::Code | Self::AlreadySetUp | Self::SiteTitle => 1,
            _ => 2,
        }
    }
}

impl fmt::Display for SetupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Code => f.write_str("That setup code isn't right."),
            Self::AlreadySetUp => f.write_str("This site has already been set up."),
            Self::SiteTitle => f.write_str("Give your site a title."),
            Self::Name => f.write_str("Add your name. It's shown on your posts."),
            Self::Email => f.write_str("Enter a valid email address."),
            Self::PasswordsDiffer => f.write_str("The passwords don't match."),
            Self::Password(missing) => {
                let rules: Vec<String> = missing
                    .iter()
                    .map(|rule| rule.text.to_lowercase())
                    .collect();
                write!(f, "The password still needs: {}.", rules.join(", "))
            }
            Self::Hash(e) => write!(f, "Password hashing failed: {e}"),
            Self::Database(e) => write!(f, "Database error: {e}"),
        }
    }
}

impl std::error::Error for SetupError {}

/// Create the first admin and default settings in one transaction.
/// Returns the new user's id.
async fn create_site(
    pool: &SqlitePool,
    blog_name: &str,
    name: &str,
    email: &str,
    password: &str,
) -> Result<i64, SetupError> {
    let blog_name = blog_name.trim();
    let name = name.trim();
    let email = email.trim();
    if blog_name.is_empty() {
        return Err(SetupError::SiteTitle);
    }
    if name.is_empty() {
        return Err(SetupError::Name);
    }
    if !email.contains('@') {
        return Err(SetupError::Email);
    }
    // The browser form checks this first and lists what's missing; this
    // catches anything that skipped the form's check.
    let missing = unmet_password_rules(password);
    if !missing.is_empty() {
        return Err(SetupError::Password(missing));
    }

    let password_hash = hash_password(password).map_err(SetupError::Hash)?;

    let first_settings = [
        ("blog_name", blog_name),
        ("publisher_type", "Person"),
        ("publisher_name", name),
    ];
    match crate::db::users::create_owner(pool, name, email, &password_hash, &first_settings).await {
        Ok(Some(user_id)) => Ok(user_id),
        Ok(None) => Err(SetupError::AlreadySetUp),
        Err(e) => Err(SetupError::Database(e)),
    }
}

/// Prepare first-run setup: the setup page at `/setup` stays open until
/// someone completes it. Returns the setup code while setup is needed,
/// `None` once the site is set up.
pub async fn prepare(
    pool: &SqlitePool,
    base_url: &str,
) -> Result<Option<String>, Box<dyn std::error::Error>> {
    if !needs_setup(pool).await? {
        return Ok(None);
    }

    let code = crate::app::security::random_hex(8);
    tracing::info!("Almost done. Finish setup in your browser: {base_url}/setup?code={code}");
    Ok(Some(code))
}

/// Whether `given` is the setup code, compared in constant time so the
/// response time doesn't reveal how much of a guess was right.
fn is_setup_code(state: &AppState, given: &str) -> bool {
    let expected = state.setup_code.as_bytes();
    let given = given.trim().as_bytes();
    expected.len() == given.len()
        && !expected.is_empty()
        && expected
            .iter()
            .zip(given)
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}

#[derive(Deserialize)]
pub struct SetupQuery {
    lang: Option<String>,
    #[serde(default)]
    code: String,
}

#[derive(Deserialize)]
pub struct SetupForm {
    #[serde(default)]
    code: String,
    #[serde(default)]
    language: String,
    blog_name: String,
    #[serde(default)]
    name: String,
    email: String,
    password: String,
    confirm_password: String,
    /// The browser's time zone, e.g. `Europe/Istanbul` (may be empty).
    #[serde(default)]
    timezone: String,
    /// How to start: `empty`, or `import` to land on Import afterwards.
    #[serde(default)]
    start: String,
}

/// GET /setup -> Browser setup form.
pub async fn page(
    State(state): State<AppState>,
    Query(query): Query<SetupQuery>,
    headers: HeaderMap,
) -> Response {
    if !state.setup_pending.load(Ordering::Acquire) {
        return Redirect::to("/admin").into_response();
    }
    // The picker's choice, else the browser's preferred language.
    let lang = query
        .lang
        .as_deref()
        .and_then(Lang::parse)
        .unwrap_or_else(|| {
            Lang::from_accept_language(
                headers
                    .get(header::ACCEPT_LANGUAGE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default(),
            )
        });
    let code_from_link = is_setup_code(&state, &query.code);
    SetupTemplate {
        code: if code_from_link {
            query.code
        } else {
            String::new()
        },
        code_from_link,
        ..SetupTemplate::new(lang)
    }
    .into_response()
}

/// POST /setup -> Create the site and admin account, then sign in.
pub async fn submit(
    State(state): State<AppState>,
    session: Session,
    Form(form): Form<SetupForm>,
) -> Response {
    if !state.setup_pending.load(Ordering::Acquire) {
        return Redirect::to("/admin").into_response();
    }

    let lang = Lang::parse(&form.language).unwrap_or_default();
    // Show the form again with what was typed (except passwords) and a message.
    let code_ok = is_setup_code(&state, &form.code);
    let refill = || SetupTemplate {
        blog_name: form.blog_name.clone(),
        name: form.name.clone(),
        email: form.email.clone(),
        code: form.code.trim().to_string(),
        code_from_link: code_ok,
        bring_posts: form.start == "import",
        ..SetupTemplate::new(lang)
    };
    let render_error = |error: SetupError| {
        SetupTemplate {
            error: Some(lang.t_owned(&error.to_string())),
            step: error.step(),
            ..refill()
        }
        .into_response()
    };

    if !code_ok {
        crate::app::security::log_event("setup_code_rejected", &[("email", form.email.trim())]);
        return render_error(SetupError::Code);
    }
    let missing = unmet_password_rules(&form.password);
    if !missing.is_empty() {
        return SetupTemplate {
            password_missing: missing.iter().map(|r| lang.t_owned(r.text)).collect(),
            step: 2,
            ..refill()
        }
        .into_response();
    }
    if form.password != form.confirm_password {
        return render_error(SetupError::PasswordsDiffer);
    }
    let user_id = match create_site(
        &state.pool,
        &form.blog_name,
        &form.name,
        &form.email,
        &form.password,
    )
    .await
    {
        Ok(id) => id,
        Err(e) => return render_error(e),
    };
    // `cargo run` (a development build) fills the new site with demo
    // content. Release builds and tests don't.
    #[cfg(all(debug_assertions, not(test)))]
    crate::services::demo::add(&state.pool, user_id).await;

    let mut values = vec![("language", lang.code().to_string())];
    if form.timezone.parse::<chrono_tz::Tz>().is_ok() {
        values.push(("timezone", form.timezone.clone()));
    }
    // The owner's admin panel follows the site's language ("Same as the site"
    // in Profile), so changing it in Settings changes both.
    let _ = crate::db::settings::save(&state.pool, &values).await;

    state.setup_pending.store(false, Ordering::Release);
    crate::app::security::log_event("setup_completed", &[("user", form.email.trim())]);
    crate::app::console::activity_tv(
        crate::app::console::ActivityKind::Done,
        "Setup finished. Welcome, {name}!",
        form.name.trim(),
    );
    // A brand-new account starts at session version 0.
    super::auth::sign_in(&session, user_id, 0).await;
    // The Dashboard says "Your site is ready" once (see dashboard.rs).
    let _ = session
        .insert(super::dashboard::SESSION_WELCOME, true)
        .await;

    // Moving from another site: straight to Settings → Backup.
    if form.start == "import" {
        return Redirect::to("/admin/settings#import-export").into_response();
    }
    Redirect::to("/admin").into_response()
}
