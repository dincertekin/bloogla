//! Data types shared across Bloogla: posts, tags, categories, media, people.

use serde::{Deserialize, Serialize};

use crate::i18n::Lang;

#[derive(Debug, Clone, Default, sqlx::FromRow, Serialize)]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub slug: String,
    pub content: String,
    /// What it's about, in the writer's words ("" when they wrote nothing).
    pub summary: String,
    pub cover_image: Option<String>,
    /// What the cover shows, from its description in Media.
    pub cover_alt: String,
    /// Size of the cover image in pixels, when it's in the media library.
    pub cover_width: Option<i64>,
    pub cover_height: Option<i64>,
    /// A smaller copy of the cover (800px wide), when there is one.
    pub cover_small: Option<String>,
    /// The smallest copy of the cover (400px wide), for cards on phones.
    pub cover_thumb: Option<String>,
    pub views: i64,
    pub created_at: String,
    pub status: String,
    pub published_at: String,
    /// When its writer last marked it as updated, if they did.
    pub updated_at: Option<String>,
    pub is_page: bool,
    pub author_id: Option<i64>,
    /// Display name of the author, when they've set one.
    pub author_name: Option<String>,
    /// The author's name in their page's address (themes get `author_url`).
    #[serde(skip)]
    pub author_slug: Option<String>,
    /// How many times it was saved, to notice when someone else saved it
    /// while it was open in the editor. Not given to themes.
    #[serde(skip)]
    pub version: i64,
    /// When it was moved to the trash (`None` when it isn't there). Not
    /// given to themes: they never see trashed posts.
    #[serde(skip)]
    pub trashed_at: Option<String>,
    /// The day it was updated, ready to show, filled in for themes.
    #[sqlx(skip)]
    pub updated_on: Option<String>,
    #[sqlx(skip)]
    pub reading_time: u32,
    #[sqlx(skip)]
    pub tags: Vec<Tag>,
    #[sqlx(skip)]
    pub categories: Vec<Category>,
    /// Public address (`/post/slug`, or `/slug` for a page), filled in for themes.
    #[sqlx(skip)]
    pub url: String,
    /// The author's page (`/author/name`), filled in for themes.
    #[sqlx(skip)]
    pub author_url: Option<String>,
}

impl Post {
    /// What lists, search results and emails say about it: the writer's own
    /// summary, or the beginning of the text.
    pub fn summary_or_excerpt(&self, max_chars: usize) -> String {
        if self.summary.is_empty() {
            crate::content::markdown::excerpt(&self.content, max_chars)
        } else {
            self.summary.clone()
        }
    }
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct Tag {
    pub id: i64,
    pub name: String,
    pub slug: String,
}

/// One of the site's sections (Admin → Categories).
#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct Category {
    pub id: i64,
    pub name: String,
    pub slug: String,
    /// What it's about, in a sentence or two ("" when nobody wrote one).
    pub description: String,
}

/// Someone who writes, as their page (`/author/name`) shows them.
#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct Author {
    #[serde(skip)]
    pub id: i64,
    pub name: String,
    #[serde(skip)]
    pub slug: String,
    /// A few words about them, and their photo ("" when not set).
    pub bio: String,
    pub photo: String,
}

/// What a signed-in person may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Everything, including settings and users.
    Admin,
    /// All posts, pages, media, tags and categories.
    Editor,
    /// Their own posts.
    Author,
}

impl Role {
    pub const ALL: [Role; 3] = [Role::Admin, Role::Editor, Role::Author];

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "admin" => Some(Role::Admin),
            "editor" => Some(Role::Editor),
            "author" => Some(Role::Author),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::Editor => "editor",
            Role::Author => "author",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Role::Admin => "Admin",
            Role::Editor => "Editor",
            Role::Author => "Author",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Role::Admin => "Everything, including settings and people",
            Role::Editor => "All posts, pages, media and tags",
            Role::Author => "Writes and publishes their own posts",
        }
    }
}

/// Session key holding the signed-in user's id.
pub const SESSION_USER_ID: &str = "user_id";

