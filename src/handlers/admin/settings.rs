//! The settings page: site details, reading options and email. Each card
//! saves separately, and so does the menu (Appearance → Menu).

use askama::Template;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::Form;
use serde::Deserialize;

use super::{alert, saved_and_reload};
use crate::app::models::CurrentUser;
use crate::app::state::AppState;
use crate::content::seo::check_head_code;
use crate::content::text::escape_html;
use crate::db::posts;
use crate::db::settings::{self, CommentMode, Settings};
use crate::i18n::Lang;

#[derive(Template)]
#[template(path = "settings.html")]
pub struct SettingsTemplate {
    pub blog_name: String,
    pub me: CurrentUser,
    pub blog_description: String,
    /// The page shown at `/` (0: the latest posts), and the pages to pick
    /// from: `(id, title)`.
    pub home_page: i64,
    pub pages: Vec<(i64, String)>,
    pub posts_per_page: String,
    pub show_views: bool,
    pub email: EmailSettings,
    pub comments: String,
    pub publisher_name: String,
    pub publisher_type: String,
    pub language: String,
    pub languages: Vec<Lang>,
    /// The site's time zone, e.g. `Europe/Istanbul`, and every choice.
    pub timezone: String,
    pub timezones: Vec<&'static str>,
    pub site_icon: String,
    pub head_code: String,
    pub allow_outside_code: bool,
    pub ads_txt: String,
    pub news_site: bool,
    /// Settings → Backup: the daily copy on the server.
    pub auto_backup: bool,
    /// Settings → Email.
    pub subscribers: super::subscribers::SubscribersCard,
    /// Settings → Backup: copying backups to storage elsewhere.
    pub storage: super::backup::StorageCard,
    /// Settings → Backup → Restore (always the upload form here).
    pub restore: super::backup::RestoreCard,
    /// Settings → Backup → Import.
    pub import: super::import_export::ImportCard,
    /// Settings → Advanced.
    pub redirects: Vec<super::redirects::RedirectRow>,
    /// Settings → Advanced.
    pub update: super::updates::UpdateStatus,
}

impl SettingsTemplate {
    /// True for the page shown at `/` (to preselect it).
    fn is_home_page(&self, id: &i64) -> bool {
        self.home_page == *id
    }

    /// True for the site's current time zone (to preselect it).
    fn is_timezone(&self, zone: &str) -> bool {
        self.timezone == zone
    }
}

/// Mail server and email options shown in Settings.
pub struct EmailSettings {
    pub host: String,
    pub port: String,
    pub security: String,
    pub username: String,
    pub has_password: bool,
    pub from: String,
    pub notify_comments: bool,
}

/// Settings cards submit separately; absent fields are left unchanged.
#[derive(Deserialize)]
pub struct GeneralSettingsForm {
    pub blog_name: Option<String>,
    pub blog_description: Option<String>,
    /// A page's id, or empty for the latest posts.
    pub home_page: Option<String>,
    pub posts_per_page: Option<String>,
    /// Sent by Appearance → Menu, also when the menu is empty.
    pub menu_card: Option<String>,
    pub nav_menu: Option<String>,
    /// Checkbox: show view counts on the public site.
    pub show_views: Option<String>,
    /// `off`, `moderated` or `open`.
    pub comments: Option<String>,
    pub publisher_name: Option<String>,
    pub publisher_type: Option<String>,
    /// URL of the favicon, usually from the media library.
    pub site_icon: Option<String>,
    /// Sent by the "Code & ads" card. Its text boxes may be empty, and empty
    /// fields arrive as if they weren't sent.
    pub code_card: Option<String>,
    /// Code for every page (see `content::seo::check_head_code`).
    pub head_code: Option<String>,
    /// Checkbox: the code for every page may load from other sites.
    pub allow_outside_code: Option<String>,
    /// The text of `/ads.txt`.
    pub ads_txt: Option<String>,
    /// Checkbox: the site publishes news (Google News).
    pub news_site: Option<String>,
    /// Site language code (`en`, `tr`).
    pub language: Option<String>,
    /// Time zone name, e.g. `Europe/Istanbul`.
    pub timezone: Option<String>,
}

