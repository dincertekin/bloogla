//! Themes: the folders in `themes/` that decide how the public site looks.
//!
//! A theme is a folder with a `theme.toml` and Tera templates (see the README).
//! The bundled themes are compiled into the binary and written to `themes/`
//! on first start. A developer can add another theme by putting its folder
//! there and restarting.
//!
//! Every theme's templates are loaded separately, so a broken theme is only
//! marked as broken (with the reason, shown in Admin → Themes) and the site
//! keeps working with the default theme.
//!
//! - `boxes`: what a theme adds for posts, like `[note "…"]`
//! - `install`: writing and upgrading the bundled themes
//! - `options`: the settings a theme offers (colors, texts...)

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::SystemTime;

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use rust_embed::RustEmbed;
use serde::Deserialize;
use tera::Tera;

use crate::app::state::AppState;

mod boxes;
mod install;
pub mod options;
pub use boxes::ThemeBox;
pub use install::install_bundled;
use options::ThemeOption;

/// Where installed themes live, one folder each.
const THEMES_DIR: &str = "themes";

/// Parts every bundled theme uses (comments, pagination, the light and dark
/// button, code highlighting...), kept once in `themes/_shared/` instead of
/// in each theme. A theme that has its own copy of one uses its own; one
/// that doesn't gets this one. It isn't a theme itself, and it's built into
/// Bloogla, not installed.
pub const SHARED: &str = "_shared";

/// Themes shipped with Bloogla.
// A site's own folders, made when Bloogla is started inside `themes/` by
// mistake, are never built in: they hold its database and secret key.
#[derive(RustEmbed)]
#[folder = "themes/"]
#[exclude = "*.DS_Store"]
#[exclude = "data/*"]
#[exclude = "uploads/*"]
#[exclude = "themes/*"]
struct BundledThemes;

/// The `theme.toml` of a theme.
#[derive(Debug, Clone, Deserialize)]
pub struct ThemeMeta {
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub preview_image: Option<String>,
    /// Extra sources the theme loads from, added to the page's Content
    /// Security Policy, e.g. `font-src = ["https://fonts.gstatic.com"]`
    /// under a `[csp]` table.
    #[serde(default)]
    pub csp: BTreeMap<String, Vec<String>>,
    /// Settings the theme offers, as `[[options]]` (see `options.rs`).
    #[serde(default)]
    pub options: Vec<ThemeOption>,
}

/// Content Security Policy for theme pages: scripts, styles and fonts from the
/// site itself; images, audio and video from any HTTPS site (posts link to
/// them); YouTube and Vimeo embeds. Themes can add sources in `theme.toml`.
const PUBLIC_CSP: &[(&str, &str)] = &[
    ("default-src", "'self'"),
    ("script-src", "'self'"),
    ("style-src", "'self' 'unsafe-inline'"),
    ("img-src", "'self' https: data:"),
    ("media-src", "'self' https:"),
    (
        "frame-src",
        "https://www.youtube-nocookie.com https://player.vimeo.com",
    ),
    ("connect-src", "'self'"),
    ("font-src", "'self'"),
    ("object-src", "'none'"),
    ("base-uri", "'self'"),
    ("form-action", "'self'"),
    ("frame-ancestors", "'none'"),
];

/// The few lines a page runs before it's drawn: the visitor's own light or
/// dark choice (saved by the button, see a bundled theme's `scheme.js`), so
/// the page shows in it from the first moment instead of flashing the other
/// colors. Themes put `{{ scheme_script | safe }}` in `<head>`. It's in the
/// page itself because a separate file would make phones wait for one more
/// download before drawing anything.
const SCHEME_SCRIPT: &str = r#"try{var s=localStorage.getItem("bloogla:scheme");if(s==="light"||s==="dark")document.documentElement.dataset.scheme=s}catch(e){}"#;

/// The page policy allows exactly [`SCHEME_SCRIPT`] by its hash
/// (`'sha256-…'`): no other script in a page can run.
fn scheme_script_hash() -> &'static str {
    static HASH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HASH.get_or_init(|| {
        use sha2::{Digest, Sha256};
        format!(
            "'sha256-{}'",
            base64(&Sha256::digest(SCHEME_SCRIPT.as_bytes()))
        )
    })
}

