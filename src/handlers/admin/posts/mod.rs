//! Admin screens for posts and pages. Saving itself happens in `db/posts/`.
//!
//! - this file: the lists, and private preview links
//! - `editor`: the editor, saving and the Preview tab
//! - `trash`: the trash and changes to several posts at once

mod editor;
mod trash;

pub use editor::{
    PostEditorTemplate, create_page, create_post, edit, new_page, new_post, preview, revision,
    update,
};
pub use trash::{bulk, delete, empty_page_trash, empty_post_trash, move_to_trash, restore};

use askama::Template;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use serde::Deserialize;

use super::StatusFilter;
use crate::app::models::{CurrentUser, Post};
use crate::app::state::AppState;
use crate::content::text::display_date;
use crate::db::posts;
use crate::db::{settings, tags};
use crate::i18n::Lang;
use crate::server::routes::post_path;

/// One row of the post or page list.
pub struct PostRow {
    pub post: Post,
    pub date: String,
    /// Public URL path when the item is visible to visitors.
    pub public_path: Option<String>,
    /// In the trash: how many days ago it was moved there.
    pub days_in_trash: Option<i64>,
    /// The page shown at the site's address (Settings → Reading).
    pub is_home_page: bool,
    /// Kept first in the list of posts.
    pub is_pinned: bool,
}

impl PostRow {
    /// Days since it went to the trash (0 when it isn't there).
    pub fn trash_days(&self) -> i64 {
        self.days_in_trash.unwrap_or(0)
    }
}

/// Admin post or page list.
#[derive(Template)]
#[template(path = "posts.html")]
pub struct PostsTemplate {
    pub blog_name: String,
    pub me: CurrentUser,
    pub is_page: bool,
    pub admin_path: &'static str,
    pub rows: Vec<PostRow>,
    pub filters: Vec<StatusFilter>,
    pub active_filter: String,
    /// Showing the trash (`?status=trash`).
    pub in_trash: bool,
    /// How many items are in the trash (for "Empty trash").
    pub trash_count: i64,
    /// Days before trashed posts are deleted by themselves.
    pub trash_days: i64,
}

/// Whether an admin screen works with blog posts or standalone pages.
#[derive(Clone, Copy, PartialEq)]
pub enum PostKind {
    Post,
    Page,
}

impl PostKind {
    fn is_page(self) -> bool {
        self == PostKind::Page
    }

    fn of(post: &Post) -> Self {
        if post.is_page {
            PostKind::Page
        } else {
            PostKind::Post
        }
    }

    /// Admin URL prefix, e.g. `/admin/posts`.
    pub fn admin_path(self) -> &'static str {
        match self {
            PostKind::Post => "/admin/posts",
            PostKind::Page => "/admin/pages",
        }
    }
}

#[derive(Deserialize)]
pub struct ListQuery {
    status: Option<String>,
}

pub async fn list_posts(
    state: State<AppState>,
    me: Extension<CurrentUser>,
    query: Query<ListQuery>,
) -> Response {
    list(state, me, query, PostKind::Post).await
}

pub async fn list_pages(
    state: State<AppState>,
    me: Extension<CurrentUser>,
    query: Query<ListQuery>,
) -> Response {
    list(state, me, query, PostKind::Page).await
}

/// GET /admin/posts, /admin/pages -> List with status filters.
/// Authors only see their own posts.
async fn list(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Query(query): Query<ListQuery>,
    kind: PostKind,
) -> Response {
    let mut posts = posts::list_for_admin(&state.pool, &me, kind.is_page()).await;

    // The trash is a list of its own; every other list leaves it out.
    let trashed: Vec<Post>;
    (trashed, posts) = posts.into_iter().partition(|p| p.trashed_at.is_some());
    let active = query.status.unwrap_or_default();
    let in_trash = active == "trash";

    let count = |status: &str| posts.iter().filter(|p| p.status == status).count();
    let mut filters = vec![
        StatusFilter::new("", "All", posts.len()),
        StatusFilter::new("published", "Published", count("published")),
        StatusFilter::new("scheduled", "Scheduled", count("scheduled")),
        StatusFilter::new("draft", "Drafts", count("draft")),
    ];
    // The Trash tab shows only when something is in it (or it's open).
    if !trashed.is_empty() || in_trash {
        filters.push(StatusFilter::new("trash", "Trash", trashed.len()));
    }
    let trash_count = trashed.len() as i64;

    if in_trash {
        posts = trashed;
    } else if !active.is_empty() {
        posts.retain(|p| p.status == active);
    }

    let ids: Vec<i64> = posts.iter().map(|p| p.id).collect();
    let mut tag_map = tags::list_for_posts(&state.pool, &ids).await;
    let site = settings::load(&state.pool).await;
    let tz = site.timezone;

    let rows = posts
        .into_iter()
        .map(|mut post| {
            post.tags = tag_map.remove(&post.id).unwrap_or_default();
            let is_home_page = post.is_page && site.home_page == Some(post.id);
            let public_path = if is_home_page {
                "/".to_string()
            } else {
                post_path(&post.slug, post.is_page)
            };
            PostRow {
                date: display_date(me.lang, tz, &post.published_at),
                public_path: posts::is_live(&post).then_some(public_path),
                days_in_trash: post.trashed_at.as_deref().map(days_ago),
                is_home_page: is_home_page && post.trashed_at.is_none(),
                is_pinned: site.pinned_post == Some(post.id) && post.trashed_at.is_none(),
                post,
            }
        })
        .collect();

    PostsTemplate {
        blog_name: site.blog_name.clone(),
        me,
        is_page: kind.is_page(),
        admin_path: kind.admin_path(),
        rows,
        filters,
        active_filter: active,
        in_trash,
        trash_count,
        trash_days: posts::TRASH_DAYS,
    }
    .into_response()
}

/// Whole days since a stored date (`2026-10-16 09:30:00`).
fn days_ago(date: &str) -> i64 {
    chrono::NaiveDateTime::parse_from_str(date, "%Y-%m-%d %H:%M:%S").map_or(0, |then| {
        (chrono::Utc::now().naive_utc() - then).num_days().max(0)
    })
}

/// POST /admin/posts/:id/share -> Make a private link to read the post
/// before it's published. The editor shows the link (it's a `data-live` part).
pub async fn share(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> StatusCode {
    set_preview_link(&state, &me, id, true).await
}

/// DELETE /admin/posts/:id/share -> Stop sharing: the link stops working.
pub async fn stop_sharing(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> StatusCode {
    set_preview_link(&state, &me, id, false).await
}

async fn set_preview_link(state: &AppState, me: &CurrentUser, id: i64, shared: bool) -> StatusCode {
    if !posts::can_edit_post(&state.pool, me, id).await {
        return StatusCode::NOT_FOUND;
    }
    // 16 random bytes: nobody can guess a link, so only people given it can read.
    let token = shared.then(|| crate::app::security::random_hex(16));
    match posts::set_preview_token(&state.pool, id, token.as_deref()).await {
        Ok(()) => StatusCode::OK,
        Err(e) => {
            tracing::error!("Failed to change the preview link of post {id}: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

fn database_error(lang: Lang) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Html(lang.t("Something went wrong while saving. Please try again.")),
    )
        .into_response()
}
