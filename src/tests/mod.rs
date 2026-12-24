//! Tests that use Bloogla the way a browser does: they send real requests to
//! the whole app (routes, middleware, database, templates) and look at the
//! answers. Run them with `cargo test`.
//!
//! Each test makes its own [`TestSite`] with a fresh database, so tests don't
//! affect each other. To add a test, copy one from a file next to this one.
//!
//! - `accessibility`: keyboard and screen reader basics
//! - `authors`: each writer's page
//! - `badges`: numbers next to menu items, the new-version notice
//! - `comment_replies`: answering comments
//! - `demo`: the demo content `cargo run` adds
//! - `dashboard`: moving and hiding the Dashboard's boxes
//! - `media`: uploaded pictures and their smaller WebP copies
//! - `page_cache`: pages kept in memory for visitors
//! - `setup_and_login`: first-run setup, signing in and out, password reset
//! - `posts`: writing posts and what visitors see, private draft links
//! - `post_details`: summary, author, updated date, related and pinned posts
//! - `redirects`: old addresses that lead to new ones
//! - `restore`: restoring a backup .zip
//! - `security`: CSRF, security headers, caching
//! - `settings`: saving settings and your profile
//! - `site_health`: the site's health in the Dashboard's To do
//! - `subscriptions`: readers getting new posts by email
//! - `themes`: every bundled theme draws every page
//! - `upgrades`: databases from other versions
//! - `videos`: short videos in Media

// A test that walks through a whole feature is easier to follow in one piece.
#![allow(clippy::too_many_lines)]

mod accessibility;
mod account_changes;
mod authors;
mod badges;
mod categories;
mod comment_replies;
mod contact;
mod dashboard;
#[cfg(debug_assertions)]
mod demo;
mod home_page;
mod import_export;
mod media;
mod page_cache;
mod post_details;
mod posts;
mod redirects;
mod restore;
mod security;
mod settings;
mod setup_and_login;
mod shared_failures;
mod site_health;
mod subscriptions;
mod themes;
mod trash;
mod upgrades;
mod videos;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode, header};
use sqlx::SqlitePool;
use tower::ServiceExt;
use tower_sessions::SessionManagerLayer;
use tower_sessions_sqlx_store::SqliteStore;

use crate::app::config::Config;
use crate::app::state::AppState;

pub const ADMIN_EMAIL: &str = "owner@example.com";
pub const ADMIN_PASSWORD: &str = "Correct-Horse-9-Battery";
pub const SETUP_CODE: &str = "test-setup-code";

/// Site settings are cached in memory for the whole program, so tests that
/// run a site take turns instead of running at the same time.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A complete Bloogla site with its own database, and one visitor's browser
/// (it keeps the sign-in cookie between requests).
pub struct TestSite {
    app: Router,
    pub pool: SqlitePool,
    themes: Arc<RwLock<crate::services::themes::Themes>>,
    /// What the daily update check found; tests set it instead of asking GitHub.
    pub newer_release: crate::services::updates::NewerRelease,
    /// The visitor's session cookie, once the site has set one.
    cookie: Option<String>,
    /// Each site's visitor has its own address, so rate limits don't mix.
    address: SocketAddr,
    database: PathBuf,
    /// The site's own folder (`data/`, `uploads/`), so nothing a test does
    /// touches the folder `cargo test` runs in.
    pub folder: PathBuf,
    _turn: tokio::sync::MutexGuard<'static, ()>,
}

/// What the site answered.
pub struct Page {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: String,
    /// The answer as sent, for files like the backup .zip.
    pub bytes: Vec<u8>,
}

impl Page {
    /// Where a redirect points.
    pub fn location(&self) -> &str {
        self.headers
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
    }

    pub fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
    }
}

impl TestSite {
    /// A brand-new site that hasn't been set up yet.
    pub async fn new() -> Self {
        Self::with_config(Config::default()).await
    }

    /// A new site behind a local reverse proxy (`BLOOGLA_HOST=127.0.0.1`), so
    /// visitors' addresses come from `X-Forwarded-For`.
    pub async fn behind_proxy() -> Self {
        Self::with_config(Config {
            host: [127, 0, 0, 1].into(),
            ..Config::default()
        })
        .await
    }

    async fn with_config(config: Config) -> Self {
        let turn = ONE_AT_A_TIME.lock().await;
        // A real start always loads `data/secret.key`.
        crate::app::secrets::use_test_key();
        let folder = std::env::temp_dir().join(format!(
            "bloogla-test-site-{}",
            crate::app::security::random_hex(8)
        ));
        std::fs::create_dir_all(folder.join("data")).expect("test site folder");
        let config = Config {
            folder: folder.clone(),
            ..config
        };
        crate::db::settings::invalidate();
        crate::handlers::admin::auth::clear_test_failures();
        crate::handlers::site::analytics::forget_unsaved_views();
        crate::services::import::reset();

        let database = std::env::temp_dir().join(format!(
            "bloogla-test-{}.db",
            crate::app::security::random_hex(8)
        ));
        let pool = crate::db::connect(&format!("sqlite://{}?mode=rwc", database.display()))
            .await
            .expect("test database");
        let state = AppState {
            pool: pool.clone(),
            config,
            themes: Arc::new(RwLock::new(crate::services::themes::Themes::load())),
            setup_pending: Arc::new(AtomicBool::new(true)),
            setup_code: SETUP_CODE.into(),
            newer_release: Arc::default(),
            page_cache: Arc::default(),
        };
        let newer_release = state.newer_release.clone();
        let themes = state.themes.clone();
        let store = SqliteStore::new(pool.clone());
        store.migrate().await.expect("session table");
        let app = crate::server::routes::build(state, SessionManagerLayer::new(store));

        let random = crate::app::security::random_hex(3);
        let bytes = u32::from_str_radix(&random, 16).unwrap_or(1).to_be_bytes();
        let address = SocketAddr::from(([10, bytes[1], bytes[2], bytes[3]], 50000));

        TestSite {
            app,
            pool,
            themes,
            newer_release,
            cookie: None,
            address,
            database,
            folder,
            _turn: turn,
        }
    }

