//! Theme pages: home, posts, standalone pages, tags and search, plus
//! redirects from old addresses.

use super::{analytics, base_context, noindex_head, not_found, page_head, seo_head};
use crate::app::models::{Pagination, Post};
use crate::app::state::AppState;
use crate::content::seo::{SeoKind, SeoMeta};
use crate::content::text::{
    display_date, escape_html, local_date, reading_time, url_decode, url_encode,
};
use crate::db::posts::{self, LISTED_POST_FILTER, PUBLIC_POST_FILTER};
use crate::db::settings::{self, CommentMode, Settings};
use crate::db::{categories, tags, users};
use crate::server::routes::post_path;
use crate::services::themes;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Redirect, Response};
use chrono::Datelike;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

/// Characters of plain text in listing excerpts and meta descriptions.
const EXCERPT_CHARS: usize = 180;
const META_DESCRIPTION_CHARS: usize = 160;

/// Related posts shown under a post.
const RELATED_POSTS: usize = 3;

#[derive(Deserialize)]
pub struct ListingQuery {
    page: Option<i64>,
}

#[derive(Deserialize, Default)]
pub struct PostQuery {
    /// Result of sending a comment (`pending`, `slow`, `invalid`).
    comment: Option<String>,
    /// Result of sending the contact form (`sent`, `slow`, `invalid`).
    contact: Option<String>,
    /// Result of subscribing (`check`, `slow`, `invalid`).
    subscribe: Option<String>,
}