/// Bytes as standard Base64 (with `=` padding), as hashes in a security
/// policy are written.
fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The page policy for a theme: [`PUBLIC_CSP`] plus the theme's own sources.
fn content_security_policy(meta: Option<&ThemeMeta>) -> String {
    let mut policy: Vec<(String, String)> = PUBLIC_CSP
        .iter()
        .map(|(d, s)| match *d {
            "script-src" => (d.to_string(), format!("{s} {}", scheme_script_hash())),
            _ => (d.to_string(), s.to_string()),
        })
        .collect();
    for (directive, sources) in meta.map(|m| &m.csp).into_iter().flatten() {
        // Only plain names and sources; nothing that could end the header early.
        let is_safe =
            |s: &str| !s.is_empty() && !s.contains([';', ',', '\n', '\r']) && !s.contains(' ');
        if !is_safe(directive) {
            continue;
        }
        let extra: Vec<&str> = sources
            .iter()
            .map(String::as_str)
            .filter(|s| is_safe(s))
            .collect();
        match policy.iter_mut().find(|(d, _)| d == directive) {
            Some((_, existing)) => existing.extend(extra.iter().map(|s| format!(" {s}"))),
            None => policy.push((directive.clone(), extra.join(" "))),
        }
    }
    policy
        .iter()
        .map(|(d, s)| format!("{d} {s}"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Templates every theme must have.
const REQUIRED_TEMPLATES: &[&str] = &[
    "templates/index.html",
    "templates/post.html",
    "templates/tag.html",
];

#[derive(Debug, Clone)]
pub struct ThemeInfo {
    /// Folder name, e.g. `default`.
    pub id: String,
    pub meta: ThemeMeta,
    /// Why the theme can't be used, if it can't.
    pub error: Option<String>,
}

impl ThemeInfo {
    /// True for themes that come with Bloogla (they can't be deleted).
    pub fn is_bundled(&self) -> bool {
        is_bundled(&self.id)
    }

    /// The preview picture's address. `preview_image` in `theme.toml` may be a
    /// path inside the theme (`static/preview.png`) or a full URL.
    pub fn preview_url(&self) -> Option<String> {
        let image = self.meta.preview_image.as_deref()?.trim();
        if image.is_empty() {
            None
        } else if image.starts_with('/') || image.starts_with("https://") {
            Some(image.to_string())
        } else {
            Some(format!("/theme-assets/{}/{image}", self.id))
        }
    }
}

fn is_bundled(id: &str) -> bool {
    BundledThemes::get(&format!("{id}/theme.toml")).is_some()
}

/// A theme ready to render pages with.
pub struct UsableTheme<'a> {
    pub id: &'a str,
    pub meta: &'a ThemeMeta,
    pub tera: &'a Tera,
    pub boxes: &'a [ThemeBox],
}

struct LoadedTheme {
    info: ThemeInfo,
    /// `None` when the theme is broken.
    tera: Option<Tera>,
    /// When its newest file changed, as it was loaded (see `reload_if_changed`).
    changed: Option<SystemTime>,
    /// The boxes it adds for posts.
    boxes: Vec<ThemeBox>,
}

/// Every installed theme with its templates, kept in `AppState`.
#[derive(Default)]
pub struct Themes {
    themes: BTreeMap<String, LoadedTheme>,
}

impl Themes {
    /// Read every theme folder in `themes/`.
    pub fn load() -> Self {
        let mut themes = Themes::default();
        if let Ok(entries) = fs::read_dir(THEMES_DIR) {
            for entry in entries.flatten() {
                let Some(id) = entry.file_name().to_str().map(str::to_string) else {
                    continue;
                };
                // Hidden folders (like .git) aren't themes, and neither are
                // the shared parts (in the source folder, during development).
                if !id.starts_with('.') && id != SHARED {
                    themes.reload(&id);
                }
            }
        }
        for theme in themes.themes.values() {
            if let Some(error) = &theme.info.error {
                tracing::warn!("Theme '{}' can't be used: {error}", theme.info.id);
            }
        }
        themes
    }

    /// Read one theme again (after its files changed).
    pub fn reload(&mut self, id: &str) {
        let dir = Path::new(THEMES_DIR).join(id);
        if dir.is_dir() {
            self.themes.insert(id.to_string(), load_theme(id, &dir));
        } else {
            self.themes.remove(id);
        }
    }

    /// Read one theme again, but only if one of its files changed since it was
    /// loaded. Checking costs a few file dates; loading costs much more.
    pub fn reload_if_changed(&mut self, id: &str) {
        let dir = Path::new(THEMES_DIR).join(id);
        let loaded = self.themes.get(id).and_then(|theme| theme.changed);
        // A test's theme (see `add_for_test`) has no folder to read again.
        if dir.is_dir() && (loaded.is_none() || newest_change(&dir) != loaded) {
            self.reload(id);
        }
    }

    /// A theme made of `(path, text)` templates, to test what themes get.
    #[cfg(test)]
    pub fn add_for_test(&mut self, id: &str, templates: &[(&str, &str)]) {
        let mut tera = Tera::default();
        tera.add_raw_templates(templates.iter().copied())
            .expect("templates");
        let info = ThemeInfo {
            id: id.to_string(),
            meta: toml::from_str("name = 'Test'\nversion = '1'\nauthor = ''\ndescription = ''")
                .expect("theme.toml"),
            error: None,
        };
        let theme = LoadedTheme {
            info,
            tera: Some(tera),
            changed: None,
            boxes: templates
                .iter()
                .filter_map(|(path, text)| {
                    let name = path.strip_prefix("shortcodes/")?.strip_suffix(".html")?;
                    Some(boxes::describe(name, text))
                })
                .collect(),
        };
        self.themes.insert(id.to_string(), theme);
    }

    /// Every installed theme, the bundled ones first.
    pub fn list(&self) -> Vec<ThemeInfo> {
        let mut list: Vec<ThemeInfo> = self.themes.values().map(|t| t.info.clone()).collect();
        list.sort_by_key(|t| (!t.is_bundled(), t.meta.name.to_lowercase()));
        list
    }

    /// The theme `id` if it's installed and works.
    pub fn usable(&self, id: &str) -> Option<UsableTheme<'_>> {
        let theme = self.themes.get(id)?;
        Some(UsableTheme {
            id: &theme.info.id,
            meta: &theme.info.meta,
            tera: theme.tera.as_ref()?,
            boxes: &theme.boxes,
        })
    }

    /// The theme to show visitors: the chosen one, or the default theme if
    /// the chosen one was removed or is broken.
    pub fn pick(&self, chosen: &str) -> Option<UsableTheme<'_>> {
        self.usable(chosen).or_else(|| self.usable("default"))
    }
}