/// Every time zone, by name (`Africa/Abidjan` … `UTC`). Old aliases like
/// `US/Eastern` are left out, so each place is listed once.
pub fn timezone_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = chrono_tz::TZ_VARIANTS
        .iter()
        .map(|tz| tz.name())
        .filter(|name| name.contains('/') && !name.starts_with("Etc/"))
        .filter(|name| {
            let area = name.split('/').next().unwrap_or_default();
            matches!(
                area,
                "Africa"
                    | "America"
                    | "Antarctica"
                    | "Asia"
                    | "Atlantic"
                    | "Australia"
                    | "Europe"
                    | "Indian"
                    | "Pacific"
            )
        })
        .collect();
    names.sort_unstable();
    names.push("UTC");
    names
}

/// GET /admin/settings -> Settings page.
pub async fn page(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
) -> impl IntoResponse {
    let site = settings::load(&state.pool).await;
    let pages = posts::list_public_pages(&state.pool)
        .await
        .into_iter()
        .map(|page| (page.id, page.title))
        .collect();
    SettingsTemplate {
        blog_name: site.blog_name.clone(),
        blog_description: site.blog_description.clone(),
        home_page: site.home_page.unwrap_or(0),
        pages,
        posts_per_page: site.posts_per_page.to_string(),
        show_views: site.show_views,
        email: EmailSettings {
            host: site.smtp_host.clone(),
            port: site.smtp_port.to_string(),
            security: site.smtp_security.clone(),
            username: site.smtp_username.clone(),
            has_password: !site.smtp_password.is_empty(),
            from: site.smtp_from.clone(),
            notify_comments: site.notify_comments,
        },
        comments: site.comments.as_str().to_string(),
        publisher_name: site.publisher_name.clone(),
        publisher_type: site.publisher_type.clone(),
        language: site.language.code().to_string(),
        languages: Lang::all(),
        timezone: site.timezone.name().to_string(),
        timezones: timezone_names(),
        site_icon: site.site_icon.clone(),
        head_code: site.head_code.clone(),
        allow_outside_code: site.allow_outside_code,
        ads_txt: site.ads_txt.clone(),
        news_site: site.news_site,
        auto_backup: site.auto_backup,
        storage: super::backup::StorageCard::new(&site, &me),
        subscribers: super::subscribers::SubscribersCard::load(&state, &site, &me).await,
        restore: super::backup::RestoreCard::default(),
        import: super::import_export::ImportCard::now(),
        redirects: super::redirects::rows(&state).await,
        update: super::updates::UpdateStatus::load(&state, &site, &me, None),
        me,
    }
}

/// Settings to save: `(key, value)`.
type Values = Vec<(&'static str, String)>;

/// POST /admin/settings/general -> Update general blog settings via HTMX.
///
/// Each card sends its own fields, so only the cards that were sent are read.
pub async fn update_general(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Form(form): Form<GeneralSettingsForm>,
) -> Response {
    let mut values = Values::new();

    if let Some(blog_name) = &form.blog_name {
        match site_values(blog_name, &form) {
            Ok(site) => values.extend(site),
            Err(message) => return settings_error(me.lang, message),
        }
    }
    if form.code_card.is_some() {
        match code_values(&form) {
            Ok(code) => values.extend(code),
            Err(message) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    settings_error(me.lang, message),
                )
                    .into_response();
            }
        }
    }
    if form.menu_card.is_some() {
        match menu_values(&form) {
            Ok(menu) => values.extend(menu),
            Err(message) => return settings_error(me.lang, message),
        }
    }
    // The "Reading" card always sends posts_per_page.
    if let Some(posts_per_page) = &form.posts_per_page {
        match reading_values(&state, posts_per_page, &form).await {
            Ok(reading) => values.extend(reading),
            Err(message) => return settings_error(me.lang, message),
        }
    }

    // People who haven't picked their own language see the admin panel in
    // the site's, so for them a new site language reloads the page.
    let new_language = values
        .iter()
        .find(|(key, _)| *key == "language")
        .and_then(|(_, code)| Lang::parse(code));
    let saved = match new_language {
        Some(lang) if lang != me.lang && follows_site_language(&state, me.id).await => {
            saved_and_reload(lang)
        }
        _ => alert(me.lang, "success", "Saved."),
    };
    let before = settings::load(&state.pool).await;
    let response = save(&state, me.lang, &values, saved).await;
    log_outside_code_changes(&state, &me, &before).await;
    response
}

