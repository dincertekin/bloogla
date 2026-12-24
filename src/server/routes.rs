//! Every URL Bloogla answers, and the handler function behind it.
//!
//! To add a page: write a handler in `src/handlers/`, then add a `.route(...)`
//! line in the right group below. Admin routes are grouped by the least role
//! that may use them.

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderName, HeaderValue, header};
use axum::middleware::{from_fn, from_fn_with_state};
use axum::routing::{MethodRouter, delete, get, post};
use tower_governor::governor::GovernorConfigBuilder;
use tower_governor::key_extractor::KeyExtractor;
use tower_governor::{GovernorError, GovernorLayer};
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::compression::CompressionLayer;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_sessions::{SessionManagerLayer, SessionStore};

use super::{assets, middleware, page_cache};
use crate::app::state::AppState;
use crate::content::text::url_encode;
use crate::handlers::{admin, site};

/// Content Security Policy for the admin panel, login and setup: the
/// browser only runs scripts from Bloogla's own files, never inline code or
/// `eval`, so even if someone slipped HTML into a page it couldn't run.
/// Images, audio and video may come from any HTTPS site (posts link to them),
/// and the editor's preview may show YouTube and Vimeo embeds.
const ADMIN_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' https: data:; media-src 'self' https:; \
    frame-src https://www.youtube-nocookie.com https://player.vimeo.com; \
    connect-src 'self'; font-src 'self'; object-src 'none'; base-uri 'self'; \
    form-action 'self'; frame-ancestors 'none'";

/// Public URL path of a post (`/post/slug`) or page (`/slug`), percent-encoded
/// so non-Latin slugs are valid in links, redirects, sitemaps and feeds.
pub fn post_path(slug: &str, is_page: bool) -> String {
    let slug = url_encode(slug);
    if is_page {
        format!("/{slug}")
    } else {
        format!("/post/{slug}")
    }
}

/// Build the app: all routes plus the middleware every request passes through.
pub fn build<S: SessionStore + Clone>(state: AppState, sessions: SessionManagerLayer<S>) -> Router {
    let app = Router::new()
        .merge(public_routes())
        .merge(admin_routes(&state))
        .fallback(site::pages::fallback);

    // Layers wrap everything added before them, so the last one listed runs
    // first: access log → crash guard → sessions → compression → CSRF → setup
    // → ETag → page cache → redirects → headers. (The cache keeps pages before
    // compression and the ETag, which are added to each copy it serves.)
    with_security_headers(app, state.config.production)
        .layer(from_fn_with_state(state.clone(), middleware::redirects))
        .layer(from_fn_with_state(state.clone(), page_cache::serve))
        .layer(from_fn(middleware::etag))
        .layer(from_fn_with_state(state.clone(), middleware::setup_guard))
        .layer(from_fn_with_state(state.clone(), middleware::csrf_guard))
        .layer(CompressionLayer::new())
        .layer(sessions)
        .layer(CatchPanicLayer::custom(middleware::crash_response))
        .layer(from_fn(middleware::access_log))
        .with_state(state)
}

/// The public website, feeds, and files.
fn public_routes() -> Router<AppState> {
    // Uploads have random, never-reused names, so they can be cached forever.
    let uploads = Router::new()
        .fallback_service(ServeDir::new(crate::services::images::UPLOAD_DIR))
        .layer(from_fn(middleware::prefer_webp))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=31536000, immutable"),
        ));
    // A theme's own files, or the shared ones it doesn't have (see
    // `services/themes`, `SHARED`).
    let theme_assets = Router::new()
        .fallback_service(ServeDir::new("themes").fallback(get(site::feeds::shared_theme_file)))
        .layer(from_fn(middleware::theme_static_only));

    Router::new()
        // A contact form sends to the address of the page it's on.
        .route("/", get(site::pages::home).post(contact_form()))
        .route("/blog", get(site::pages::blog))
        .route("/archive", get(site::pages::archive))
        .route("/search", get(site::pages::search))
        .route(
            "/post/{slug}",
            get(site::pages::show_post).post(contact_form()),
        )
        .route(
            "/post/{slug}/comments",
            post(site::comments::submit).layer(DefaultBodyLimit::max(64 * 1024)),
        )
        .route(
            "/post/{slug}/subscribe",
            post(site::subscribe::submit).layer(DefaultBodyLimit::max(16 * 1024)),
        )
        .route(
            site::subscribe::ANYWHERE,
            post(site::subscribe::submit_anywhere).layer(DefaultBodyLimit::max(16 * 1024)),
        )
        .route("/subscribe/{token}", get(site::subscribe::confirm))
        .route(
            "/unsubscribe/{token}",
            get(site::subscribe::unsubscribe_page).post(site::subscribe::unsubscribe),
        )
        .route("/category/{slug}", get(site::pages::category))
        .route("/category/{slug}/rss.xml", get(site::feeds::category_rss))
        .route("/author/{slug}", get(site::pages::author))
        .route("/tag/{slug}", get(site::pages::tag))
        .route("/tag/{slug}/rss.xml", get(site::feeds::tag_rss))
        .route("/preview/{token}", get(site::pages::preview))
        .route("/rss.xml", get(site::feeds::rss))
        .route("/sitemap.xml", get(site::feeds::sitemap))
        .route("/news-sitemap.xml", get(site::feeds::news_sitemap))
        .route("/robots.txt", get(site::feeds::robots_txt))
        .route("/ads.txt", get(site::feeds::ads_txt))
        .route("/favicon.ico", get(site::feeds::favicon))
        .route("/health", get(site::feeds::health))
        .route("/static/{*path}", get(assets::serve_static))
        .nest("/uploads", uploads)
        .nest("/theme-assets", theme_assets)
        // Standalone pages (About, Contact...). Listed last among public
        // routes; the fixed paths above take priority.
        .route("/{slug}", get(site::pages::show_page).post(contact_form()))
}