#[derive(Deserialize)]
pub struct SearchQuery {
    q: Option<String>,
    page: Option<i64>,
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
            return Redirect::temporary(&with_page("/blog", number)).into_response();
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

/// The newest posts, at `address` (`/` or `/blog`).
async fn latest_posts(
    state: &AppState,
    site: &Settings,
    address: &str,
    page: Option<i64>,
) -> Response {
    let Some((mut posts, pagination)) =
        fetch_listing(state, site, LISTED_POST_FILTER, "", &[], page, |p| {
            with_page(address, p)
        })
        .await
    else {
        return not_found(state).await;
    };

    if pagination.current == 1 {
        pinned_first(state, site, &mut posts).await;
    }

    let mut context = base_context(state, site).await;
    context.insert("posts", &posts);
    context.insert("pagination", &pagination);
    // The home page is the site itself; other lists have their own address.
    let number = page.unwrap_or(1);
    if address != "/" || number > 1 {
        // Until the owner describes the site (Settings → Site), search
        // results still get a sentence instead of a blank.
        let latest = site
            .language
            .tv("The latest posts on {site}.", &site.blog_name);
        let description = if site.blog_description.trim().is_empty() {
            latest.as_str()
        } else {
            site.blog_description.as_str()
        };
        let head = listing_head(
            state,
            site,
            &site.blog_name,
            description,
            &with_page(address, number),
        );
        context.insert("seo_head", &head);
    }

    themes::render(state, &["templates/index.html"], context, StatusCode::OK).await
}

/// Put the pinned post (if there is one, and it's public) before the others.
/// It also stays where its date puts it, on a later page.
async fn pinned_first(state: &AppState, site: &Settings, posts: &mut Vec<Post>) {
    let Some(id) = site.pinned_post else { return };
    if let Some(place) = posts.iter().position(|post| post.id == id) {
        posts[..=place].rotate_right(1);
        return;
    }
    let filter = format!("{LISTED_POST_FILTER} AND id = ?");
    let mut pinned = posts::list_where(&state.pool, &filter, &[&id.to_string()], 1, 0).await;
    as_cards(state, site, &mut pinned).await;
    posts.splice(0..0, pinned);
}

/// The SEO tags for a list of posts at `address` (a tag, or a later page of
/// the home page). Its canonical link is its own address, page included;
/// pointing at the home page would tell search engines it's a copy of the
/// home page, and they'd leave it out.
/// The SEO block of a list of posts. `description` is what search results
/// show under the title.
fn listing_head(
    state: &AppState,
    site: &Settings,
    title: &str,
    description: &str,
    address: &str,
) -> String {
    let canonical_url = format!("{}{address}", state.config.base_url);
    seo_head(
        state,
        site,
        &SeoMeta {
            title,
            description,
            canonical_url: &canonical_url,
            image: None,
            kind: SeoKind::Website,
            noindex: false,
        },
    )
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

/// A year on the archive page, with its posts (newest first).
#[derive(Serialize)]
struct ArchiveYear {
    year: i32,
    posts: Vec<ArchivePost>,
}

/// A post on the archive page: themes get these as `archive`.
#[derive(Serialize)]
struct ArchivePost {
    title: String,
    url: String,
    /// The day it came out, like `Oct 2`.
    date: String,
}

/// GET /archive -> Every post, newest first, under the year it came out.
/// Themes with a `templates/archive.html` draw it themselves from `archive`;
/// others show it as a page, with the list as its text. A page whose
/// address is `archive` keeps it.
pub async fn archive(
    State(state): State<AppState>,
    Query(notices): Query<PostQuery>,
    headers: HeaderMap,
    session: Session,
) -> Response {
    if let Some(page) = posts::find_public(&state.pool, "archive", true).await {
        return render_post(&state, page, &headers, &session, &notices, false).await;
    }
    let site = settings::load(&state.pool).await;
    let lang = site.language;

    let mut years: Vec<ArchiveYear> = Vec::new();
    for (title, slug, published_at) in posts::for_archive(&state.pool).await {
        let Some(day) = local_date(site.timezone, &published_at) else {
            continue;
        };
        let post = ArchivePost {
            title,
            url: post_path(&slug, false),
            date: lang.day_month(day),
        };
        // Posts come newest first, so a new year starts a new group.
        match years.last_mut() {
            Some(last) if last.year == day.year() => last.posts.push(post),
            _ => years.push(ArchiveYear {
                year: day.year(),
                posts: vec![post],
            }),
        }
    }

    let mut content_html = String::new();
    for year in &years {
        content_html.push_str(&format!("<h2>{}</h2>\n<ul>\n", year.year));
        for post in &year.posts {
            content_html.push_str(&format!(
                "<li><a href=\"{}\">{}</a> · {}</li>\n",
                post.url,
                escape_html(&post.title),
                escape_html(&post.date)
            ));
        }
        content_html.push_str("</ul>\n");
    }
    if years.is_empty() {
        content_html = format!("<p>{}</p>", lang.t("No posts yet."));
    }

    let title = lang.t("Archive");
    let canonical_url = format!("{}/archive", state.config.base_url);
    let seo_head = seo_head(
        &state,
        &site,
        &SeoMeta {
            title,
            description: &lang.tv("Every post on {site}, newest first.", &site.blog_name),
            canonical_url: &canonical_url,
            image: None,
            kind: SeoKind::Website,
            noindex: false,
        },
    );
    // Themes without `archive.html` show it like any page.
    let page = Post {
        title: title.to_string(),
        slug: "archive".to_string(),
        status: "published".to_string(),
        is_page: true,
        url: "/archive".to_string(),
        ..Post::default()
    };

    let mut context = base_context(&state, &site).await;
    context.insert("seo_head", &seo_head);
    context.insert("archive", &years);
    context.insert("content_html", &content_html);
    context.insert("post", &page);
    context.insert("comments_enabled", &false);
    context.insert("previous_post", &None::<()>);
    context.insert("next_post", &None::<()>);
    let templates = [
        "templates/archive.html",
        "templates/page.html",
        "templates/post.html",
    ];
    themes::render(&state, &templates, context, StatusCode::OK).await
}

/// GET /tag/:slug -> Posts with a tag.
pub async fn tag(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(query): Query<ListingQuery>,
) -> Response {
    let Some(tag) = tags::find_listed_by_slug(&state.pool, &slug).await else {
        return not_found(&state).await;
    };

    let site = settings::load(&state.pool).await;
    let base_path = format!("/tag/{}", url_encode(&tag.slug));
    let Some((posts, pagination)) = fetch_listing(
        &state,
        &site,
        LISTED_POST_FILTER,
        "AND id IN (SELECT pt.post_id FROM post_tags pt
                    JOIN tags t ON t.id = pt.tag_id WHERE t.slug = ?)",
        &[&tag.slug],
        query.page,
        |p| with_page(&base_path, p),
    )
    .await
    else {
        return not_found(&state).await;
    };

    let mut context = base_context(&state, &site).await;
    let address = with_page(&base_path, query.page.unwrap_or(1));
    let mut head = listing_head(
        &state,
        &site,
        &tag.name,
        &site
            .language
            .tv2("Posts about {tag} on {site}.", &tag.name, &site.blog_name),
        &address,
    );
    // Feed readers find the tag's own feed next to the whole site's.
    head.push_str(&format!(
        "<link rel=\"alternate\" type=\"application/rss+xml\" title=\"{}\" href=\"{}{}\">\n",
        escape_html(&format!("{} · {}", tag.name, site.blog_name)),
        escape_html(&state.config.base_url),
        escape_html(&super::feeds::tag_feed_path(&tag.slug)),
    ));
    context.insert("seo_head", &head);
    context.insert("tag_name", &tag.name);
    context.insert("posts", &posts);
    context.insert("pagination", &pagination);

    themes::render(&state, &["templates/tag.html"], context, StatusCode::OK).await
}

/// GET /category/:slug -> Posts in a category.
///
/// Before categories existed, imported WordPress categories became tags,
/// and their old `/category/...` addresses led to the tag. When there is no
/// such category, that tag's page still answers.
pub async fn category(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(query): Query<ListingQuery>,
) -> Response {
    let Some(category) = categories::find_listed_by_slug(&state.pool, &slug).await else {
        if let Some(tag) = tags::find_listed_by_slug(&state.pool, &slug).await {
            let address = format!("/tag/{}", url_encode(&tag.slug));
            return Redirect::permanent(&address).into_response();
        }
        return not_found(&state).await;
    };

    let site = settings::load(&state.pool).await;
    let base_path = format!("/category/{}", url_encode(&category.slug));
    let Some((posts, pagination)) = fetch_listing(
        &state,
        &site,
        LISTED_POST_FILTER,
        "AND id IN (SELECT pc.post_id FROM post_categories pc
                    JOIN categories c ON c.id = pc.category_id WHERE c.slug = ?)",
        &[&category.slug],
        query.page,
        |p| with_page(&base_path, p),
    )
    .await
    else {
        return not_found(&state).await;
    };