    /// Use a theme made of these templates, to see what themes are given.
    pub async fn use_theme(&mut self, templates: &[(&str, &str)]) {
        self.themes.write().unwrap().add_for_test("test", templates);
        crate::db::settings::save(&self.pool, &[("active_theme", "test".into())])
            .await
            .unwrap();
    }

    /// A site that's been set up, with the owner signed in.
    pub async fn with_owner() -> Self {
        let mut site = Self::new().await;
        let page = site.finish_setup(SETUP_CODE, ADMIN_PASSWORD).await;
        assert_eq!(page.location(), "/admin", "setup failed");
        site
    }

    /// Send the setup form.
    pub async fn finish_setup(&mut self, code: &str, password: &str) -> Page {
        self.post(
            "/setup",
            &[
                ("code", code),
                ("language", "en"),
                ("blog_name", "Test Blog"),
                ("name", "Owner"),
                ("email", ADMIN_EMAIL),
                ("password", password),
                ("confirm_password", password),
            ],
        )
        .await
    }

    /// Sign in with an email and password.
    pub async fn sign_in(&mut self, email: &str, password: &str) -> Page {
        self.post("/admin/login", &[("email", email), ("password", password)])
            .await
    }

    /// Forget the cookie, like a different visitor.
    pub fn new_visitor(&mut self) {
        self.cookie = None;
    }

    /// Open `path` as a visitor's browser would: with a browser's User-Agent
    /// and without this site's sign-in cookie (which is kept for later).
    pub async fn get_as_visitor(&mut self, path: &str) -> Page {
        let signed_in = self.cookie.take();
        let request = Request::get(path).header(
            header::USER_AGENT,
            "Mozilla/5.0 (X11; Linux x86_64) Gecko/20100101 Firefox/140.0",
        );
        let page = self.send(request, Body::empty()).await;
        self.cookie = signed_in;
        page
    }

    /// Send the next requests from this address, like a request Cloudflare
    /// passes on (it comes from one of Cloudflare's servers).
    pub fn connect_from(&mut self, ip: [u8; 4]) {
        self.address = SocketAddr::from((ip, 50000));
    }

    /// Publish a post from the editor and return its address (`/post/slug`).
    pub async fn publish(&mut self, title: &str, status: &str) -> String {
        let page = self
            .post(
                "/admin/posts",
                &[
                    ("title", title),
                    ("content", "Some **text** to read."),
                    ("status", status),
                ],
            )
            .await;
        assert_eq!(page.status, StatusCode::SEE_OTHER, "saving {title} failed");
        let slug = crate::content::text::slugify(title);
        format!("/post/{slug}")
    }

    pub async fn get(&mut self, path: &str) -> Page {
        self.send(Request::get(path), Body::empty()).await
    }

    pub async fn post(&mut self, path: &str, fields: &[(&str, &str)]) -> Page {
        let body: Vec<String> = fields
            .iter()
            .map(|(k, v)| {
                let encode = crate::content::text::url_encode;
                format!("{}={}", encode(k), encode(v))
            })
            .collect();
        let request = Request::post(path)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header("sec-fetch-site", "same-origin");
        self.send(request, Body::from(body.join("&"))).await
    }

    /// Send a file the way a form with `<input type="file" name={field}>` does.
    pub async fn upload(&mut self, path: &str, field: &str, file_name: &str, bytes: &[u8]) -> Page {
        let boundary = "bloogla-test-boundary";
        let mut body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{file_name}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let request = Request::post(path)
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .header("sec-fetch-site", "same-origin");
        self.send(request, Body::from(body)).await
    }

    /// Send any request (with this visitor's cookie) and read the answer.
    pub async fn send(&mut self, request: axum::http::request::Builder, body: Body) -> Page {
        let mut request = request;
        if let Some(cookie) = &self.cookie {
            request = request.header(header::COOKIE, cookie);
        }
        let mut request = request.body(body).expect("request");
        request.extensions_mut().insert(ConnectInfo(self.address));

        let response = self.app.clone().oneshot(request).await.expect("response");
        if let Some(cookie) = response
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|v| v.to_str().ok())
        {
            // Keep `id=...`, drop the attributes after `;`.
            self.cookie = cookie.split(';').next().map(str::to_string);
        }
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        Page {
            status,
            headers,
            body: String::from_utf8_lossy(&bytes).into_owned(),
            bytes: bytes.to_vec(),
        }
    }
}

impl Drop for TestSite {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.database.display()));
        }
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}