/// Receiving the contact form (small: a name, an address and a message).
fn contact_form() -> MethodRouter<AppState> {
    post(site::contact::submit).layer(DefaultBodyLimit::max(64 * 1024))
}

/// The admin panel. Everything except login and setup needs a signed-in person.
fn admin_routes(state: &AppState) -> Router<AppState> {
    let admins = Router::new()
        .merge(settings_routes())
        .merge(backup_routes())
        .merge(theme_and_people_routes())
        .route_layer(from_fn(middleware::require_admin));
    let editors = editor_routes().route_layer(from_fn(middleware::require_editor));

    let signed_in = Router::new()
        .merge(admins)
        .merge(editors)
        .merge(author_routes())
        .route_layer(from_fn_with_state(state.clone(), middleware::require_login));

    Router::new()
        .merge(signed_in)
        .route("/admin/login", login_route(state))
        .route(
            "/admin/login/code",
            get(admin::auth::code_page).post(admin::auth::check_code),
        )
        .route("/admin/logout", get(admin::auth::logout))
        .route(
            "/admin/forgot-password",
            get(admin::password_reset::forgot_page).post(admin::password_reset::send_link),
        )
        .route(
            "/admin/reset-password",
            get(admin::password_reset::reset_page).post(admin::password_reset::reset),
        )
        .route("/setup", get(admin::setup::page).post(admin::setup::submit))
        .layer(SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(ADMIN_CSP),
        ))
}

/// Settings, updates, subscribers and redirects. Admins only.
fn settings_routes() -> Router<AppState> {
    Router::new()
        .route("/admin/settings", get(admin::settings::page))
        .route(
            "/admin/settings/general",
            post(admin::settings::update_general),
        )
        .route("/admin/settings/email", post(admin::settings::update_email))
        .route(
            "/admin/settings/email/test",
            post(admin::settings::send_test_email),
        )
        .route(
            "/admin/settings/updates",
            post(admin::updates::save_settings),
        )
        .route("/admin/updates/check", post(admin::updates::check))
        .route("/admin/updates/install", post(admin::updates::install))
        .route(
            "/admin/checklist/hide",
            post(admin::dashboard::hide_checklist),
        )
        .route(
            "/admin/settings/subscribers",
            post(admin::subscribers::save_settings),
        )
        .route("/admin/subscribers.csv", get(admin::subscribers::export))
        .route(
            "/admin/subscribers/import",
            // A little more than the file, for the form around it.
            post(admin::subscribers::import).layer(DefaultBodyLimit::max(
                crate::services::subscriber_list::MAX_FILE_BYTES as usize + 64 * 1024,
            )),
        )
        .route(
            "/admin/subscribers/{id}",
            delete(admin::subscribers::delete),
        )
        .route("/admin/redirects", post(admin::redirects::create))
        .route("/admin/redirects/{id}", delete(admin::redirects::delete))
}

