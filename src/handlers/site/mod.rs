//! The public website: pages drawn by the active theme, feeds, and the forms
//! visitors can send (comments, the contact form).

pub mod analytics;
pub mod comments;
pub mod contact;
pub mod feeds;
pub mod pages;
pub mod subscribe;

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;

use crate::app::state::AppState;
use crate::content::seo::{SeoKind, SeoMeta, SiteInfo, render_head};
use crate::db::settings::{self, Settings};

/// Form submissions (comments) a visitor may send per
/// [`RATE_WINDOW`].
const RATE_LIMIT: usize = 5;
const RATE_WINDOW: Duration = Duration::from_secs(10 * 60);

/// What search results show under the site's name: the owner's description
/// (Settings → Site), or until there is one, a sentence instead of a blank.
fn site_description(site: &Settings) -> String {
    if site.blog_description.trim().is_empty() {
        site.language
            .tv("The latest posts on {site}.", &site.blog_name)
    } else {
        site.blog_description.clone()
    }
}

/// Context every theme template receives: site info, menu, tags, categories and default
/// SEO tags.
async fn base_context(state: &AppState, site: &Settings) -> tera::Context {
    let tags = crate::db::tags::list_public(&state.pool).await;
    let categories = crate::db::categories::list_public(&state.pool).await;
    let seo_head = seo_head(
        state,
        site,
        &SeoMeta {
            title: &site.blog_name,
            description: &site_description(site),
            canonical_url: &state.config.base_url,
            image: None,
            kind: SeoKind::Website,
            noindex: false,
        },
    );

    let mut context = tera::Context::new();
    context.insert("blog_name", &site.blog_name);
    context.insert("blog_description", &site.blog_description);
    context.insert("base_url", &state.config.base_url);
    context.insert("menu", &site.menu());
    context.insert("tags", &tags);
    context.insert("categories", &categories);
    context.insert("search_query", "");
    // Where the list of posts is: `/blog` when a page is the home page.
    let blog_url = if site.home_page.is_some() {
        "/blog"
    } else {
        "/"
    };
    context.insert("blog_url", blog_url);
    context.insert("show_views", &site.show_views);
    context.insert("lang", site.language.code());
    context.insert("t", &site.language.theme_strings());
    context.insert("seo_head", &seo_head);
    // Posts have their own, which leads back to the post (see `render_post`).
    let subscribe_form = if site.subscriptions_on {
        subscribe::form(site.language, subscribe::ANYWHERE, None)
    } else {
        String::new()
    };
    context.insert("subscribe_form", &subscribe_form);
    context
}

/// The SEO `<head>` block for a page, with the owner's code for every page.
fn seo_head(state: &AppState, site: &Settings, meta: &SeoMeta) -> String {
    page_head(state, site, meta, true)
}

/// The SEO `<head>` block, with or without the owner's code (Settings →
/// Site). Pages whose address is a secret leave it out, so services like
/// analytics never receive that address.
fn page_head(state: &AppState, site: &Settings, meta: &SeoMeta, owner_code: bool) -> String {
    let mut head = render_head(
        meta,
        &SiteInfo {
            name: &site.blog_name,
            base_url: &state.config.base_url,
            publisher_type: &site.publisher_type,
            publisher_name: site.publisher(),
            icon: (!site.site_icon.is_empty()).then_some(site.site_icon.as_str()),
            news: site.news_site,
        },
    );
    if !owner_code {
        return head;
    }
    // Checked again in case the database was edited by hand.
    if let Ok(code) = crate::content::seo::check_head_code(&site.head_code, site.allow_outside_code)
        && !code.is_empty()
    {
        head.push('\n');
        head.push_str(&code);
    }
    head
}

/// The meta for pages search engines should skip.
fn noindex_meta<'a>(state: &'a AppState, site: &'a Settings) -> SeoMeta<'a> {
    SeoMeta {
        title: &site.blog_name,
        description: "",
        canonical_url: &state.config.base_url,
        image: None,
        kind: SeoKind::Website,
        noindex: true,
    }
}

/// SEO tags for pages search engines should skip (search results, 404s, notices).
fn noindex_head(state: &AppState, site: &Settings) -> String {
    seo_head(state, site, &noindex_meta(state, site))
}

/// The `<head>` block for a page whose address holds someone's secret link
/// (subscribing and unsubscribing): search engines skip it, and the
/// owner's code for every page is left out.
fn private_head(state: &AppState, site: &Settings) -> String {
    page_head(state, site, &noindex_meta(state, site), false)
}

/// Themed 404 page (plain HTML when the theme has no `404.html`).
pub async fn not_found(state: &AppState) -> Response {
    let site = settings::load(&state.pool).await;
    let mut context = base_context(state, &site).await;
    context.insert("seo_head", &noindex_head(state, &site));
    crate::services::themes::render(
        state,
        &["templates/404.html"],
        context,
        StatusCode::NOT_FOUND,
    )
    .await
}

/// Recent form submissions per visitor address.
static RECENT: Mutex<Option<HashMap<IpAddr, VecDeque<Instant>>>> = Mutex::new(None);

/// Rate limit shared by public forms. Records a submission from the visitor
/// and returns false when they've sent too many lately.
pub fn is_within_rate_limit(state: &AppState, peer: SocketAddr, headers: &HeaderMap) -> bool {
    let ip = crate::handlers::client_ip(state, peer, headers);
    let Ok(mut guard) = RECENT.lock() else {
        return true;
    };
    let map = guard.get_or_insert_with(HashMap::new);
    let now = Instant::now();
    map.retain(|_, times| {
        times.retain(|t| now.duration_since(*t) < RATE_WINDOW);
        !times.is_empty()
    });
    let times = map.entry(ip).or_default();
    if times.len() >= RATE_LIMIT {
        return false;
    }
    times.push_back(now);
    true
}
