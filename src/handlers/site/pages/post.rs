//! One post or standalone page, with its SEO tags, comments and forms.

use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use tower_sessions::Session;

use super::PostQuery;
use super::listings::{author_path, fill_dates, prepare_cards};
use crate::app::models::Post;
use crate::app::state::AppState;
use crate::content::seo::{SeoKind, SeoMeta};
use crate::content::text::reading_time;
use crate::db::posts;
use crate::db::settings::{self, CommentMode, Settings};
use crate::db::users;
use crate::handlers::site::{analytics, base_context, page_head};
use crate::server::routes::post_path;
use crate::services::themes;

const META_DESCRIPTION_CHARS: usize = 160;

/// Related posts shown under a post.
const RELATED_POSTS: usize = 3;

/// KaTeX's style and script, and the few lines that draw a page's formulas
/// with it (`admin/static/js/math.js`). `defer` lets the text show first.
const MATH_HEAD: &str = r#"<link rel="stylesheet" href="/static/katex/katex.min.css">
<script defer src="/static/katex/katex.min.js"></script>
<script defer src="/static/js/math.js"></script>"#;

/// Render a post or page with its SEO tags and comments. `notices` says
/// how sending a comment or the contact form went. A `preview` (a private
/// link to something not published yet) isn't counted as a view, has no
/// comments and asks search engines to stay away.
pub(super) async fn render_post(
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
    let content_html = crate::content::add_image_srcset(&state.pool, &content_html).await;
    let content_html = crate::handlers::site::contact::insert_form(
        &content_html,
        lang,
        Some(post.id),
        notices.contact.as_deref(),
    );
    let description = post.summary_or_excerpt(META_DESCRIPTION_CHARS);
    post.reading_time = reading_time(&post.content);
    posts::load_tags_and_categories(&state.pool, std::slice::from_mut(&mut post)).await;

    let path = if post.is_page && site.home_page == Some(post.id) {
        "/".to_string()
    } else {
        post_path(&post.slug, post.is_page)
    };
    post.url = path.clone();
    post.author_url = post.author_slug.as_deref().map(author_path);
    fill_dates(&mut post, &site);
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

    insert_neighbours(state, &site, &post, &mut context).await;

    // A post's subscribe form leads back to the post. Private previews have
    // none, and pages keep the one every page has.
    if preview {
        context.insert("subscribe_form", "");
    } else if site.subscriptions_on && !post.is_page {
        let action = format!("{path}/subscribe");
        context.insert(
            "subscribe_form",
            &crate::handlers::site::subscribe::form(lang, &action, notices.subscribe.as_deref()),
        );
    }

    // Comments are for posts only. Themes check `comments_enabled`.
    let comments_enabled = !post.is_page && !preview && site.comments != CommentMode::Off;
    context.insert("comments_enabled", &comments_enabled);
    if comments_enabled {
        context.insert(
            "comments",
            &crate::handlers::site::comments::approved_for(state, post.id, lang).await,
        );
        context.insert("comment_action", &format!("{path}/comments"));
        context.insert(
            "comment_notice",
            &crate::handlers::site::comments::notice(comment_notice).map(|n| lang.t(n)),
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
            .insert(crate::server::page_cache::ViewedPost(post.id));
    }
    response
}

/// Give the theme the posts around `post` and its author: the older and
/// newer post for links at the end (empty on pages), related posts, and who
/// wrote it.
async fn insert_neighbours(
    state: &AppState,
    site: &Settings,
    post: &Post,
    context: &mut tera::Context,
) {
    let (previous_post, next_post) = if post.is_page {
        (None, None)
    } else {
        posts::find_neighbours(&state.pool, post).await
    };
    if !post.is_page {
        // Related posts, without the two just above.
        let mut related = posts::find_related(&state.pool, post, RELATED_POSTS as i64 + 2).await;
        related.retain(|other| {
            let url = post_path(&other.slug, false);
            ![&previous_post, &next_post]
                .into_iter()
                .flatten()
                .any(|shown| shown.url == url)
        });
        related.truncate(RELATED_POSTS);
        prepare_cards(state, site, &mut related).await;
        context.insert("related_posts", &related);

        // Name, photo and a few words, as on the author's page.
        let author = match &post.author_slug {
            Some(slug) => users::find_public_author(&state.pool, slug).await,
            None => None,
        };
        context.insert("author", &author);
    }
    context.insert("previous_post", &previous_post);
    context.insert("next_post", &next_post);
}
