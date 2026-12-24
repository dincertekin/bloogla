//! Admin screens for posts and pages: list, editor, preview and delete.
//! Saving itself happens in `db/posts.rs`.

use super::{forbidden, StatusFilter};
use crate::app::models::{Category, CurrentUser, Post, PostForm, Tag};
use crate::app::state::AppState;
use crate::content::text::{display_date, display_datetime, escape_html, to_datetime_local};
use crate::db::posts::{self, SaveError};
use crate::db::{categories, settings, tags};
use crate::i18n::Lang;
use crate::server::routes::post_path;

use askama::Template;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum_extra::extract::Form;
use serde::Deserialize;
use std::collections::HashSet;

/// One row of the post or page list.
pub struct PostRow {
    pub post: Post,
    pub date: String,
    /// Public URL path when the item is visible to visitors.
    pub public_path: Option<String>,
    /// In the trash: how many days ago it was moved there.
    pub days_in_trash: Option<i64>,
    /// The page shown at the site's address (Settings → Reading).
    pub is_home_page: bool,
    /// Kept first in the list of posts.
    pub is_pinned: bool,
}

impl PostRow {
    /// Days since it went to the trash (0 when it isn't there).
    pub fn trash_days(&self) -> i64 {
        self.days_in_trash.unwrap_or(0)
    }
}

/// Admin post or page list.
#[derive(Template)]
#[template(path = "posts.html")]
pub struct PostsTemplate {
    pub blog_name: String,
    pub me: CurrentUser,
    pub is_page: bool,
    pub admin_path: &'static str,
    pub rows: Vec<PostRow>,
    pub filters: Vec<StatusFilter>,
    pub active_filter: String,
    /// Showing the trash (`?status=trash`).
    pub in_trash: bool,
    /// How many items are in the trash (for "Empty trash").
    pub trash_count: i64,
    /// Days before trashed posts are deleted by themselves.
    pub trash_days: i64,
}

/// Full-page editor for posts and pages (`post.id == 0` when new).
#[derive(Template)]
#[template(path = "post_editor.html")]
pub struct PostEditorTemplate {
    pub blog_name: String,
    /// The site's time zone, e.g. `Europe/Istanbul` (dates are typed in it).
    pub timezone: String,
    pub me: CurrentUser,
    pub base_url: String,
    pub admin_path: &'static str,
    pub public_path: Option<String>,
    pub post: Post,
    pub published_at_input: String,
    pub tag_checkboxes: Vec<(Tag, bool)>,
    /// Every category, ticked when the post is in it. Empty hides the list.
    pub category_checkboxes: Vec<(Category, bool)>,
    pub revisions: Vec<RevisionRow>,
    /// The private link to read it before it's published, while shared.
    pub share_link: Option<String>,
    pub error: Option<String>,
    pub saved: bool,
    /// Pictures in the post without a description, for a gentle reminder.
    pub pictures_without_description: i64,
    /// "Email this post to subscribers": `Some(ticked)` while it can still
    /// be sent (subscriptions on, a post that isn't public or sent yet).
    pub email_subscribers: Option<bool>,
    /// The people to choose the author from: `(id, name)`. Empty when
    /// there's nobody else, or this person can't change it.
    pub authors: Vec<(i64, String)>,
    /// "Pin to the top": `Some(ticked)` for people who may change it.
    pub pinned: Option<bool>,
    /// It's on the site, so it can be marked as updated.
    pub can_mark_updated: bool,
    /// The day it was last marked, ready to show.
    pub updated_on: Option<String>,
    /// The cover is in Media without a description.
    pub cover_needs_description: bool,
    /// A contact form's usual heading and button text, in the site's
    /// language (what visitors see unless the writer changes them).
    pub contact_heading: &'static str,
    pub contact_button: &'static str,
    /// The theme's boxes for the visual editor, as JSON (see `theme_boxes`).
    pub theme_boxes: String,
}

/// An earlier saved version listed in the editor.
pub struct RevisionRow {
    pub id: i64,
    pub label: String,
}

/// Whether an admin screen works with blog posts or standalone pages.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Post,
    Page,
}

