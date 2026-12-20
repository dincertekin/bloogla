//! Categories: listing, adding and removing the site's sections.

use crate::app::models::{Category, CurrentUser};
use crate::app::state::AppState;
use crate::db::{categories, settings};
use crate::i18n::Lang;

use askama::Template;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum_extra::extract::Form;
use serde::Deserialize;

/// A category with the number of posts in it.
pub struct CategoryRow {
    pub category: Category,
    pub post_count: i64,
}

/// Admin categories page template.
#[derive(Template)]
#[template(path = "categories.html")]
pub struct CategoriesTemplate {
    pub blog_name: String,
    pub me: CurrentUser,
    pub categories: Vec<CategoryRow>,
}

/// New category row partial template.
#[derive(Template)]
#[template(path = "category_item.html")]
pub struct CategoryItemTemplate {
    pub me: CurrentUser,
    pub row: CategoryRow,
}

#[derive(Deserialize)]
pub struct CategoryForm {
    name: String,
}

/// Longest category name accepted.
const MAX_NAME_CHARS: usize = 50;

/// GET /admin/categories -> Show the categories.
pub async fn page(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
) -> impl IntoResponse {
    let categories = categories::with_post_counts(&state.pool)
        .await
        .into_iter()
        .map(|(category, post_count)| CategoryRow {
            category,
            post_count,
        })
        .collect();
    let blog_name = settings::load(&state.pool).await.blog_name.clone();

    CategoriesTemplate {
        blog_name,
        me,
        categories,
    }
}

/// Show a message in the form instead of adding a row to the list.
fn form_error(lang: Lang, message: &str) -> Response {
    (
        [
            ("HX-Retarget", "#category-form-alert"),
            ("HX-Reswap", "innerHTML"),
        ],
        Html(format!(
            r#"<div class="alert alert-error">{}</div>"#,
            lang.t_owned(message)
        )),
    )
        .into_response()
}

/// POST /admin/categories/new -> Add a category.
pub async fn create(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Form(form): Form<CategoryForm>,
) -> Response {
    let name = form.name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return form_error(me.lang, "Enter a name for the category.");
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return form_error(
            me.lang,
            "This name is too long. It can have up to 50 characters.",
        );
    }

    let slug = categories::slugify(&name);
    let id = match categories::create(&state.pool, &name, &slug).await {
        Ok(Some(id)) => id,
        Ok(None) => return form_error(me.lang, "A category with this name already exists."),
        Err(e) => {
            tracing::error!("Failed to add category: {e}");
            return form_error(me.lang, "Could not save the category. Please try again.");
        }
    };

    CategoryItemTemplate {
        me,
        row: CategoryRow {
            category: Category { id, name, slug },
            post_count: 0,
        },
    }
    .into_response()
}

/// DELETE /admin/categories/:id -> Remove a category.
pub async fn delete(State(state): State<AppState>, Path(id): Path<i64>) -> impl IntoResponse {
    match categories::delete(&state.pool, id).await {
        Ok(true) => StatusCode::OK,
        Ok(false) => StatusCode::NOT_FOUND,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}
