//! Theme pages.
//!
//! - this file: which page an address shows, and redirects from old addresses
//! - `post`: one post or standalone page
//! - `listings`: the latest posts, tags, categories, authors, search and the
//!   archive

mod listings;
mod post;

pub use listings::{ListingQuery, archive, author, author_path, category, search, tag};

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, Uri, header};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use tower_sessions::Session;

use self::listings::{latest_posts, page_url};
use self::post::render_post;
use super::not_found;
use crate::app::models::Post;
use crate::app::state::AppState;
use crate::content::text::{url_decode, url_encode};
use crate::db::posts;
use crate::db::settings::{self, Settings};
use crate::db::{categories, tags, users};
use crate::server::routes::post_path;

#[derive(Deserialize, Default)]
pub struct PostQuery {
    /// Result of sending a comment (`pending`, `slow`, `invalid`).
    comment: Option<String>,
    /// Result of sending the contact form (`sent`, `slow`, `invalid`).
    contact: Option<String>,
    /// Result of subscribing (`check`, `slow`, `invalid`).
    subscribe: Option<String>,
}

/// GET / -> The latest posts, or the page the owner chose as the home page
/// (Settings → Reading).
pub async fn home(
    State(state): State<AppState>,
    Query(query): Query<ListingQuery>,
    Query(notices): Query<PostQuery>,
    headers: HeaderMap,
    session: Session,
) -> Response {
    let site = settings::load(&state.pool).await;
    if let Some(page) = home_page(&state, &site).await {
        // The posts are at /blog now; links to their later pages follow them.
        if let Some(number) = query.page {
            return Redirect::temporary(&page_url("/blog", number)).into_response();
        }
        return render_post(&state, page, &headers, &session, &notices, false).await;
    }
    latest_posts(&state, &site, "/", query.page).await
}

/// GET /blog -> The latest posts, when a page is the home page.
pub async fn blog(
    State(state): State<AppState>,
    Query(query): Query<ListingQuery>,
    Query(notices): Query<PostQuery>,
    headers: HeaderMap,
    session: Session,
) -> Response {
    let site = settings::load(&state.pool).await;
    if home_page(&state, &site).await.is_some() {
        return latest_posts(&state, &site, "/blog", query.page).await;
    }
    // A page called "blog" from before 1.3 keeps its address.
    if let Some(page) = posts::find_public(&state.pool, "blog", true).await {
        return render_post(&state, page, &headers, &session, &notices, false).await;
    }
    // Otherwise the posts are on the home page. Temporary, because the
    // owner can choose a home page again.
    Redirect::temporary("/").into_response()
}

/// The page shown at `/`, if the owner chose one and it's published (a page
/// moved to the trash brings the latest posts back).
async fn home_page(state: &AppState, site: &Settings) -> Option<Post> {
    posts::find_public_page(&state.pool, site.home_page?).await
}

/// GET /post/:slug -> One post.
pub async fn show_post(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(query): Query<PostQuery>,
    headers: HeaderMap,
    session: Session,
) -> Response {
    if let Some(post) = posts::find_public(&state.pool, &slug, false).await {
        return render_post(&state, post, &headers, &session, &query, false).await;
    }
    match redirect_to_slug(&state, &slug).await {
        Some(redirect) => redirect,
        None => not_found(&state).await,
    }
}

/// GET /:slug -> A standalone page (About, Contact...).
///
/// A post with this slug is redirected to its post URL, so a link that
/// leaves out `/post/` still works.
pub async fn show_page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(query): Query<PostQuery>,
    headers: HeaderMap,
    session: Session,
) -> Response {
    if let Some(page) = posts::find_public(&state.pool, &slug, true).await {
        // The home page has one address, so search engines don't see it twice.
        if settings::load(&state.pool).await.home_page == Some(page.id) {
            return Redirect::temporary("/").into_response();
        }
        return render_post(&state, page, &headers, &session, &query, false).await;
    }
    match redirect_to_slug(&state, &slug).await {
        Some(redirect) => redirect,
        None => not_found(&state).await,
    }
}

/// GET /preview/:token -> A post or page shared with a private link before
/// it's published (Share before publishing, in the editor). Once it's
/// public, the link leads to its own address.
pub async fn preview(
    State(state): State<AppState>,
    Path(token): Path<String>,
    headers: HeaderMap,
    session: Session,
) -> Response {
    let Some(post) = posts::find_by_preview_token(&state.pool, &token).await else {
        return not_found(&state).await;
    };
    if posts::is_live(&post) {
        return Redirect::temporary(&post_path(&post.slug, post.is_page)).into_response();
    }
    let notices = PostQuery::default();
    let mut response = render_post(&state, post, &headers, &session, &notices, true).await;
    // Never kept by browsers or caches, and the link (it works like a
    // password) isn't passed on to sites the draft links to.
    let response_headers = response.headers_mut();
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response_headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response_headers.insert("x-robots-tag", HeaderValue::from_static("noindex"));
    response
}

/// Any other address: the theme's "not found" page.
///
/// Old WordPress addresses end with the post's name (`/2024/05/lemon-cake/`,
/// `/lemon-cake/`), a category's (`/category/desserts/`) or a writer's. After an import
/// they lead to the same page here instead of "not found", which keeps
/// visitors and search rankings.
pub async fn fallback(State(state): State<AppState>, method: Method, uri: Uri) -> Response {
    if method == Method::GET {
        let mut parts = uri.path().trim_end_matches('/').rsplit('/');
        if let Some(last) = parts.next().filter(|part| !part.is_empty()) {
            let last = url_decode(last);
            let kind = parts.next();
            if kind == Some("category")
                && let Some(category) = categories::find_public_by_slug(&state.pool, &last).await
            {
                let address = format!("/category/{}", url_encode(&category.slug));
                return Redirect::permanent(&address).into_response();
            }
            if kind == Some("author")
                && let Some(author) = users::find_public_author(&state.pool, &last).await
            {
                return Redirect::permanent(&author_path(&author.slug)).into_response();
            }
            if matches!(kind, Some("category" | "tag"))
                && let Some(tag) = tags::find_public_by_slug(&state.pool, &last).await
            {
                let address = format!("/tag/{}", url_encode(&tag.slug));
                return Redirect::permanent(&address).into_response();
            }
            if let Some(redirect) = redirect_to_slug(&state, &last).await {
                return redirect;
            }
        }
    }
    not_found(&state).await
}

/// Permanent redirect to the public post or page currently or formerly at `slug`.
async fn redirect_to_slug(state: &AppState, slug: &str) -> Option<Response> {
    for is_page in [false, true] {
        if let Some(post) = posts::find_public(&state.pool, slug, is_page).await {
            return Some(Redirect::permanent(&post_path(&post.slug, post.is_page)).into_response());
        }
    }
    redirect_old_slug(state, slug).await
}

/// If `slug` is an old URL of a public post, redirect to its current URL.
async fn redirect_old_slug(state: &AppState, slug: &str) -> Option<Response> {
    let target = posts::find_moved_slug(&state.pool, slug).await;

    target.map(|post| Redirect::permanent(&post_path(&post.slug, post.is_page)).into_response())
}