/// What the "Site" card saves, or what's wrong with it.
fn site_values(blog_name: &str, form: &GeneralSettingsForm) -> Result<Values, &'static str> {
    let blog_name = blog_name.trim();
    if blog_name.is_empty() {
        return Err("Give your site a title.");
    }
    let publisher_type = match form.publisher_type.as_deref() {
        Some("Organization") => "Organization",
        _ => "Person",
    };
    let site_icon = trimmed(form.site_icon.as_deref());
    if !(site_icon.is_empty()
        || site_icon.starts_with("/uploads/")
        || site_icon.starts_with("https://"))
    {
        return Err("Choose the site icon from your media library.");
    }
    let language = form
        .language
        .as_deref()
        .and_then(Lang::parse)
        .unwrap_or_default();
    let mut values = vec![
        ("blog_name", blog_name.to_string()),
        (
            "blog_description",
            trimmed(form.blog_description.as_deref()),
        ),
        ("publisher_name", trimmed(form.publisher_name.as_deref())),
        ("publisher_type", publisher_type.to_string()),
        ("news_site", form.news_site.is_some().to_string()),
        ("language", language.code().to_string()),
        ("site_icon", site_icon),
    ];
    if let Some(zone) = &form.timezone {
        if zone.parse::<chrono_tz::Tz>().is_err() {
            return Err("Choose a time zone from the list.");
        }
        values.push(("timezone", zone.clone()));
    }
    Ok(values)
}

/// What the "Code & ads" card saves, or what's wrong with it.
fn code_values(form: &GeneralSettingsForm) -> Result<Values, &'static str> {
    let allow_outside_code = form.allow_outside_code.is_some();
    let head_code = check_head_code(
        form.head_code.as_deref().unwrap_or_default(),
        allow_outside_code,
    )?;
    let ads_txt = form
        .ads_txt
        .as_deref()
        .unwrap_or_default()
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string();
    if ads_txt.chars().count() > MAX_ADS_TXT {
        return Err("The ads.txt text is too long. It can have up to 10,000 characters.");
    }
    Ok(vec![
        ("head_code", head_code),
        ("allow_outside_code", allow_outside_code.to_string()),
        ("ads_txt", ads_txt),
    ])
}

/// What Appearance → Menu saves, or what's wrong with it.
fn menu_values(form: &GeneralSettingsForm) -> Result<Values, &'static str> {
    let nav_menu = trimmed(form.nav_menu.as_deref());
    let menu_lines = nav_menu.lines().filter(|l| !l.trim().is_empty()).count();
    if settings::parse_menu(&nav_menu).len() != menu_lines {
        return Err("Each menu link needs a name and an address that starts with / or https://.");
    }
    Ok(vec![("nav_menu", nav_menu)])
}

/// What the "Reading" card saves, or what's wrong with it.
async fn reading_values(
    state: &AppState,
    posts_per_page: &str,
    form: &GeneralSettingsForm,
) -> Result<Values, &'static str> {
    let posts_per_page = match posts_per_page.trim() {
        "" => 10,
        typed => match typed.parse::<u32>() {
            Ok(count @ 1..=100) => count,
            _ => return Err("Posts per page must be a number from 1 to 100."),
        },
    };
    let home_page = match form.home_page.as_deref().map(str::trim) {
        None | Some("" | "0") => String::new(),
        Some(id) => {
            const NOT_LISTED: &str = "Choose a page from the list.";
            let id: i64 = id.parse().map_err(|_| NOT_LISTED)?;
            posts::find_public_page(&state.pool, id)
                .await
                .ok_or(NOT_LISTED)?;
            if page_at_blog(state).await {
                return Err(
                    "You have a page at /blog. Change its address first, because your posts will be shown there.",
                );
            }
            id.to_string()
        }
    };
    let comments = CommentMode::parse(form.comments.as_deref().unwrap_or_default());
    Ok(vec![
        ("home_page", home_page),
        ("posts_per_page", posts_per_page.to_string()),
        ("show_views", form.show_views.is_some().to_string()),
        ("comments", comments.as_str().to_string()),
    ])
}

/// A text field without spaces around it; empty when it wasn't sent.
fn trimmed(field: Option<&str>) -> String {
    field.unwrap_or_default().trim().to_string()
}

/// The longest `/ads.txt` kept. Ad networks' files are a few lines.
const MAX_ADS_TXT: usize = 10_000;