    let mut context = base_context(&state, &site).await;
    let address = with_page(&base_path, query.page.unwrap_or(1));
    let description = if category.description.is_empty() {
        site.language.tv2(
            "Posts in {category} on {site}.",
            &category.name,
            &site.blog_name,
        )
    } else {
        category.description.clone()
    };
    let mut head = listing_head(&state, &site, &category.name, &description, &address);
    head.push_str(&format!(
        "<link rel=\"alternate\" type=\"application/rss+xml\" title=\"{}\" href=\"{}{}\">\n",
        escape_html(&format!("{} · {}", category.name, site.blog_name)),
        escape_html(&state.config.base_url),
        escape_html(&super::feeds::category_feed_path(&category.slug)),
    ));
    context.insert("seo_head", &head);
    context.insert("category_name", &category.name);
    context.insert("category_description", &category.description);
    // Themes made before categories draw this page with their tag page.
    context.insert("tag_name", &category.name);
    context.insert("posts", &posts);
    context.insert("pagination", &pagination);

    let templates = ["templates/category.html", "templates/tag.html"];
    themes::render(&state, &templates, context, StatusCode::OK).await
}

/// Address of a writer's page, percent-encoded like a tag's.
pub fn author_path(slug: &str) -> String {
    format!("/author/{}", url_encode(slug))
}

