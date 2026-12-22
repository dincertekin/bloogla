//! Site settings, edited in Admin → Settings and stored in the `settings` table.
//!
//! Every setting and its default value is listed in [`Settings`]. Pages read
//! settings on every request, so they are loaded once, kept in memory, and
//! reloaded after one is saved.
//!
//! To add a setting: add a field to [`Settings`], read it in
//! [`Settings::from_rows`], and save it from the settings page.

use crate::app::models::MenuItem;
use crate::i18n::Lang;

use sqlx::SqlitePool;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

/// How comments work on this site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentMode {
    Off,
    /// Every comment waits for approval.
    Moderated,
    /// Comments appear right away (unless they look like spam).
    Open,
}

impl CommentMode {
    pub fn parse(value: &str) -> Self {
        match value {
            "off" => CommentMode::Off,
            "open" => CommentMode::Open,
            _ => CommentMode::Moderated,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            CommentMode::Off => "off",
            CommentMode::Moderated => "moderated",
            CommentMode::Open => "open",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Settings {
    // Site
    pub blog_name: String,
    pub blog_description: String,
    /// Who publishes the site, for search engines.
    pub publisher_name: String,
    /// `Person` or `Organization`.
    pub publisher_type: String,
    /// Favicon URL, usually from the media library.
    pub site_icon: String,
    /// Code added to every public page, like a search engine's verification
    /// tag. Checked by `content::seo::check_head_code` when saved and shown.
    pub head_code: String,
    /// Whether `head_code` may load from other sites and run scripts
    /// (analytics, ads). Off until the owner turns it on.
    pub allow_outside_code: bool,
    /// The site's `/ads.txt`, which ad networks ask for ('' = none).
    pub ads_txt: String,
    /// The site publishes news: posts are marked as news articles and
    /// `/news-sitemap.xml` lists the latest for Google News.
    pub news_site: bool,
    /// Language of the public site and emails.
    pub language: Lang,
    /// The site's time zone: dates are shown and entered in it. They're
    /// always stored in UTC.
    pub timezone: chrono_tz::Tz,
    /// Folder name of the theme in use, e.g. `default`.
    pub active_theme: String,
    /// The Dashboard's "Get your site ready" list was dismissed.
    pub checklist_hidden: bool,

    // Reading
    /// The page shown at `/` instead of the latest posts (its id), which
    /// then move to `/blog`. `None`: the latest posts.
    pub home_page: Option<i64>,
    /// The post kept first in the list of posts (a box in the editor).
    pub pinned_post: Option<i64>,
    pub posts_per_page: i64,
    /// One `Label | URL` per line.
    pub nav_menu: String,
    pub show_views: bool,
    pub comments: CommentMode,

    // Email
    pub smtp_host: String,
    pub smtp_port: u16,
    /// `starttls`, `tls` or `none`.
    pub smtp_security: String,
    pub smtp_username: String,
    pub smtp_password: String,
    /// Sender address.
    pub smtp_from: String,
    pub notify_comments: bool,
    /// Readers may subscribe to new posts by email (Settings → Subscribers).
    /// Off at first; needs email.
    pub subscriptions_on: bool,

    // Backup (Settings → Backup)
    /// Save a copy of the database in `data/backups/` every day.
    pub auto_backup: bool,
    /// Copy a backup of the whole site to S3-compatible storage every day
    /// (`services/storage.rs`). Off at first.
    pub storage_on: bool,
    pub storage_endpoint: String,
    pub storage_region: String,
    pub storage_bucket: String,
    pub storage_access_key: String,
    pub storage_secret_key: String,
    /// When the last copy arrived (UTC), and why the last one failed (English,
    /// translated when shown; empty when it worked).
    pub storage_last_copied: String,
    pub storage_last_problem: String,

    // Updates (Settings → Updates)
    /// Check GitHub for a new version once a day.
    pub update_check_daily: bool,
    /// Install what the daily check finds.
    pub update_install_auto: bool,
    /// When updates were last checked (`YYYY-MM-DD HH:MM:SS`, UTC), or empty.
    pub update_last_checked: String,

    /// Theme options (`theme.<theme>.<name>` → value), see
    /// `services/themes/options.rs`.
    pub theme_options: HashMap<String, String>,
}

impl Settings {
    /// Build settings from stored `key → value` rows, using defaults for missing keys.
    fn from_rows(rows: &HashMap<String, String>) -> Self {
        let text = |key: &str, default: &str| {
            rows.get(key)
                .map_or(default, String::as_str)
                .trim()
                .to_string()
        };
        let flag = |key: &str, default: bool| rows.get(key).map_or(default, |v| v == "true");

        Self {
            blog_name: text("blog_name", "Bloogla"),
            blog_description: text("blog_description", ""),
            publisher_name: text("publisher_name", ""),
            publisher_type: text("publisher_type", "Person"),
            site_icon: text("site_icon", ""),
            head_code: text("head_code", ""),
            allow_outside_code: flag("allow_outside_code", false),
            ads_txt: text("ads_txt", ""),
            news_site: flag("news_site", false),
            language: Lang::parse(&text("language", "en")).unwrap_or_default(),
            timezone: text("timezone", "UTC").parse().unwrap_or(chrono_tz::UTC),
            active_theme: text("active_theme", "default"),
            checklist_hidden: flag("checklist_hidden", false),

            home_page: text("home_page", "").parse().ok().filter(|id| *id > 0),
            pinned_post: text("pinned_post", "").parse().ok(),
            posts_per_page: text("posts_per_page", "10")
                .parse()
                .unwrap_or(10)
                .clamp(1, 100),
            nav_menu: text("nav_menu", ""),
            show_views: flag("show_views", false),
            comments: CommentMode::parse(&text("comments", "moderated")),

            smtp_host: text("smtp_host", ""),
            smtp_port: text("smtp_port", "587").parse().unwrap_or(587),
            smtp_security: text("smtp_security", "starttls"),
            smtp_username: text("smtp_username", ""),
            // Stored encrypted; if it can't be read (moved without data/secret.key),
            // it's treated as not set and has to be entered again.
            smtp_password: rows
                .get("smtp_password")
                .and_then(|stored| crate::app::secrets::decrypt(stored))
                .unwrap_or_default(),
            smtp_from: text("smtp_from", ""),
            notify_comments: flag("notify_comments", true),
            subscriptions_on: flag("subscriptions_on", false),

            auto_backup: flag("auto_backup", true),
            storage_on: flag("storage_on", false),
            storage_endpoint: text("storage_endpoint", ""),
            storage_region: text("storage_region", ""),
            storage_bucket: text("storage_bucket", ""),
            storage_access_key: text("storage_access_key", ""),
            // Encrypted like the mail password.
            storage_secret_key: rows
                .get("storage_secret_key")
                .and_then(|stored| crate::app::secrets::decrypt(stored))
                .unwrap_or_default(),
            storage_last_copied: text("storage_last_copied", ""),
            storage_last_problem: text("storage_last_problem", ""),

            update_check_daily: flag("update_check_daily", false),
            update_install_auto: flag("update_install_auto", false),
            update_last_checked: text("update_last_checked", ""),

            theme_options: rows
                .iter()
                .filter(|(key, _)| key.starts_with("theme."))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        }
    }

    /// Navigation menu links.
    pub fn menu(&self) -> Vec<MenuItem> {
        parse_menu(&self.nav_menu)
    }

    /// Publisher name for search engines; falls back to the site name and is
    /// never an email address.
    pub fn publisher(&self) -> &str {
        if self.publisher_name.is_empty() || self.publisher_name.contains('@') {
            &self.blog_name
        } else {
            &self.publisher_name
        }
    }
}

static CACHE: RwLock<Option<Arc<Settings>>> = RwLock::new(None);

/// The site's language, if settings are in memory (for the terminal window,
/// which can't wait for the database).
pub fn cached_language() -> Option<Lang> {
    CACHE
        .read()
        .ok()?
        .as_ref()
        .map(|settings| settings.language)
}

/// Current settings (from memory after the first call).
pub async fn load(pool: &SqlitePool) -> Arc<Settings> {
    if let Some(settings) = CACHE.read().ok().and_then(|cache| cache.clone()) {
        return settings;
    }

    match sqlx::query_as::<_, (String, String)>("SELECT key, value FROM settings")
        .fetch_all(pool)
        .await
    {
        Ok(rows) => {
            let settings = Arc::new(Settings::from_rows(&rows.into_iter().collect()));
            if let Ok(mut cache) = CACHE.write() {
                *cache = Some(settings.clone());
            }
            settings
        }
        Err(e) => {
            // Not cached, so the next request tries the database again.
            tracing::error!("Database error loading settings: {e}");
            Arc::new(Settings::from_rows(&HashMap::new()))
        }
    }
}

/// Whether the database answers. Reads the table itself, not the copy in
/// memory (for `/health`).
pub async fn is_readable(pool: &SqlitePool) -> bool {
    sqlx::query("SELECT key FROM settings LIMIT 1")
        .fetch_optional(pool)
        .await
        .is_ok()
}

/// Settings stored encrypted (see `app/secrets.rs`).
const SECRET_KEYS: &[&str] = &["smtp_password", "storage_secret_key"];

/// Save several settings at once (all or nothing), then refresh the cache.
pub async fn save(pool: &SqlitePool, values: &[(&str, String)]) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    for (key, value) in values {
        let value = if SECRET_KEYS.contains(key) {
            crate::app::secrets::encrypt(value)
        } else {
            value.clone()
        };
        sqlx::query(
            "INSERT INTO settings (key, value) VALUES (?, ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(key)
        .bind(value)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    invalidate();
    Ok(())
}

/// Drop cached settings so the next read sees the database.
pub fn invalidate() {
    if let Ok(mut cache) = CACHE.write() {
        *cache = None;
    }
}

/// Parse the navigation menu setting: one `Label | URL` per line.
/// Lines with unsafe URLs (e.g. `javascript:`) are left out.
pub fn parse_menu(raw: &str) -> Vec<MenuItem> {
    raw.lines()
        .filter_map(|line| {
            let (label, url) = line.split_once('|')?;
            let (label, url) = (label.trim(), url.trim());
            let safe_url =
                url.starts_with('/') || url.starts_with("https://") || url.starts_with("http://");
            (!label.is_empty() && safe_url).then(|| MenuItem {
                label: label.to_string(),
                url: url.to_string(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_rejects_unsafe_urls() {
        let menu = parse_menu("About | /about\nBad | javascript:alert(1)\nGH | https://github.com");
        let urls: Vec<_> = menu.iter().map(|m| m.url.as_str()).collect();
        assert_eq!(urls, ["/about", "https://github.com"]);
    }

    #[test]
    fn missing_or_invalid_values_use_defaults() {
        let rows: HashMap<String, String> = [
            ("posts_per_page", "5000"),
            ("comments", "nonsense"),
            ("smtp_port", "x"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let settings = Settings::from_rows(&rows);
        assert_eq!(settings.blog_name, "Bloogla");
        assert_eq!(settings.posts_per_page, 100);
        assert_eq!(settings.comments, CommentMode::Moderated);
        assert_eq!(settings.smtp_port, 587);
    }
}