impl Kind {
    fn is_page(self) -> bool {
        self == Kind::Page
    }

    fn of(post: &Post) -> Self {
        if post.is_page {
            Kind::Page
        } else {
            Kind::Post
        }
    }

    /// Admin URL prefix, e.g. `/admin/posts`.
    pub fn admin_path(self) -> &'static str {
        match self {
            Kind::Post => "/admin/posts",
            Kind::Page => "/admin/pages",
        }
    }
}

#[derive(Deserialize)]
pub struct ListQuery {
    status: Option<String>,
}

#[derive(Deserialize)]
pub struct EditQuery {
    saved: Option<String>,
}

#[derive(Deserialize)]
pub struct PreviewForm {
    content: String,
}

pub async fn list_posts(
    state: State<AppState>,
    me: Extension<CurrentUser>,
    query: Query<ListQuery>,
) -> Response {
    list(state, me, query, Kind::Post).await
}

pub async fn list_pages(
    state: State<AppState>,
    me: Extension<CurrentUser>,
    query: Query<ListQuery>,
) -> Response {
    list(state, me, query, Kind::Page).await
}

/// GET /admin/posts, /admin/pages -> List with status filters.
/// Authors only see their own posts.
async fn list(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Query(query): Query<ListQuery>,
    kind: Kind,
) -> Response {
    let mut posts = posts::for_admin_list(&state.pool, &me, kind.is_page()).await;

    // The trash is a list of its own; every other list leaves it out.
    let trashed: Vec<Post>;
    (trashed, posts) = posts.into_iter().partition(|p| p.trashed_at.is_some());
    let active = query.status.unwrap_or_default();
    let in_trash = active == "trash";

    let count = |status: &str| posts.iter().filter(|p| p.status == status).count();
    let mut filters = vec![
        StatusFilter::new("", "All", posts.len()),
        StatusFilter::new("published", "Published", count("published")),
        StatusFilter::new("scheduled", "Scheduled", count("scheduled")),
        StatusFilter::new("draft", "Drafts", count("draft")),
    ];
    // The Trash tab shows only when something is in it (or it's open).
    if !trashed.is_empty() || in_trash {
        filters.push(StatusFilter::new("trash", "Trash", trashed.len()));
    }
    let trash_count = trashed.len() as i64;

    if in_trash {
        posts = trashed;
    } else if !active.is_empty() {
        posts.retain(|p| p.status == active);
    }

    let ids: Vec<i64> = posts.iter().map(|p| p.id).collect();
    let mut tag_map = tags::for_posts(&state.pool, &ids).await;
    let site = settings::load(&state.pool).await;
    let tz = site.timezone;

    let rows = posts
        .into_iter()
        .map(|mut post| {
            post.tags = tag_map.remove(&post.id).unwrap_or_default();
            let is_home_page = post.is_page && site.home_page == Some(post.id);
            let public_path = if is_home_page {
                "/".to_string()
            } else {
                post_path(&post.slug, post.is_page)
            };
            PostRow {
                date: display_date(me.lang, tz, &post.published_at),
                public_path: posts::is_live(&post).then_some(public_path),
                days_in_trash: post.trashed_at.as_deref().map(days_ago),
                is_home_page: is_home_page && post.trashed_at.is_none(),
                is_pinned: site.pinned_post == Some(post.id) && post.trashed_at.is_none(),
                post,
            }
        })
        .collect();

    PostsTemplate {
        blog_name: site.blog_name.clone(),
        me,
        is_page: kind.is_page(),
        admin_path: kind.admin_path(),
        rows,
        filters,
        active_filter: active,
        in_trash,
        trash_count,
        trash_days: posts::TRASH_DAYS,
    }
    .into_response()
}

/// Whole days since a stored date (`2026-10-16 09:30:00`).
fn days_ago(date: &str) -> i64 {
    chrono::NaiveDateTime::parse_from_str(date, "%Y-%m-%d %H:%M:%S")
        .map(|then| (chrono::Utc::now().naive_utc() - then).num_days().max(0))
        .unwrap_or(0)
}

pub async fn new_post(state: State<AppState>, me: Extension<CurrentUser>) -> Response {
    new_page_for(state, me, Kind::Post).await
}

