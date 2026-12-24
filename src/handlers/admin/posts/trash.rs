//! Moving posts and pages to the trash and back, deleting them, and changing
//! several at once.

use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum_extra::extract::Form;
use serde::Deserialize;

use super::PostKind;
use crate::app::models::CurrentUser;
use crate::app::state::AppState;
use crate::content::text::escape_html;
use crate::db::posts::{self, PostError};
use crate::services::backup::write_backup_before;

/// What a trash action answers: nothing to show (the row closes up), or
/// why it didn't work.
fn trash_status(result: Result<u64, PostError>) -> StatusCode {
    match result {
        // Nothing changed: it isn't (or is no longer) where the button
        // expects, like deleting a post that isn't in the trash.
        Ok(0) => StatusCode::NOT_FOUND,
        Ok(_) => StatusCode::OK,
        Err(PostError::NotFound) => StatusCode::NOT_FOUND,
        Err(PostError::Forbidden) => StatusCode::FORBIDDEN,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

#[derive(Deserialize)]
pub struct TrashQuery {
    /// Sent from the editor: go back to the list afterwards.
    #[serde(default)]
    back: Option<String>,
}

/// POST /admin/posts/:id/trash -> Move to the trash. No question first: it
/// can be undone, and the answer is a note with "Undo" above the list.
pub async fn move_to_trash(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path(id): Path<i64>,
    Query(query): Query<TrashQuery>,
) -> Response {
    let result = posts::move_to_trash(&state.pool, &me, &[id]).await;
    let status = trash_status(result);
    if status != StatusCode::OK {
        return status.into_response();
    }
    let Some(post) = posts::find(&state.pool, id).await else {
        return StatusCode::OK.into_response();
    };
    let kind = PostKind::of(&post);
    if query.back.is_some() {
        return ([("HX-Redirect", kind.admin_path())], ()).into_response();
    }
    // Swapped into the note above the list, beside the row closing up.
    Html(format!(
        r#"<div id="trash-notice" class="trash-notice" role="status" hx-swap-oob="true"><span>{}</span><button type="button" class="btn btn-secondary btn-sm" hx-post="{}/{id}/restore?undo=1" hx-target="this" hx-swap="none">{}</button></div>"#,
        escape_html(&me.tv("“{title}” moved to the trash.", &post.title)),
        kind.admin_path(),
        me.t("Undo"),
    ))
    .into_response()
}

#[derive(Deserialize)]
pub struct RestoreQuery {
    /// "Undo" right after moving it: the list shows it again.
    #[serde(default)]
    undo: Option<String>,
}

/// POST /admin/posts/:id/restore -> Take out of the trash.
pub async fn restore(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path(id): Path<i64>,
    Query(query): Query<RestoreQuery>,
) -> Response {
    let status = trash_status(posts::restore(&state.pool, &me, &[id]).await);
    if status == StatusCode::OK && query.undo.is_some() {
        // The note goes, and the row opens up again (admin.js).
        return (
            [("HX-Trigger", "undone")],
            Html(r#"<div id="trash-notice" class="trash-notice" role="status" hx-swap-oob="true"></div>"#),
        )
            .into_response();
    }
    status.into_response()
}

/// DELETE /admin/posts/:id -> Delete a post or page in the trash for good.
pub async fn delete(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> StatusCode {
    trash_status(posts::delete_trashed(&state.pool, &me, &[id]).await)
}

pub async fn empty_post_trash(state: State<AppState>, me: Extension<CurrentUser>) -> StatusCode {
    empty_trash(state, me, PostKind::Post).await
}

pub async fn empty_page_trash(state: State<AppState>, me: Extension<CurrentUser>) -> StatusCode {
    empty_trash(state, me, PostKind::Page).await
}

/// DELETE /admin/posts/trash, /admin/pages/trash -> Empty the trash, after
/// saving a backup of the site (it can't be undone).
async fn empty_trash(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    kind: PostKind,
) -> StatusCode {
    let saved = write_backup_before("empty-trash", &state.pool, &state.config.folder).await;
    if let Err(e) = saved {
        tracing::error!("Trash not emptied, the backup failed: {e}");
        return StatusCode::INTERNAL_SERVER_ERROR;
    }
    trash_status(posts::empty_trash(&state.pool, &me, kind.is_page()).await)
}

#[derive(Deserialize)]
pub struct BulkForm {
    /// Which button was clicked: publish, draft, trash, restore or delete.
    action: String,
    /// The ticked posts.
    #[serde(default)]
    ids: Vec<i64>,
}

/// POST /admin/posts/bulk, /admin/pages/bulk -> Change the ticked posts at
/// once. Only the ones this person may edit change. The page reloads to
/// show the result.
pub async fn bulk(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Form(form): Form<BulkForm>,
) -> Response {
    if form.ids.is_empty() {
        return crate::handlers::admin::alert(me.lang, "error", "Tick the posts to change first.");
    }
    let pool = &state.pool;
    let result = match form.action.as_str() {
        "publish" => posts::publish(pool, &me, &form.ids).await,
        "draft" => posts::unpublish(pool, &me, &form.ids).await,
        "trash" => posts::move_to_trash(pool, &me, &form.ids).await,
        "restore" => posts::restore(pool, &me, &form.ids).await,
        "delete" => posts::delete_trashed(pool, &me, &form.ids).await,
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };
    match result {
        Ok(_) => (
            [("HX-Trigger", "reload-page")],
            crate::handlers::admin::alert(me.lang, "success", "Done."),
        )
            .into_response(),
        Err(PostError::Forbidden | PostError::NotFound) => crate::handlers::admin::alert(
            me.lang,
            "error",
            "These posts can't be changed by you. Ask an admin if they need changing.",
        ),
        Err(_) => crate::handlers::admin::alert(
            me.lang,
            "error",
            "Something went wrong while saving. Please try again.",
        ),
    }
}