/// Backups, importing and exporting. Admins only.
fn backup_routes() -> Router<AppState> {
    Router::new()
        .route("/admin/backup.zip", get(admin::backup::download))
        .route("/admin/settings/backup", post(admin::backup::save_settings))
        .route("/admin/settings/storage", post(admin::backup::save_storage))
        .route(
            "/admin/backup/restore/check",
            // A whole site's backup can be large.
            post(admin::backup::check_restore).layer(DefaultBodyLimit::max(
                usize::try_from(crate::services::restore::MAX_BACKUP_BYTES).unwrap_or(usize::MAX),
            )),
        )
        .route(
            "/admin/backup/restore/cancel",
            post(admin::backup::cancel_restore),
        )
        .route("/admin/backup/restore", post(admin::backup::restore))
        .route("/admin/import", get(admin::import_export::card))
        .route(
            "/admin/import/check",
            // An export of a big site can be large.
            post(admin::import_export::check).layer(DefaultBodyLimit::max(
                usize::try_from(crate::services::import::MAX_FILE_BYTES).unwrap_or(usize::MAX),
            )),
        )
        .route("/admin/import/start", post(admin::import_export::start))
        .route("/admin/import/reset", post(admin::import_export::reset))
        .route(
            "/admin/export/wordpress.xml",
            get(admin::import_export::export_wordpress),
        )
        .route(
            "/admin/export/markdown.zip",
            get(admin::import_export::export_markdown),
        )
}

/// Appearance and who can sign in. Admins only.
fn theme_and_people_routes() -> Router<AppState> {
    Router::new()
        .route("/admin/themes", get(admin::themes::page))
        .route("/admin/themes/activate", post(admin::themes::activate))
        .route(
            "/admin/themes/{id}/options",
            get(admin::themes::options_page).post(admin::themes::save_options),
        )
        .route(
            "/admin/users",
            get(admin::users::page).post(admin::users::create),
        )
        .route("/admin/users/{id}", delete(admin::users::delete))
        .route("/admin/users/{id}/role", post(admin::users::update_role))
        .route(
            "/admin/users/{id}/password",
            post(admin::users::reset_password),
        )
        .route(
            "/admin/users/{id}/two-factor/off",
            post(admin::users::disable_two_factor),
        )
}

/// Pages, categories, tags, comments and messages. Admins and editors.
fn editor_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/admin/pages",
            get(admin::posts::list_pages).post(admin::posts::create_page),
        )
        .route("/admin/pages/new", get(admin::posts::new_page))
        .route(
            "/admin/pages/{id}/edit",
            get(admin::posts::edit).post(admin::posts::update),
        )
        .route("/admin/pages/{id}", delete(admin::posts::delete))
        .route("/admin/pages/{id}/trash", post(admin::posts::move_to_trash))
        .route("/admin/pages/{id}/restore", post(admin::posts::restore))
        .route(
            "/admin/pages/{id}/share",
            post(admin::posts::share).delete(admin::posts::stop_sharing),
        )
        .route("/admin/pages/bulk", post(admin::posts::bulk))
        .route("/admin/pages/trash", delete(admin::posts::empty_page_trash))
        .route("/admin/categories", get(admin::categories::page))
        .route("/admin/categories/new", post(admin::categories::create))
        .route(
            "/admin/categories/{id}",
            post(admin::categories::update).delete(admin::categories::delete),
        )
        .route("/admin/tags", get(admin::tags::page))
        .route("/admin/tags/new", post(admin::tags::create))
        .route("/admin/tags/{id}", delete(admin::tags::delete))
        .route("/admin/media/{id}", delete(admin::media::delete))
        .route("/admin/comments", get(admin::comments::page))
        .route("/admin/messages", get(admin::messages::page))
        .route("/admin/messages/{id}", delete(admin::messages::delete))
        .route("/admin/comments/{id}", delete(admin::comments::delete))
        .route("/admin/comments/{id}/reply", post(admin::comments::reply))
        .route(
            "/admin/comments/{id}/{action}",
            post(admin::comments::set_status),
        )
}

/// The Dashboard, posts, pictures and one's own profile. Everyone signed in,
/// authors included; post handlers also check who owns each post.
fn author_routes() -> Router<AppState> {
    // Several images at once; each is checked against its own limit.
    let upload_limit = DefaultBodyLimit::max(admin::media::MAX_UPLOAD_REQUEST_BYTES);
    Router::new()
        .route("/admin", get(admin::dashboard::page))
        .route(
            "/admin/dashboard/layout",
            post(admin::dashboard::save_layout),
        )
        .route(
            "/admin/profile",
            get(admin::profile::page).post(admin::profile::update),
        )
        .route(
            "/admin/profile/password",
            post(admin::profile::update_password),
        )
        .route(
            "/admin/profile/color-scheme",
            post(admin::profile::set_color_scheme),
        )
        .route(
            "/admin/profile/two-factor",
            get(admin::profile::two_factor_page).post(admin::profile::enable_two_factor),
        )
        .route(
            "/admin/profile/two-factor/recovery",
            post(admin::profile::new_recovery_codes_page),
        )
        .route(
            "/admin/profile/two-factor/codes",
            get(admin::profile::codes_page),
        )
        .route(
            "/admin/profile/two-factor/off",
            post(admin::profile::disable_two_factor),
        )
        .route(
            "/admin/posts",
            get(admin::posts::list_posts).post(admin::posts::create_post),
        )
        .route("/admin/posts/new", get(admin::posts::new_post))
        .route(
            "/admin/posts/{id}/edit",
            get(admin::posts::edit).post(admin::posts::update),
        )
        .route("/admin/posts/{id}", delete(admin::posts::delete))
        .route("/admin/posts/{id}/trash", post(admin::posts::move_to_trash))
        .route("/admin/posts/{id}/restore", post(admin::posts::restore))
        .route(
            "/admin/posts/{id}/share",
            post(admin::posts::share).delete(admin::posts::stop_sharing),
        )
        .route("/admin/posts/bulk", post(admin::posts::bulk))
        .route("/admin/posts/trash", delete(admin::posts::empty_post_trash))
        .route(
            "/admin/posts/{id}/revisions/{rev}",
            get(admin::posts::revision),
        )
        .route("/admin/preview", post(admin::posts::preview))
        .route(
            "/admin/media",
            get(admin::media::page)
                .post(admin::media::upload)
                .layer(upload_limit),
        )
        .route(
            "/admin/media/picker",
            get(admin::media::picker)
                .post(admin::media::picker_upload)
                .layer(upload_limit),
        )
        .route("/admin/media/{id}/alt", post(admin::media::update_alt))
}