pub async fn new_page(state: State<AppState>, me: Extension<CurrentUser>) -> Response {
    new_page_for(state, me, Kind::Page).await
}

/// GET /admin/posts/new, /admin/pages/new -> Empty editor.
async fn new_page_for(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    kind: Kind,
) -> Response {
    let post = Post {
        status: "draft".to_string(),
        is_page: kind.is_page(),
        author_id: Some(me.id),
        author_name: Some(me.display_name().to_string()),
        ..Post::default()
    };
    editor(&state, me, post, &Ticked::default(), None, false).await
}

/// What the editor's date field starts with. Empty for a draft dated in the
/// past (the day it was first saved): publishing it then uses the current
/// time, so it shows up as new, like publishing from the list.
fn date_to_edit(post: &Post, tz: chrono_tz::Tz) -> String {
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    if post.status == "draft" && post.published_at.replace('T', " ") <= now {
        return String::new();
    }
    to_datetime_local(tz, &post.published_at)
}

/// The tags and categories ticked in the editor, by id.
#[derive(Default)]
struct Ticked {
    tags: HashSet<i64>,
    categories: HashSet<i64>,
}

/// Render the editor for `post` with the `ticked` tags and categories checked.
async fn editor(
    state: &AppState,
    me: CurrentUser,
    post: Post,
    ticked: &Ticked,
    error: Option<String>,
    saved: bool,
) -> Response {
    let site = settings::load(&state.pool).await;
    let tag_checkboxes = tags::all(&state.pool)
        .await
        .into_iter()
        .map(|t| {
            let checked = ticked.tags.contains(&t.id);
            (t, checked)
        })
        .collect();
    let category_checkboxes = categories::all(&state.pool)
        .await
        .into_iter()
        .map(|c| {
            let checked = ticked.categories.contains(&c.id);
            (c, checked)
        })
        .collect();

    let kind = Kind::of(&post);
    let revisions: Vec<(i64, String)> = if post.id == 0 {
        Vec::new()
    } else {
        posts::revisions(&state.pool, post.id).await
    };
    let revisions = revisions
        .into_iter()
        .map(|(id, saved_at)| RevisionRow {
            id,
            label: display_datetime(me.lang, site.timezone, &saved_at),
        })
        .collect();
    let email_subscribers = if site.subscriptions_on && !post.is_page {
        if post.id == 0 {
            // New posts go to subscribers unless the box is unticked.
            Some(true)
        } else {
            let (ticked, sent) = posts::email_state(&state.pool, post.id).await;
            (!sent && !posts::is_live(&post)).then_some(ticked)
        }
    } else {
        None
    };
    let authors = if me.can_edit_all() && !post.is_page {
        crate::db::users::people(&state.pool).await
    } else {
        Vec::new()
    };
    // With one person there's nothing to choose.
    let authors = if authors.len() > 1 {
        authors
            .into_iter()
            .map(|p| (p.id, if p.name.is_empty() { p.email } else { p.name }))
            .collect()
    } else {
        Vec::new()
    };
    let pinned = (me.can_edit_all() && !post.is_page)
        .then(|| post.id != 0 && site.pinned_post == Some(post.id));
    let can_mark_updated = post.id != 0 && !post.is_page && posts::is_live(&post);
    let updated_on = post
        .updated_at
        .as_deref()
        .map(|date| display_date(me.lang, site.timezone, date));
    let cover_needs_description = post.cover_alt.trim().is_empty()
        && post
            .cover_image
            .as_deref()
            .is_some_and(|cover| cover.starts_with("/uploads/"));
    let share_link = posts::preview_token(&state.pool, post.id)
        .await
        .map(|token| format!("{}/preview/{token}", state.config.base_url));
    let theme_boxes = theme_boxes(state, me.lang, &post.content).await;
    let status = if error.is_some() {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::OK
    };

    (
        status,
        PostEditorTemplate {
            theme_boxes,
            contact_heading: site.language.t("Send a message"),
            contact_button: site.language.t("Send"),
            blog_name: site.blog_name.clone(),
            timezone: site.timezone.name().to_string(),
            me,
            base_url: state.config.base_url.clone(),
            admin_path: kind.admin_path(),
            public_path: (post.id != 0 && posts::is_live(&post))
                .then(|| post_path(&post.slug, post.is_page)),
            published_at_input: date_to_edit(&post, site.timezone),
            pictures_without_description: crate::content::markdown::pictures_without_description(
                &post.content,
            ),
            email_subscribers,
            authors,
            pinned,
            can_mark_updated,
            updated_on,
            cover_needs_description,
            post,
            tag_checkboxes,
            category_checkboxes,
            revisions,
            share_link,
            error,
            saved,
        },
    )
        .into_response()
}