/// GET /author/:slug -> Someone's posts, with their photo and a few words
/// about them (from their profile).
pub async fn author(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(query): Query<ListingQuery>,
) -> Response {
    let Some(author) = users::find_listed_author(&state.pool, &slug).await else {
        return not_found(&state).await;
    };

    let site = settings::load(&state.pool).await;
    let base_path = author_path(&author.slug);
    let Some((posts, pagination)) = fetch_listing(
        &state,
        &site,
        LISTED_POST_FILTER,
        "AND author_id = ?",
        &[&author.id.to_string()],
        query.page,
        |p| with_page(&base_path, p),
    )
    .await
    else {
        return not_found(&state).await;
    };

    let description = if author.bio.is_empty() {
        site.language
            .tv2("Posts by {name} on {site}.", &author.name, &site.blog_name)
    } else {
        author.bio.clone()
    };
    let address = with_page(&base_path, query.page.unwrap_or(1));
    let head = listing_head(&state, &site, &author.name, &description, &address);

    let mut context = base_context(&state, &site).await;
    context.insert("seo_head", &head);
    context.insert("author", &author);
    // Themes made before author pages draw this page with their tag page.
    context.insert("tag_name", &author.name);
    context.insert("posts", &posts);
    context.insert("pagination", &pagination);

    let templates = ["templates/author.html", "templates/tag.html"];
    themes::render(&state, &templates, context, StatusCode::OK).await
}

/// GET /search?q=... -> Full-text search, shown with the home page template.
pub async fn search(State(state): State<AppState>, Query(query): Query<SearchQuery>) -> Response {
    let search_term = query.q.unwrap_or_default().trim().to_string();
    if search_term.is_empty() {
        return Redirect::to("/").into_response();
    }

    let site = settings::load(&state.pool).await;
    let base_path = format!("/search?q={}", url_encode(&search_term));
    // A query of only punctuation matches nothing.
    let fts_query = posts::search_query(&search_term).unwrap_or_else(|| "\"\"".to_string());
    // Search finds pages too (docs, About...); cards link with `post.url`.
    let Some((posts, pagination)) = fetch_listing(
        &state,
        &site,
        PUBLIC_POST_FILTER,
        "AND id IN (SELECT rowid FROM posts_fts WHERE posts_fts MATCH ?)",
        &[&fts_query],
        query.page,
        |p| with_page(&base_path, p),
    )
    .await
    else {
        return not_found(&state).await;
    };

    let mut context = base_context(&state, &site).await;
    context.insert("seo_head", &noindex_head(&state, &site));
    context.insert("posts", &posts);
    context.insert("pagination", &pagination);
    context.insert("search_query", &search_term);

    themes::render(&state, &["templates/index.html"], context, StatusCode::OK).await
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
            if kind == Some("category") {
                if let Some(category) = categories::find_listed_by_slug(&state.pool, &last).await {
                    let address = format!("/category/{}", url_encode(&category.slug));
                    return Redirect::permanent(&address).into_response();
                }
            }
            if kind == Some("author") {
                if let Some(author) = users::find_listed_author(&state.pool, &last).await {
                    return Redirect::permanent(&author_path(&author.slug)).into_response();
                }
            }
            if matches!(kind, Some("category" | "tag")) {
                if let Some(tag) = tags::find_listed_by_slug(&state.pool, &last).await {
                    let address = format!("/tag/{}", url_encode(&tag.slug));
                    return Redirect::permanent(&address).into_response();
                }
            }
            if let Some(redirect) = redirect_to_slug(&state, &last).await {
                return redirect;
            }
        }
    }
    not_found(&state).await
}

/// KaTeX's style and script, and the few lines that draw a page's formulas
/// with it (`admin/static/js/math.js`). `defer` lets the text show first.
const MATH_HEAD: &str = r#"<link rel="stylesheet" href="/static/katex/katex.min.css">
<script defer src="/static/katex/katex.min.js"></script>
<script defer src="/static/js/math.js"></script>"#;

