//! The themes page: choose how the site looks and change a theme's options
//! (Customize). Admins only.

use std::collections::HashMap;

use askama::Template;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum_extra::extract::Form;
use serde::Deserialize;

use crate::app::models::CurrentUser;
use crate::app::state::AppState;
use crate::db::settings;
use crate::services::themes::ThemeInfo;
use crate::services::themes::options::{self, ThemeOption};

#[derive(Template)]
#[template(path = "themes.html")]
pub struct ThemesTemplate {
    pub blog_name: String,
    pub me: CurrentUser,
    pub active_theme: String,
    pub themes: Vec<ThemeInfo>,
    /// A message after a change: `(kind, text)`, where kind is
    /// `success` or `error`.
    pub message: Option<(&'static str, String)>,
    /// The links at the top of the site, one `Name | /address` per line.
    pub nav_menu: String,
    pub link_places: Vec<(String, String)>,
}

/// What happened, from the address after a redirect (`?activated=docs`).
#[derive(Deserialize)]
pub struct Done {
    activated: Option<String>,
}

#[derive(Deserialize)]
pub struct ActivateForm {
    theme: String,
}

async fn page_with(
    state: &AppState,
    me: CurrentUser,
    message: Option<(&'static str, String)>,
) -> ThemesTemplate {
    let site = settings::load(&state.pool).await;
    let mut themes = state
        .themes
        .read()
        .map(|themes| themes.list())
        .unwrap_or_default();
    // The theme in use comes first; the others keep their order.
    themes.sort_by_key(|theme| theme.id != site.active_theme);
    let link_places = link_places(state, &me).await;
    ThemesTemplate {
        link_places,
        nav_menu: site.nav_menu.clone(),
        blog_name: site.blog_name.clone(),
        me,
        active_theme: site.active_theme.clone(),
        themes,
        message,
    }
}

/// The name of an installed theme, for messages.
fn theme_name(state: &AppState, id: &str) -> String {
    state
        .themes
        .read()
        .ok()
        .and_then(|themes| themes.list().into_iter().find(|t| t.id == id))
        .map_or_else(|| id.to_string(), |t| t.meta.name)
}

/// Places on the site a link can lead to: `(name, address)`.
async fn link_places(state: &AppState, me: &CurrentUser) -> Vec<(String, String)> {
    let site = settings::load(&state.pool).await;
    let mut places = vec![(me.t("Home").to_string(), "/".to_string())];
    if site.home_page.is_some() {
        places.push((me.t("Blog").to_string(), "/blog".to_string()));
    }
    places.push((me.t("Archive").to_string(), "/archive".to_string()));
    let public_pages = crate::db::posts::list_public_pages(&state.pool).await;
    for page in public_pages {
        if site.home_page == Some(page.id) {
            continue; // it's "Home" now
        }
        let url = crate::server::routes::post_path(&page.slug, true);
        places.push((page.title, url));
    }
    // Like the pages above: only categories and tags the site shows, or the
    // link would be "not found" and the menu would show a draft's tag.
    for category in crate::db::categories::list_public(&state.pool).await {
        places.push((category.name, format!("/category/{}", category.slug)));
    }
    for tag in crate::db::tags::list_public(&state.pool).await {
        places.push((tag.name, format!("/tag/{}", tag.slug)));
    }
    places
}

/// GET /admin/themes -> "Appearance": the installed themes and the menu.
pub async fn page(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Query(done): Query<Done>,
) -> Response {
    let message = done.activated.map(|id| {
        (
            "success",
            me.tv("Your site now uses {name}.", theme_name(&state, &id)),
        )
    });
    page_with(&state, me, message).await.into_response()
}

/// POST /admin/themes/activate -> Use another theme for the site.
pub async fn activate(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Form(form): Form<ActivateForm>,
) -> Response {
    let usable = state
        .themes
        .read()
        .is_ok_and(|themes| themes.usable(&form.theme).is_some());
    if !usable {
        let message = me.t("This theme can't be used.").to_string();
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            page_with(&state, me, Some(("error", message))).await,
        )
            .into_response();
    }
    if let Err(e) = settings::save(&state.pool, &[("active_theme", form.theme.clone())]).await {
        tracing::error!("Failed to save theme: {e}");
    }
    Redirect::to(&format!("/admin/themes?activated={}", form.theme)).into_response()
}

#[derive(Template)]
#[template(path = "theme_options.html")]
pub struct OptionsTemplate {
    pub blog_name: String,
    pub me: CurrentUser,
    pub theme: ThemeInfo,
    /// Each option with its current value.
    pub fields: Vec<OptionField>,
    pub message: Option<(&'static str, String)>,
    /// For its lists of links.
    pub link_places: Vec<(String, String)>,
}

pub struct OptionField {
    pub option: ThemeOption,
    pub value: String,
    pub error: Option<&'static str>,
}

#[derive(Deserialize)]
pub struct Saved {
    saved: Option<String>,
}

/// An installed theme by id.
fn find_theme(state: &AppState, id: &str) -> Option<ThemeInfo> {
    let themes = state.themes.read().ok()?;
    themes.list().into_iter().find(|t| t.id == id)
}

/// GET /admin/themes/:id/options -> The theme's options.
pub async fn options_page(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path(id): Path<String>,
    Query(saved): Query<Saved>,
) -> Response {
    let Some(theme) = find_theme(&state, &id) else {
        return Redirect::to("/admin/themes").into_response();
    };
    let site = settings::load(&state.pool).await;
    let fields = theme
        .meta
        .options
        .iter()
        .map(|option| OptionField {
            value: options::current(&theme.id, option, &site.theme_options),
            option: option.clone(),
            error: None,
        })
        .collect();
    let message = saved.saved.map(|_| ("success", me.t("Saved.").to_string()));
    let link_places = link_places(&state, &me).await;
    OptionsTemplate {
        link_places,
        blog_name: site.blog_name.clone(),
        me,
        theme,
        fields,
        message,
    }
    .into_response()
}

/// POST /admin/themes/:id/options -> Save the theme's options.
pub async fn save_options(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path(id): Path<String>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let Some(theme) = find_theme(&state, &id) else {
        return Redirect::to("/admin/themes").into_response();
    };

    // Check every value; show the form again if any is wrong.
    let fields: Vec<OptionField> = theme
        .meta
        .options
        .iter()
        .map(|option| {
            // Unticked checkboxes aren't sent at all.
            let typed = form.get(&option.name).map_or("", String::as_str);
            match option.clean(typed) {
                Ok(value) => OptionField {
                    option: option.clone(),
                    value,
                    error: None,
                },
                Err(error) => OptionField {
                    option: option.clone(),
                    value: typed.to_string(),
                    error: Some(error),
                },
            }
        })
        .collect();

    if fields.iter().any(|f| f.error.is_some()) {
        let message = me.t("Some values need fixing.").to_string();
        let link_places = link_places(&state, &me).await;
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            OptionsTemplate {
                blog_name: settings::load(&state.pool).await.blog_name.clone(),
                me,
                theme,
                fields,
                message: Some(("error", message)),
                link_places,
            },
        )
            .into_response();
    }

    let keys: Vec<String> = fields
        .iter()
        .map(|f| options::storage_key(&theme.id, &f.option.name))
        .collect();
    let values: Vec<(&str, String)> = keys
        .iter()
        .zip(&fields)
        .map(|(key, f)| (key.as_str(), f.value.clone()))
        .collect();
    if let Err(e) = settings::save(&state.pool, &values).await {
        tracing::error!("Failed to save theme options: {e}");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            me.t("Couldn't save your changes. Please try again."),
        )
            .into_response();
    }
    Redirect::to(&format!("/admin/themes/{}/options?saved=1", theme.id)).into_response()
}