/// What the visual editor needs to show the active theme's boxes, like
/// `[note "…"]`: which ones there are and what they take, and those in this
/// post as the theme draws them, so nothing moves while the editor opens.
async fn theme_boxes(state: &AppState, lang: Lang, content: &str) -> String {
    let active = settings::load(&state.pool).await.active_theme.clone();
    let boxes = match state.themes.read() {
        Ok(themes) => themes
            .pick(&active)
            .map_or(Vec::new(), |theme| theme.boxes.to_vec()),
        Err(_) => Vec::new(),
    };
    let mut drawn = serde_json::Map::new();
    for line in content.lines().map(str::trim) {
        let name = line
            .strip_prefix('[')
            .and_then(|rest| rest.split([' ', ']']).next());
        if name.is_some_and(|name| boxes.iter().any(|b| b.name == name)) {
            let html = crate::content::render(state, line).await;
            drawn.insert(line.to_string(), html.into());
        }
    }
    let boxes: Vec<serde_json::Value> = boxes
        .iter()
        .map(|b| {
            let settings: Vec<serde_json::Value> = b
                .settings
                .iter()
                .map(|key| serde_json::json!({ "name": key, "label": box_label(lang, key) }))
                .collect();
            serde_json::json!({
                "name": b.name,
                "label": box_label(lang, &b.name),
                "text": b.has_text,
                "lines": b.has_lines,
                "settings": settings,
            })
        })
        .collect();
    serde_json::json!({ "boxes": boxes, "drawn": drawn }).to_string()
}

/// A theme's name for something as people read it: `in-short` → "In short",
/// translated when it's a word Bloogla knows, like "Title".
fn box_label(lang: Lang, name: &str) -> String {
    let words = name.replace(['-', '_'], " ");
    let mut letters = words.chars();
    let label = match letters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + letters.as_str(),
        None => return words,
    };
    match label.as_str() {
        // What HTML calls the description of a picture.
        "Alt" => lang.t("Description").to_string(),
        _ => lang.t_owned(&label),
    }
}

/// GET /admin/posts/:id/edit, /admin/pages/:id/edit -> Editor for an existing item.
pub async fn edit(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path(id): Path<i64>,
    Query(query): Query<EditQuery>,
) -> Response {
    let Some(mut post) = posts::find(&state.pool, id).await else {
        return (StatusCode::NOT_FOUND, Html(me.t("Post not found"))).into_response();
    };
    if !me.can_edit(post.author_id, post.is_page) {
        return forbidden(me.lang);
    }
    posts::load_tags_and_categories(&state.pool, std::slice::from_mut(&mut post)).await;
    let ticked = Ticked {
        tags: post.tags.iter().map(|t| t.id).collect(),
        categories: post.categories.iter().map(|c| c.id).collect(),
    };
    editor(&state, me, post, &ticked, None, query.saved.is_some()).await
}

pub async fn create_post(
    state: State<AppState>,
    me: Extension<CurrentUser>,
    form: Form<PostForm>,
) -> Response {
    create(state, me, form, Kind::Post).await
}

pub async fn create_page(
    state: State<AppState>,
    me: Extension<CurrentUser>,
    form: Form<PostForm>,
) -> Response {
    create(state, me, form, Kind::Page).await
}

/// Why the editor came back instead of saving.
const NO_TITLE: &str = "Add a title first.";
const CHANGED: &str = "This was saved somewhere else after you opened it, so your changes aren't saved yet. Open it in a new tab to see the other version. If you save again, yours replaces it and the other one stays in Earlier versions.";