/// Folder names that are safe in URLs and file paths: `my-theme_2`.
fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Add the shared templates (`templates/comments.html`...) that the theme
/// doesn't have a copy of itself.
fn add_shared_templates(tera: &mut Tera) -> tera::Result<()> {
    let prefix = format!("{SHARED}/");
    let own: std::collections::HashSet<String> =
        tera.get_template_names().map(str::to_string).collect();
    let shared: Vec<(String, String)> = BundledThemes::iter()
        .filter_map(|path| {
            let name = path.strip_prefix(&prefix)?.to_string();
            let is_template = name.starts_with("templates/") && name.ends_with(".html");
            if !is_template || own.contains(&name) {
                return None;
            }
            let file = BundledThemes::get(&path)?;
            Some((name, String::from_utf8_lossy(&file.data).into_owned()))
        })
        .collect();
    tera.add_raw_templates(shared)
}

/// A shared file a theme's page asks for at `static/<path>` and doesn't have
/// itself (`/theme-assets/<theme>/static/js/prism.js`): its contents and type.
pub fn shared_static(path: &str) -> Option<(Vec<u8>, String)> {
    let file = BundledThemes::get(&format!("{SHARED}/static/{path}"))?;
    let kind = file.metadata.mimetype().to_string();
    Some((file.data.into_owned(), kind))
}

/// Read a theme's `theme.toml` and templates from `dir`.
/// When the newest file in a theme's folder changed. Its `static/` files are
/// served as they are, so only the templates and `theme.toml` count.
fn newest_change(dir: &Path) -> Option<SystemTime> {
    let mut newest = None;
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        let changed = if path.is_dir() {
            if entry.file_name() == "static" {
                continue;
            }
            newest_change(&path)
        } else {
            entry.metadata().and_then(|m| m.modified()).ok()
        };
        newest = newest.max(changed);
    }
    newest
}