/// The login limit's key: the visitor's address, read the same way as
/// everywhere else ([`crate::handlers::visitor_ip`]), so neither a local
/// proxy nor Cloudflare makes all visitors share one limit.
/// (`tower_governor`'s `SmartIpKeyExtractor` reads the first
/// `X-Forwarded-For` entry, which the visitor writes.)
#[derive(Clone)]
struct VisitorIpKeyExtractor {
    behind_local_proxy: bool,
}

impl KeyExtractor for VisitorIpKeyExtractor {
    type Key = std::net::IpAddr;

    fn extract<T>(&self, req: &axum::http::Request<T>) -> Result<Self::Key, GovernorError> {
        let peer = req
            .extensions()
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .ok_or(GovernorError::UnableToExtractKey)?
            .0
            .ip();
        Ok(crate::handlers::visitor_ip(
            self.behind_local_proxy,
            peer,
            req.headers(),
        ))
    }
}

/// GET and POST /admin/login. Password guessing is slowed down: 5 quick
/// attempts per address, then one more every 12 seconds.
#[expect(clippy::expect_used, reason = "the limit is a constant")]
fn login_route(state: &AppState) -> MethodRouter<AppState> {
    let limit = GovernorConfigBuilder::default()
        .per_second(12)
        .burst_size(5)
        .key_extractor(VisitorIpKeyExtractor {
            behind_local_proxy: state.config.host.is_loopback(),
        })
        .finish()
        .expect("a limit above zero");
    let login = post(admin::auth::login).layer(GovernorLayer::new(limit));
    // Added after the layer, so showing the form isn't rate-limited.
    login.get(admin::auth::login_page)
}

/// Headers that tell browsers to lock the site down: no framing by other
/// sites, no content-type guessing, no camera/microphone/location access.
fn with_security_headers(app: Router<AppState>, https: bool) -> Router<AppState> {
    let app = app
        .layer(SetResponseHeaderLayer::overriding(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        // `if_not_present`: the password reset page sets a stricter
        // `no-referrer` of its own, so its secret link never leaks.
        .layer(SetResponseHeaderLayer::if_not_present(
            header::REFERRER_POLICY,
            HeaderValue::from_static("strict-origin-when-cross-origin"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(
                "frame-ancestors 'none'; base-uri 'self'; object-src 'none'; form-action 'self'",
            ),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("permissions-policy"),
            HeaderValue::from_static(
                "camera=(), microphone=(), geolocation=(), interest-cohort=()",
            ),
        ));
    // Only tell browsers to insist on HTTPS when the site is actually served over it.
    if https {
        app.layer(SetResponseHeaderLayer::overriding(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        ))
    } else {
        app
    }
}

#[cfg(test)]
mod tests {
    /// The admin CSP blocks inline scripts, so they must not creep back into
    /// the templates (they would silently stop working).
    #[test]
    fn admin_templates_have_no_inline_scripts() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/admin/templates");
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let html = std::fs::read_to_string(&path).unwrap().to_lowercase();
            let name = path.display();
            assert!(
                !html.contains("<script>"),
                "{name}: inline <script>; use a file in admin/static/js"
            );
            assert!(!html.contains("hx-on"), "{name}: hx-on runs inline code");
            assert!(!html.contains("javascript:"), "{name}: javascript: URL");
            for handler in [
                " onclick=",
                " onchange=",
                " oninput=",
                " onsubmit=",
                " onload=",
                " onerror=",
            ] {
                assert!(!html.contains(handler), "{name}: inline{handler} handler");
            }
        }
    }
}