/// Re-show the editor with the submitted values and a message.
async fn editor_with_error(
    state: &AppState,
    me: CurrentUser,
    id: i64,
    is_page: bool,
    author_id: Option<i64>,
    form: &PostForm,
    message: &str,
) -> Response {
    let tz = settings::load(&state.pool).await.timezone;
    let post = form.to_post(
        id,
        is_page,
        form.author_id.or(author_id),
        form.slug.clone().unwrap_or_default(),
        tz,
    );
    let ticked = Ticked {
        tags: form.tag_ids.iter().copied().collect(),
        categories: form.category_ids.iter().copied().collect(),
    };
    let message = me.lang.t_owned(message);
    editor(state, me, post, &ticked, Some(message), false).await
}

/// Save "Email this post to subscribers", when the editor showed it.
async fn save_email_choice(state: &AppState, id: i64, form: &PostForm) {
    if form.email_choice.is_some() && settings::load(&state.pool).await.subscriptions_on {
        posts::set_email_subscribers(&state.pool, id, form.email_subscribers.is_some()).await;
    }
}

/// Save "Pin to the top", when the editor showed it. One post is pinned at a
/// time: pinning another replaces it.
async fn save_pin(state: &AppState, me: &CurrentUser, id: i64, form: &PostForm) {
    if form.pin_choice.is_none() || !me.can_edit_all() {
        return;
    }
    let is_pinned = settings::load(&state.pool).await.pinned_post == Some(id);
    let value = match (form.pinned.is_some(), is_pinned) {
        (true, false) => id.to_string(),
        (false, true) => String::new(),
        _ => return, // as it was
    };
    if let Err(e) = settings::save(&state.pool, &[("pinned_post", value)]).await {
        tracing::error!("Couldn't save the pinned post: {e}");
    }
}

/// POST /admin/posts, /admin/pages -> Create, then continue in the editor.
async fn create(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Form(form): Form<PostForm>,
    kind: Kind,
) -> Response {
    match posts::create(&state.pool, &me, kind.is_page(), &form).await {
        Ok(id) => {
            save_email_choice(&state, id, &form).await;
            save_pin(&state, &me, id, &form).await;
            Redirect::to(&format!("{}/{id}/edit?saved=1", kind.admin_path())).into_response()
        }
        Err(SaveError::MissingTitle) => {
            let author = Some(me.id);
            editor_with_error(&state, me, 0, kind.is_page(), author, &form, NO_TITLE).await
        }
        Err(SaveError::Forbidden) => forbidden(me.lang),
        Err(_) => database_error(me.lang),
    }
}

/// POST /admin/posts/:id/edit -> Save changes and stay in the editor.
pub async fn update(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path(id): Path<i64>,
    Form(mut form): Form<PostForm>,
) -> Response {
    match posts::update(&state.pool, &me, id, &form).await {
        Ok(()) => {
            save_email_choice(&state, id, &form).await;
            save_pin(&state, &me, id, &form).await;
            let is_page = posts::owner(&state.pool, id).await.is_some_and(|(_, p)| p);
            let kind = if is_page { Kind::Page } else { Kind::Post };
            Redirect::to(&format!("{}/{id}/edit?saved=1", kind.admin_path())).into_response()
        }
        Err(SaveError::MissingTitle) => {
            let (author_id, is_page) = posts::owner(&state.pool, id).await.unwrap_or((None, false));
            editor_with_error(&state, me, id, is_page, author_id, &form, NO_TITLE).await
        }
        Err(SaveError::Changed) => {
            let Some(current) = posts::find(&state.pool, id).await else {
                return (StatusCode::NOT_FOUND, Html(me.t("Post not found"))).into_response();
            };
            // The writer has been told, so saving again goes through. The
            // other version is then kept under "Earlier versions".
            form.version = Some(current.version);
            let (is_page, author_id) = (current.is_page, current.author_id);
            editor_with_error(&state, me, id, is_page, author_id, &form, CHANGED).await
        }
        Err(SaveError::NotFound) => {
            (StatusCode::NOT_FOUND, Html(me.t("Post not found"))).into_response()
        }
        Err(SaveError::Forbidden) => forbidden(me.lang),
        Err(SaveError::Database) => database_error(me.lang),
    }
}