fn load_theme(id: &str, dir: &Path) -> LoadedTheme {
    let changed = newest_change(dir);
    let broken = |meta: ThemeMeta, error: String| LoadedTheme {
        info: ThemeInfo {
            id: id.to_string(),
            meta,
            error: Some(error),
        },
        tera: None,
        changed,
        boxes: Vec::new(),
    };
    let unnamed = || ThemeMeta {
        name: id.to_string(),
        version: "?".into(),
        author: String::new(),
        description: String::new(),
        preview_image: None,
        csp: BTreeMap::new(),
        options: Vec::new(),
    };

    if !is_valid_id(id) {
        return broken(
            unnamed(),
            "The folder name may only use lowercase letters, numbers, - and _.".into(),
        );
    }
    let meta: ThemeMeta = match fs::read_to_string(dir.join("theme.toml")) {
        Err(_) => return broken(unnamed(), "theme.toml is missing.".into()),
        Ok(text) => match toml::from_str(&text) {
            Ok(meta) => meta,
            Err(e) => return broken(unnamed(), format!("theme.toml: {}", e.message())),
        },
    };
    if let Err(problem) = options::check(&meta.options) {
        return broken(meta, format!("theme.toml: {problem}"));
    }
    let pattern = format!("{}/**/*.html", dir.display());
    let mut tera = match Tera::new(&pattern) {
        Ok(tera) => tera,
        Err(e) => {
            // Paths inside the theme are enough: `templates/index.html`.
            let mut error = describe_error(&e);
            if let Ok(full) = dir.canonicalize() {
                error = error.replace(&format!("{}/", full.display()), "");
            }
            return broken(meta, error.trim_start_matches(['\n', '*', ' ']).to_string());
        }
    };
    if let Err(e) = add_shared_templates(&mut tera) {
        return broken(meta, describe_error(&e));
    }
    if let Some(missing) = REQUIRED_TEMPLATES
        .iter()
        .find(|name| !tera.get_template_names().any(|t| t == **name))
    {
        return broken(meta, format!("{missing} is missing."));
    }

    LoadedTheme {
        info: ThemeInfo {
            id: id.to_string(),
            meta,
            error: None,
        },
        tera: Some(tera),
        changed,
        boxes: boxes::read(dir),
    }
}