/// Session key holding the account's `session_version` at sign-in. When the
/// account's number goes up (password changed), older sessions stop working.
pub const SESSION_VERSION: &str = "session_version";

/// The signed-in person, loaded on every admin request.
#[derive(Debug, Clone)]
pub struct CurrentUser {
    pub id: i64,
    pub name: String,
    pub email: String,
    pub role: Role,
    /// Admin panel language (their own choice, or the site's).
    pub lang: Lang,
    /// See [`SESSION_VERSION`].
    pub session_version: i64,
    /// Light or dark admin panel (the switch at the bottom of the sidebar).
    pub color_scheme: ColorScheme,
    /// Numbers next to menu items. Filled in for page loads only.
    pub badges: Badges,
}

/// Light or dark, for one person's admin panel.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum ColorScheme {
    /// Whatever their device uses.
    #[default]
    Device,
    Light,
    Dark,
}

impl ColorScheme {
    /// As stored in `users.color_scheme`.
    pub fn as_str(self) -> &'static str {
        match self {
            ColorScheme::Device => "",
            ColorScheme::Light => "light",
            ColorScheme::Dark => "dark",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "" | "device" => Some(ColorScheme::Device),
            "light" => Some(ColorScheme::Light),
            "dark" => Some(ColorScheme::Dark),
            _ => None,
        }
    }
}

/// Small numbers next to menu items, like WordPress's bubbles, telling
/// someone there's something new to look at.
#[derive(Debug, Clone, Default)]
pub struct Badges {
    /// Comments waiting for approval (shown to admins and editors).
    pub pending_comments: i64,
    /// Contact form messages not read yet (shown to admins and editors).
    pub new_messages: i64,
    /// A newer Bloogla version is out (shown to admins).
    pub update_available: bool,
}

impl Badges {
    /// What `user` should see right now.
    pub async fn load(state: &crate::app::state::AppState, user: &CurrentUser) -> Self {
        let pending_comments = if user.can_edit_all() {
            crate::db::comments::count_pending(&state.pool).await
        } else {
            0
        };
        let new_messages = if user.can_edit_all() {
            crate::db::messages::count_unread(&state.pool).await
        } else {
            0
        };
        Self {
            pending_comments,
            new_messages,
            update_available: user.is_admin()
                && crate::services::updates::available(&state.newer_release).is_some(),
        }
    }

    /// The numbers as shown: big numbers stop at "99+".
    pub fn comments_label(&self) -> String {
        short_count(self.pending_comments)
    }

    pub fn messages_label(&self) -> String {
        short_count(self.new_messages)
    }
}

fn short_count(n: i64) -> String {
    if n > 99 {
        "99+".to_string()
    } else {
        n.to_string()
    }
}