/// Render a post or page with its SEO tags and comments. `notices` says
/// how sending a comment or the contact form went. A `preview` (a private
/// link to something not published yet) isn't counted as a view, has no
/// comments and asks search engines to stay away.
async fn render_post(
    state: &AppState,
    mut post: Post,
    headers: &HeaderMap,
    session: &Session,
    notices: &PostQuery,
    preview: bool,
) -> Response {
    let comment_notice = notices.comment.as_deref();
    if !preview && analytics::is_countable_view(headers, session).await {
        let referrer = analytics::referrer_host(headers, &state.config.base_url);
        analytics::record_view(post.id, referrer);
    }

    let site = settings::load(&state.pool).await;
    let lang = site.language;
    let content_html = crate::content::render(state, &post.content).await;
    let content_html = crate::content::with_image_copies(&state.pool, &content_html).await;
    let content_html = super::contact::with_form(
        &content_html,
        lang,
        Some(post.id),
        notices.contact.as_deref(),
    );
    let description = post.summary_or_beginning(META_DESCRIPTION_CHARS);
    post.reading_time = reading_time(&post.content);
    posts::load_tags_and_categories(&state.pool, std::slice::from_mut(&mut post)).await;

    let path = if post.is_page && site.home_page == Some(post.id) {
        "/".to_string()
    } else {
        post_path(&post.slug, post.is_page)
    };
    post.url = path.clone();
    post.author_url = post.author_slug.as_deref().map(author_path);
    show_dates(&mut post, &site);
    let canonical_url = format!("{}{path}", state.config.base_url);
    let tag_names: Vec<&str> = post.tags.iter().map(|t| t.name.as_str()).collect();
    // A private draft link is a secret: the owner's code (analytics) would
    // send its address elsewhere, so previews leave it out.
    let seo_head = page_head(
        state,
        &site,
        &SeoMeta {
            title: &post.title,
            description: &description,
            canonical_url: &canonical_url,
            image: post.cover_image.as_deref(),
            kind: if post.is_page {
                SeoKind::Website
            } else {
                SeoKind::Post {
                    published_at: &post.published_at,
                    updated_at: post.updated_at.as_deref(),
                    tags: tag_names,
                    author: post.author_name.as_deref(),
                    author_url: post.author_url.as_deref(),
                }
            },
            noindex: preview,
        },
        !preview,
    );
    // Formulas are drawn by KaTeX, loaded only on pages that have one.
    let seo_head = if content_html.contains("data-math-style") {
        format!("{seo_head}\n{MATH_HEAD}")
    } else {
        seo_head
    };

    let mut context = base_context(state, &site).await;
    context.insert("seo_head", &seo_head);
    context.insert("content_html", &content_html);

    // The older and newer post, for links at the end (empty on pages).
    let (previous_post, next_post) = if post.is_page {
        (None, None)
    } else {
        posts::neighbours(&state.pool, &post).await
    };
    // Related posts, without the two just above.
    if !post.is_page {
        let mut related = posts::related(&state.pool, &post, RELATED_POSTS as i64 + 2).await;
        related.retain(|other| {
            let url = post_path(&other.slug, false);
            ![&previous_post, &next_post]
                .into_iter()
                .flatten()
                .any(|shown| shown.url == url)
        });
        related.truncate(RELATED_POSTS);
        as_cards(state, &site, &mut related).await;
        context.insert("related_posts", &related);

        // Who wrote it: name, photo and a few words, as on their page.
        let author = match &post.author_slug {
            Some(slug) => users::find_listed_author(&state.pool, slug).await,
            None => None,
        };
        context.insert("author", &author);
    }
    context.insert("previous_post", &previous_post);
    context.insert("next_post", &next_post);

    // A post's subscribe form leads back to the post. Private previews have
    // none, and pages keep the one every page has.
    if preview {
        context.insert("subscribe_form", "");
    } else if site.subscriptions_on && !post.is_page {
        let action = format!("{path}/subscribe");
        context.insert(
            "subscribe_form",
            &super::subscribe::form(lang, &action, notices.subscribe.as_deref()),
        );
    }

    // Comments are for posts only. Themes check `comments_enabled`.
    let comments_enabled = !post.is_page && !preview && site.comments != CommentMode::Off;
    context.insert("comments_enabled", &comments_enabled);
    if comments_enabled {
        context.insert(
            "comments",
            &super::comments::approved_for(state, post.id, lang).await,
        );
        context.insert("comment_action", &format!("{path}/comments"));
        context.insert(
            "comment_notice",
            &super::comments::notice(comment_notice).map(|n| lang.t(n)),
        );
    }

    let templates: &[&str] = if post.is_page {
        &["templates/page.html", "templates/post.html"]
    } else {
        &["templates/post.html"]
    };
    context.insert("post", &post);
    let mut response = themes::render(state, templates, context, StatusCode::OK).await;
    // So a copy kept for other visitors still counts as a view of this post.
    if !preview {
        response
            .extensions_mut()
            .insert(crate::server::page_cache::ViewOf(post.id));
    }
    response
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
    let target = posts::moved_to(&state.pool, slug).await;

    target.map(|(new_slug, is_page)| {
        Redirect::permanent(&post_path(&new_slug, is_page)).into_response()
    })
}