/// A template error with its causes ("Failed to parse 'x': expected ...").
fn describe_error(error: &tera::Error) -> String {
    let mut text = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

// ---- Previewing a theme ----
//
/// Render the first template of the active theme that exists among `candidates`
/// (paths inside the theme folder, e.g. `templates/page.html`).
///
/// Adds to the context: `asset_version` (the theme's version, for
/// cache-busting asset URLs), `theme_url` (where the theme's files are served,
/// e.g. `/theme-assets/default`) and `theme_options`. Sends the theme's
/// Content Security Policy.
///
/// In debug builds the active theme is read again when its files change, so
/// theme edits show up without restarting.
pub async fn render(
    state: &AppState,
    candidates: &[&str],
    mut context: tera::Context,
    status: StatusCode,
) -> Response {
    let site = crate::db::settings::load(&state.pool).await;
    let chosen = site.active_theme.clone();

    if cfg!(debug_assertions)
        && let Ok(mut themes) = state.themes.write()
    {
        themes.reload_if_changed(&chosen);
    }

    let Ok(themes) = state.themes.read() else {
        return theme_error(site.language, "themes unavailable");
    };
    let Some(theme) = themes.pick(&chosen) else {
        return theme_error(site.language, "no working theme is installed");
    };
    let has_template = |name: &str| theme.tera.get_template_names().any(|t| t == name);
    let Some(template) = candidates.iter().find(|name| has_template(name)) else {
        return if status == StatusCode::NOT_FOUND {
            let page = crate::handlers::plain_page(
                site.language,
                "Page not found",
                "The page you are looking for doesn't exist or has moved.",
                Some(("/", "Go to the home page")),
            );
            (status, page).into_response()
        } else {
            let detail = format!("theme '{}' is missing {candidates:?}", theme.id);
            theme_error(site.language, &detail)
        };
    };

    context.insert("asset_version", &theme.meta.version);
    context.insert(
        "scheme_script",
        &format!("<script>{SCHEME_SCRIPT}</script>"),
    );
    context.insert("theme_url", &format!("/theme-assets/{}", theme.id));
    context.insert(
        "theme_options",
        &options::for_templates(theme.id, &theme.meta.options, &site.theme_options),
    );
    let html = match theme.tera.render(template, &context) {
        Ok(html) => html,
        Err(err) => {
            let detail = format!("{}/{template}: {}", theme.id, describe_error(&err));
            return theme_error(site.language, &detail);
        }
    };

    let mut response = (status, Html(html)).into_response();
    let headers = response.headers_mut();
    if let Ok(policy) = HeaderValue::from_str(&content_security_policy(Some(theme.meta))) {
        headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    }
    response
}

/// The theme couldn't draw the page: log why, and tell the visitor plainly.
fn theme_error(lang: crate::i18n::Lang, detail: &str) -> Response {
    tracing::error!("Theme rendering error: {detail}");
    let page = crate::handlers::plain_page(
        lang,
        "This page can't be shown right now",
        "The site's theme has a problem. If this is your site, open Themes in the admin panel to see what's wrong, or switch to another theme.",
        Some(("/admin/themes", "Open Themes")),
    );
    (StatusCode::INTERNAL_SERVER_ERROR, page).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A site made inside `themes/` by mistake holds a database and a
    /// secret key: none of it may be built into Bloogla or installed.
    #[test]
    fn a_site_folder_inside_themes_is_never_built_in() {
        for path in BundledThemes::iter() {
            assert!(
                !["data/", "uploads/", "themes/"]
                    .iter()
                    .any(|p| path.starts_with(p)),
                "{path}"
            );
        }
        assert!(BundledThemes::get("_shared/templates/comments.html").is_some());
    }

    /// A theme's own copy of a shared template wins over the shared one.
    #[test]
    fn a_themes_own_template_wins_over_the_shared_one() {
        let mut tera = Tera::default();
        tera.add_raw_template("templates/pagination.html", "mine")
            .unwrap();
        add_shared_templates(&mut tera).unwrap();
        let context = tera::Context::new();
        assert_eq!(
            tera.render("templates/pagination.html", &context).unwrap(),
            "mine"
        );
        assert!(
            tera.get_template_names()
                .any(|t| t == "templates/comments.html")
        );
    }

    #[test]
    fn themes_can_add_policy_sources_but_not_break_the_header() {
        let mut meta: ThemeMeta = toml::from_str(
            r#"
            name = "T"
            version = "1"
            author = "A"
            description = "D"
            [csp]
            font-src = ["https://fonts.gstatic.com", "x; script-src *"]
            worker-src = ["'self'"]
            "#,
        )
        .unwrap();
        let policy = content_security_policy(Some(&meta));
        assert!(policy.contains("font-src 'self' https://fonts.gstatic.com;"));
        assert!(policy.contains("worker-src 'self'"));
        assert!(!policy.contains("script-src *"));
        meta.csp.clear();
        // Scripts: the site's own files, and the light/dark snippet only.
        assert!(content_security_policy(Some(&meta)).starts_with(
            "default-src 'self'; script-src 'self' 'sha256-lbOXuy1Yz2mnOWYsI1TVNyJ2l81Abj/75ql8edOQuYY=';"
        ));
    }

    /// The hash was worked out independently (Python's hashlib and base64),
    /// so a typo in the snippet or the encoding can't slip through.
    #[test]
    fn the_light_dark_snippet_is_allowed_by_its_hash() {
        assert_eq!(
            scheme_script_hash(),
            "'sha256-lbOXuy1Yz2mnOWYsI1TVNyJ2l81Abj/75ql8edOQuYY='"
        );
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn bundled_themes_load() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let id = entry.file_name().to_string_lossy().to_string();
            // Only the bundled themes, not the shared parts (or anything else).
            if id == SHARED || !is_bundled(&id) {
                continue;
            }
            if let Some(error) = load_theme(&id, &entry.path()).info.error {
                panic!("theme {id} doesn't load: {error}");
            }
        }
    }
}