/// GET /admin/posts/:id/revisions/:rev -> One earlier version, for restoring in the editor.
pub async fn revision(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path((id, rev)): Path<(i64, i64)>,
) -> Response {
    if !posts::may_edit(&state.pool, &me, id).await {
        return forbidden(me.lang);
    }
    let row = posts::revision(&state.pool, id, rev).await;
    match row {
        Some((title, content)) => {
            axum::Json(serde_json::json!({ "title": title, "content": content })).into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// POST /admin/posts/:id/share -> Make a private link to read the post
/// before it's published. The editor shows the link (it's a `data-live` part).
pub async fn share(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> StatusCode {
    set_preview_link(&state, &me, id, true).await
}

/// DELETE /admin/posts/:id/share -> Stop sharing: the link stops working.
pub async fn stop_sharing(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> StatusCode {
    set_preview_link(&state, &me, id, false).await
}

async fn set_preview_link(state: &AppState, me: &CurrentUser, id: i64, shared: bool) -> StatusCode {
    if !posts::may_edit(&state.pool, me, id).await {
        return StatusCode::NOT_FOUND;
    }
    // 16 random bytes: nobody can guess a link, so only people given it can read.
    let token = shared.then(|| crate::app::security::random_hex(16));
    match posts::set_preview_token(&state.pool, id, token.as_deref()).await {
        Ok(()) => StatusCode::OK,
        Err(e) => {
            tracing::error!("Failed to change the preview link of post {id}: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

/// What a trash action answers: nothing to show (the row closes up), or
/// why it didn't work.
fn trash_answer(result: Result<u64, SaveError>) -> StatusCode {
    match result {
        // Nothing changed: it isn't (or is no longer) where the button
        // expects, like deleting a post that isn't in the trash.
        Ok(0) => StatusCode::NOT_FOUND,
        Ok(_) => StatusCode::OK,
        Err(SaveError::NotFound) => StatusCode::NOT_FOUND,
        Err(SaveError::Forbidden) => StatusCode::FORBIDDEN,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

#[derive(Deserialize)]
pub struct TrashQuery {
    /// Sent from the editor: go back to the list afterwards.
    #[serde(default)]
    back: Option<String>,
}

/// POST /admin/posts/:id/trash -> Move to the trash. No question first: it
/// can be undone, and the answer is a note with "Undo" above the list.
pub async fn move_to_trash(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path(id): Path<i64>,
    Query(query): Query<TrashQuery>,
) -> Response {
    let result = posts::move_to_trash(&state.pool, &me, &[id]).await;
    let status = trash_answer(result);
    if status != StatusCode::OK {
        return status.into_response();
    }
    let Some(post) = posts::find(&state.pool, id).await else {
        return StatusCode::OK.into_response();
    };
    let kind = Kind::of(&post);
    if query.back.is_some() {
        return ([("HX-Redirect", kind.admin_path())], ()).into_response();
    }
    // Swapped into the note above the list, beside the row closing up.
    Html(format!(
        r#"<div id="trash-notice" class="trash-notice" role="status" hx-swap-oob="true"><span>{}</span><button type="button" class="btn btn-secondary btn-sm" hx-post="{}/{id}/restore?undo=1" hx-target="this" hx-swap="none">{}</button></div>"#,
        escape_html(&me.tv("“{title}” moved to the trash.", &post.title)),
        kind.admin_path(),
        me.t("Undo"),
    ))
    .into_response()
}

#[derive(Deserialize)]
pub struct RestoreQuery {
    /// "Undo" right after moving it: the list shows it again.
    #[serde(default)]
    undo: Option<String>,
}

/// POST /admin/posts/:id/restore -> Take out of the trash.
pub async fn restore(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path(id): Path<i64>,
    Query(query): Query<RestoreQuery>,
) -> Response {
    let status = trash_answer(posts::restore(&state.pool, &me, &[id]).await);
    if status == StatusCode::OK && query.undo.is_some() {
        // The note goes, and the row opens up again (admin.js).
        return (
            [("HX-Trigger", "undone")],
            Html(r#"<div id="trash-notice" class="trash-notice" role="status" hx-swap-oob="true"></div>"#),
        )
            .into_response();
    }
    status.into_response()
}

/// DELETE /admin/posts/:id -> Delete a post or page in the trash for good.
pub async fn delete(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> StatusCode {
    trash_answer(posts::delete_forever(&state.pool, &me, &[id]).await)
}

pub async fn empty_post_trash(state: State<AppState>, me: Extension<CurrentUser>) -> StatusCode {
    empty_trash(state, me, Kind::Post).await
}

pub async fn empty_page_trash(state: State<AppState>, me: Extension<CurrentUser>) -> StatusCode {
    empty_trash(state, me, Kind::Page).await
}

/// DELETE /admin/posts/trash, /admin/pages/trash -> Empty the trash, after
/// saving a backup of the site (it can't be undone).
async fn empty_trash(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    kind: Kind,
) -> StatusCode {
    let folder = &state.config.folder;
    let backup = folder
        .join(crate::services::backup::BACKUP_DIR)
        .join(format!(
            "before-empty-trash-{}.zip",
            chrono::Utc::now().format("%Y%m%d-%H%M%S")
        ));
    let saved = match backup.parent().map(std::fs::create_dir_all) {
        Some(Err(e)) => Err(e.to_string()),
        _ => {
            crate::services::backup::write_backup(&state.pool, &folder.join("uploads"), &backup)
                .await
        }
    };
    if let Err(e) = saved {
        tracing::error!("Trash not emptied, the backup failed: {e}");
        return StatusCode::INTERNAL_SERVER_ERROR;
    }
    trash_answer(posts::empty_trash(&state.pool, &me, kind.is_page()).await)
}

#[derive(Deserialize)]
pub struct BulkForm {
    /// Which button was clicked: publish, draft, trash, restore or delete.
    action: String,
    /// The ticked posts.
    #[serde(default)]
    ids: Vec<i64>,
}

/// POST /admin/posts/bulk, /admin/pages/bulk -> Change the ticked posts at
/// once. Only the ones this person may edit change. The page reloads to
/// show the result.
pub async fn bulk(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Form(form): Form<BulkForm>,
) -> Response {
    if form.ids.is_empty() {
        return super::alert(me.lang, "error", "Tick the posts to change first.");
    }
    let pool = &state.pool;
    let result = match form.action.as_str() {
        "publish" => posts::publish(pool, &me, &form.ids).await,
        "draft" => posts::make_draft(pool, &me, &form.ids).await,
        "trash" => posts::move_to_trash(pool, &me, &form.ids).await,
        "restore" => posts::restore(pool, &me, &form.ids).await,
        "delete" => posts::delete_forever(pool, &me, &form.ids).await,
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };
    match result {
        Ok(_) => (
            [("HX-Trigger", "reload-page")],
            super::alert(me.lang, "success", "Done."),
        )
            .into_response(),
        Err(SaveError::Forbidden | SaveError::NotFound) => super::alert(
            me.lang,
            "error",
            "These posts can't be changed by you. Ask an admin if they need changing.",
        ),
        Err(_) => super::alert(
            me.lang,
            "error",
            "Something went wrong while saving. Please try again.",
        ),
    }
}

/// POST /admin/preview -> Rendered Markdown for the editor's Preview tab.
pub async fn preview(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Form(form): Form<PreviewForm>,
) -> Html<String> {
    if form.content.trim().is_empty() {
        return Html(format!(
            r#"<p class="text-muted">{}</p>"#,
            me.t("Nothing to preview yet.")
        ));
    }
    let html = crate::content::render(&state, &form.content).await;
    // The contact form as visitors will see it (in the site's language),
    // but it can't be sent from here.
    let language = settings::load(&state.pool).await.language;
    Html(crate::handlers::site::contact::with_form(
        &html, language, None, None,
    ))
}

fn database_error(lang: Lang) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Html(lang.t("Something went wrong while saving. Please try again.")),
    )
        .into_response()
}