/// One page of posts matching `base_filter` (which posts are public, e.g.
/// [`LISTED_POST_FILTER`]) and `extra_filter` (with `binds` for its `?`s).
///
/// `page_url` builds the link for a page number. Returns `None` when `page` is
/// past the last page.
async fn fetch_listing(
    state: &AppState,
    site: &Settings,
    base_filter: &str,
    extra_filter: &str,
    binds: &[&str],
    page: Option<i64>,
    page_url: impl Fn(i64) -> String,
) -> Option<(Vec<Post>, Pagination)> {
    let per_page = site.posts_per_page;
    let current = page.unwrap_or(1).max(1);
    let filter = format!("{base_filter} {extra_filter}");

    let total = posts::count_where(&state.pool, &filter, binds).await;

    let total_pages = ((total + per_page - 1) / per_page).max(1);
    if current > total_pages {
        return None;
    }

    let mut posts = posts::list_where(
        &state.pool,
        &filter,
        binds,
        per_page,
        (current - 1) * per_page,
    )
    .await;

    as_cards(state, site, &mut posts).await;

    let pagination = Pagination {
        current,
        total_pages,
        prev_url: (current > 1).then(|| page_url(current - 1)),
        next_url: (current < total_pages).then(|| page_url(current + 1)),
    };
    Some((posts, pagination))
}

/// Ready posts for a list: post cards show a date, reading time, a short
/// excerpt, tags and fields.
async fn as_cards(state: &AppState, site: &Settings, posts: &mut [Post]) {
    for post in posts.iter_mut() {
        post.url = post_path(&post.slug, post.is_page);
        post.author_url = post.author_slug.as_deref().map(author_path);
        post.reading_time = reading_time(&post.content);
        show_dates(post, site);
        // Themes print the excerpt with `| safe`, so it must be escaped here.
        post.content = escape_html(&post.summary_or_beginning(EXCERPT_CHARS));
    }
    posts::load_tags_and_categories(&state.pool, posts).await;
}

/// Fill in the dates themes show: `created_at` is the day it was published,
/// and `updated_on` the day it was updated, if it was after that.
fn show_dates(post: &mut Post, site: &Settings) {
    let (lang, tz) = (site.language, site.timezone);
    post.created_at = display_date(lang, tz, &post.published_at);
    // Older dates may be stored as `2026-10-01T12:00`.
    let published_at = post.published_at.replace('T', " ");
    post.updated_at = post.updated_at.take().filter(|date| *date > published_at);
    post.updated_on = post
        .updated_at
        .as_deref()
        .map(|date| display_date(lang, tz, date));
}

/// Add `page=N` to a URL, leaving it out for the first page.
fn with_page(path: &str, page: i64) -> String {
    let separator = if path.contains('?') { '&' } else { '?' };
    if page <= 1 {
        path.to_string()
    } else {
        format!("{path}{separator}page={page}")
    }
}