impl CurrentUser {
    /// Translate interface text into this person's language.
    pub fn t(&self, key: &'static str) -> &'static str {
        self.lang.t(key)
    }

    /// "1 post" / "3 posts" in this person's language. Takes a number or a
    /// reference to one (templates pass both).
    pub fn count(
        &self,
        n: impl std::borrow::Borrow<i64>,
        one: &'static str,
        many: &'static str,
    ) -> String {
        self.lang.count(*n.borrow(), one, many)
    }

    /// Translate with one `{placeholder}` filled in.
    pub fn tv(&self, key: &'static str, value: impl std::fmt::Display) -> String {
        self.lang.tv(key, value)
    }

    /// Translate with three `{placeholders}` filled in, in order.
    pub fn tv3(
        &self,
        key: &'static str,
        a: impl std::fmt::Display,
        b: impl std::fmt::Display,
        c: impl std::fmt::Display,
    ) -> String {
        self.lang.tv3(key, a, b, c)
    }

    /// An inline link with translated text, for filling into sentences.
    pub fn link(&self, href: &str, text: &'static str) -> String {
        format!(
            r#"<a href="{href}" style="color: inherit">{}</a>"#,
            self.t(text)
        )
    }

    /// Translate with two `{placeholders}` filled in, in order.
    pub fn tv2(
        &self,
        key: &'static str,
        a: impl std::fmt::Display,
        b: impl std::fmt::Display,
    ) -> String {
        self.lang.tv2(key, a, b)
    }

    pub fn is_admin(&self) -> bool {
        self.role == Role::Admin
    }

    /// Admins and editors manage everyone's content.
    pub fn can_edit_all(&self) -> bool {
        matches!(self.role, Role::Admin | Role::Editor)
    }

    /// Whether this person may change a post written by `author_id`.
    pub fn can_edit(&self, author_id: Option<i64>, is_page: bool) -> bool {
        self.can_edit_all() || (!is_page && author_id == Some(self.id))
    }

    /// Name to show; falls back to the part of the email before `@`.
    pub fn display_name(&self) -> &str {
        if self.name.is_empty() {
            self.email.split('@').next().unwrap_or(&self.email)
        } else {
            &self.name
        }
    }
}

/// Submitted by the post and page editor.
#[derive(Deserialize)]
pub struct PostForm {
    pub title: String,
    /// Custom URL slug; generated from the title when empty.
    pub slug: Option<String>,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub summary: String,
    pub cover_image: Option<String>,
    /// `draft`, `published` or `scheduled`.
    pub status: Option<String>,
    /// UTC date and time, e.g. `2026-10-01T12:00`.
    pub published_at: Option<String>,
    #[serde(default)]
    pub tag_ids: Vec<i64>,
    /// Names of tags typed in the editor; created when they don't exist yet.
    #[serde(default)]
    pub new_tags: Vec<String>,
    #[serde(default)]
    pub category_ids: Vec<i64>,
    /// The post's `version` when the editor was opened.
    pub version: Option<i64>,
    /// "Email this post to subscribers", ticked. Only read when
    /// `email_choice` says the editor showed the box.
    pub email_subscribers: Option<String>,
    pub email_choice: Option<String>,
    /// Who wrote it, when an admin or editor chose (see `posts::update`).
    pub author_id: Option<i64>,
    /// "Mark as updated" and "Remove the updated date", ticked.
    pub mark_updated: Option<String>,
    pub remove_updated: Option<String>,
    /// "Pin to the top", ticked. Only read when `pin_choice` says the
    /// editor showed the box.
    pub pinned: Option<String>,
    pub pin_choice: Option<String>,
}

impl PostForm {
    /// The submitted values as a `Post`, with status and date normalized.
    /// The publish date was typed in the site's time zone `tz`.
    pub fn to_post(
        &self,
        id: i64,
        is_page: bool,
        author_id: Option<i64>,
        slug: String,
        tz: chrono_tz::Tz,
    ) -> Post {
        let published_at =
            crate::content::text::normalize_datetime(self.published_at.as_deref(), tz);
        let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
        // Anything but a draft is published; a date to come makes it wait.
        let status = if self.status.as_deref().map(str::trim) == Some("draft") {
            "draft"
        } else if published_at > now {
            "scheduled"
        } else {
            "published"
        };
        Post {
            id,
            title: self.title.clone(),
            slug,
            content: self.content.clone(),
            summary: crate::content::text::normalize_summary(&self.summary),
            cover_image: self.cover_image.clone().filter(|c| !c.trim().is_empty()),
            status: status.to_string(),
            published_at,
            is_page,
            author_id,
            version: self.version.unwrap_or(0),
            ..Post::default()
        }
    }
}

/// A navigation menu link, configured in Settings.
#[derive(Debug, Clone, Serialize)]
pub struct MenuItem {
    pub label: String,
    pub url: String,
}

/// Page navigation for paginated listings.
#[derive(Debug, Clone, Serialize)]
pub struct Pagination {
    pub current: i64,
    pub total_pages: i64,
    pub prev_url: Option<String>,
    pub next_url: Option<String>,
}

/// An uploaded image in the media library.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Media {
    pub id: i64,
    pub filename: String,
    /// The 800px-wide copy, for wide photos.
    pub small_filename: Option<String>,
    /// The 400px-wide copy, for cards and thumbnails.
    pub thumb_filename: Option<String>,
    pub original_name: String,
    /// What the picture shows, for people who can't see it.
    pub alt_text: String,
    pub size_bytes: i64,
    pub width: Option<i64>,
    pub height: Option<i64>,
}