/// Note in the security log when someone lets the site load code from other
/// sites, stops it, or changes the code for every page: that code runs for
/// every visitor. Compares with the settings `before` saving, so only what
/// was really saved is noted.
async fn log_outside_code_changes(state: &AppState, me: &CurrentUser, before: &Settings) {
    use crate::app::security::log_event;
    let after = settings::load(&state.pool).await;
    if after.allow_outside_code != before.allow_outside_code {
        let event = if after.allow_outside_code {
            "outside_code_allowed"
        } else {
            "outside_code_stopped"
        };
        log_event(event, &[("user", &me.email)]);
    }
    if after.head_code != before.head_code {
        log_event("head_code_changed", &[("user", &me.email)]);
    }
}

/// Whether a page (not in the trash) already uses the address `/blog`, where
/// the posts go when a page is the home page.
async fn page_at_blog(state: &AppState) -> bool {
    posts::page_exists(&state.pool, "blog").await
}

/// Whether this person uses the site's language for the admin panel.
async fn follows_site_language(state: &AppState, user_id: i64) -> bool {
    crate::db::users::find_language(&state.pool, user_id)
        .await
        .is_empty()
}

fn settings_error(lang: Lang, message: &str) -> Response {
    alert(lang, "error", message)
}

/// Save a settings card's values together; answer with `saved` if that worked.
async fn save(
    state: &AppState,
    lang: Lang,
    values: &[(&str, String)],
    saved: Response,
) -> Response {
    match settings::save(&state.pool, values).await {
        Ok(()) => saved,
        Err(e) => {
            tracing::error!("Failed to save settings: {e}");
            settings_error(lang, "Couldn't save your changes. Please try again.")
        }
    }
}

#[derive(Deserialize)]
pub struct EmailSettingsForm {
    smtp_host: String,
    smtp_port: String,
    smtp_security: String,
    #[serde(default)]
    smtp_username: String,
    /// Left empty to keep the saved password.
    #[serde(default)]
    smtp_password: String,
    smtp_from: String,
    notify_comments: Option<String>,
}

/// POST /admin/settings/email -> Save mail server and email options.
pub async fn update_email(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Form(form): Form<EmailSettingsForm>,
) -> Response {
    let host = form.smtp_host.trim();
    let from = form.smtp_from.trim();
    let Ok(port) = form.smtp_port.trim().parse::<u16>() else {
        return settings_error(me.lang, "The port must be a number, usually 587 or 465.");
    };
    if !host.is_empty() && !from.contains('@') {
        return settings_error(me.lang, "Add the address emails should come from.");
    }
    let security = match form.smtp_security.as_str() {
        "tls" => "tls",
        "none" => "none",
        _ => "starttls",
    };

    let mut values = vec![
        ("smtp_host", host.to_string()),
        ("smtp_port", port.to_string()),
        ("smtp_security", security.to_string()),
        ("smtp_username", form.smtp_username.trim().to_string()),
        ("smtp_from", from.to_string()),
        (
            "notify_comments",
            form.notify_comments.is_some().to_string(),
        ),
    ];
    if !form.smtp_password.is_empty() {
        values.push(("smtp_password", form.smtp_password));
    }
    save(
        &state,
        me.lang,
        &values,
        alert(me.lang, "success", "Saved."),
    )
    .await
}

/// POST /admin/settings/email/test -> Send a test email to yourself.
pub async fn send_test_email(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
) -> Response {
    let blog_name = settings::load(&state.pool).await.blog_name.clone();
    let email = crate::services::email::Email {
        to: me.email.clone(),
        subject: me.tv("Test email from {site}", &blog_name),
        text: format!("{}\n", me.t("If you can read this, email is working.")),
        html: crate::services::email::layout(
            &blog_name,
            &format!(
                r#"<p style="margin:0">{}</p>"#,
                me.t("If you can read this, email is working.")
            ),
            "",
        ),
        reply_to: None,
        unsubscribe: None,
    };
    match crate::services::email::send(&state, &email).await {
        Ok(()) => alert(
            me.lang,
            "success",
            &me.tv(
                "Sent to {email}. Check your inbox (and spam folder).",
                escape_html(&me.email),
            ),
        ),
        Err(e) => settings_error(
            me.lang,
            &me.tv("Couldn't send: {error}", escape_html(&e.to_string())),
        ),
    }
}
