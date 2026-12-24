//! Keeps public pages in memory for visitors, so a busy moment (a post that
//! spreads) doesn't draw the same page from the database again and again.
//!
//! - Only for people who aren't signed in, and only pages that are the same
//!   for everyone: `GET`, no query except `?page=N`, answered with 200 and
//!   HTML or XML, without a cookie or `no-store`.
//! - Everything is forgotten as soon as anything changes on the site (any
//!   form sent that worked: a post saved, a comment, a setting), and each
//!   page after [`MAX_AGE`] anyway, so scheduled posts and view counts
//!   show up on time.
//! - Pages served from memory still count as views, and their forms get a
//!   fresh opening time for the spam check.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes, HttpBody};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::app::state::AppState;

/// How long a page is kept at most.
const MAX_AGE: Duration = Duration::from_secs(30);

/// The most memory all kept pages may use together. Pages beyond it are
/// drawn each time, as without the cache.
const MAX_TOTAL_BYTES: usize = 32 * 1024 * 1024;

/// Pages bigger than this aren't kept.
const MAX_PAGE_BYTES: usize = 1024 * 1024;

/// The name of the sign-in cookie (tower-sessions' default). Anyone with it
/// may see a page drawn for them, so they always get a fresh one.
const SESSION_COOKIE: &str = "id";

/// Added to a post's page by the handler, so a copy served from memory can
/// still be counted as a view of that post.
#[derive(Clone, Copy)]
pub struct ViewedPost(pub i64);

/// The kept pages, by address.
#[derive(Default)]
pub struct PageCache {
    inner: Mutex<Entries>,
}

#[derive(Default)]
struct Entries {
    pages: HashMap<String, CachedPage>,
    total_bytes: usize,
}

#[derive(Clone)]
struct CachedPage {
    kept_at: Instant,
    headers: HeaderMap,
    body: Bytes,
    view_of: Option<ViewedPost>,
}

impl PageCache {
    /// Forget every page (something on the site changed).
    pub fn clear(&self) {
        if let Ok(mut kept) = self.inner.lock() {
            *kept = Entries::default();
        }
    }

    /// The page at `address`, if it was kept less than [`MAX_AGE`] ago.
    fn get(&self, address: &str) -> Option<CachedPage> {
        let kept = self.inner.lock().ok()?;
        kept.pages
            .get(address)
            .filter(|page| page.kept_at.elapsed() < MAX_AGE)
            .cloned()
    }

    /// Keep `page` for `address`, if there's room.
    fn insert(&self, address: String, page: CachedPage) {
        let Ok(mut kept) = self.inner.lock() else {
            return;
        };
        if let Some(old) = kept.pages.remove(&address) {
            kept.total_bytes -= old.body.len();
        }
        if kept.total_bytes + page.body.len() > MAX_TOTAL_BYTES {
            // Make room by dropping pages that are too old to serve anyway.
            kept.pages
                .retain(|_, page| page.kept_at.elapsed() < MAX_AGE);
            kept.total_bytes = kept.pages.values().map(|page| page.body.len()).sum();
            if kept.total_bytes + page.body.len() > MAX_TOTAL_BYTES {
                return;
            }
        }
        kept.total_bytes += page.body.len();
        kept.pages.insert(address, page);
    }
}

/// The middleware: answer from memory when possible, keep what can be kept,
/// and forget everything after a change.
pub async fn serve(State(state): State<AppState>, req: Request, next: Next) -> Response {
    if req.method() != Method::GET && req.method() != Method::HEAD {
        let response = next.run(req).await;
        if response.status().as_u16() < 400 {
            state.page_cache.clear();
        }
        return response;
    }
    let Some(address) = cache_key(&req) else {
        return next.run(req).await;
    };

    if let Some(page) = state.page_cache.get(&address) {
        if let Some(ViewedPost(post_id)) = page.view_of {
            count_view(&state, req.headers(), post_id);
        }
        let mut response = Response::new(Body::from(refresh_form_times(&page.body)));
        *response.headers_mut() = page.headers;
        return response;
    }

    let response = next.run(req).await;
    if !is_cacheable(&response) {
        return response;
    }
    let (parts, body) = response.into_parts();
    // `is_cacheable` checked the length, so reading it all can't go over.
    let Ok(body) = axum::body::to_bytes(body, MAX_PAGE_BYTES).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    state.page_cache.insert(
        address,
        CachedPage {
            kept_at: Instant::now(),
            headers: parts.headers.clone(),
            body: body.clone(),
            view_of: parts.extensions.get::<ViewedPost>().copied(),
        },
    );
    Response::from_parts(parts, Body::from(body))
}

/// The address a request's page is kept under, or `None` when it's not for
/// keeping: not a `GET`, from someone signed in, or with a query other than
/// a page number (anything else, like a search, could make endless copies).
fn cache_key(req: &Request) -> Option<String> {
    if req.method() != Method::GET {
        return None;
    }
    let signed_in = req
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .any(|cookie| cookie.trim().starts_with(&format!("{SESSION_COOKIE}=")));
    if signed_in {
        return None;
    }
    let uri = req.uri();
    let path = uri.path();
    if path.starts_with("/admin") || path.starts_with("/setup") {
        return None;
    }
    match uri.query() {
        None => Some(path.to_string()),
        Some(query) => {
            let page = query.strip_prefix("page=")?;
            (!page.is_empty() && page.len() <= 6 && page.bytes().all(|b| b.is_ascii_digit()))
                .then(|| format!("{path}?{query}"))
        }
    }
}

/// Whether a response is the same for every visitor and worth keeping.
fn is_cacheable(response: &Response) -> bool {
    let headers = response.headers();
    let header_text = |name| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
    };
    let content_type = header_text(header::CONTENT_TYPE);
    response.status() == StatusCode::OK
        && (content_type.starts_with("text/html") || content_type.contains("xml"))
        && !headers.contains_key(header::SET_COOKIE)
        && !header_text(header::CACHE_CONTROL).contains("no-store")
        // A page's length is known once it's drawn (the server writes the
        // Content-Length header later, from this).
        && HttpBody::size_hint(response.body())
            .exact()
            .is_some_and(|length| length <= MAX_PAGE_BYTES as u64)
}

/// Count a view of a post served from memory, as the post's page would.
/// Nobody here is signed in, so only bots and prefetches are left out.
fn count_view(state: &AppState, headers: &HeaderMap, post_id: i64) {
    use crate::handlers::site::analytics;
    if analytics::is_reader(headers) {
        let referrer = analytics::referrer_host(headers, &state.config.base_url);
        analytics::record_view(post_id, referrer);
    }
}

/// The page with a new opening time in its forms (contact, subscribe):
/// their spam check refuses forms sent too soon after the page was opened,
/// and a kept page was drawn earlier.
fn refresh_form_times(body: &Bytes) -> Bytes {
    const OPENED: &str = r#"name="opened" value=""#;
    let Ok(text) = std::str::from_utf8(body) else {
        return body.clone();
    };
    if !text.contains(OPENED) {
        return body.clone();
    }
    let fresh = crate::app::secrets::encrypt(&chrono::Utc::now().timestamp().to_string());
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(OPENED) {
        let value_start = at + OPENED.len();
        out.push_str(&rest[..value_start]);
        out.push_str(&fresh);
        // Skip the old value, up to its closing quote.
        let after = &rest[value_start..];
        rest = after.find('"').map_or("", |end| &after[end..]);
    }
    out.push_str(rest);
    Bytes::from(out)
}
