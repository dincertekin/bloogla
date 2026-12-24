//! The editor for posts and pages: opening it, saving, earlier versions and
//! the Preview tab.

use std::collections::HashSet;

use askama::Template;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum_extra::extract::Form;
use serde::Deserialize;

use super::{PostKind, database_error};
use crate::app::models::{Category, CurrentUser, Post, PostForm, Tag};
use crate::app::state::AppState;
use crate::content::text::{display_date, display_datetime, to_datetime_local};
use crate::db::posts::{self, PostError};
use crate::db::{categories, settings, tags};
use crate::handlers::admin::forbidden;
use crate::i18n::Lang;
use crate::server::routes::post_path;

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

impl PostEditorTemplate {
    /// Not published yet, and not waiting for its date either.
    fn is_draft(&self) -> bool {
        self.post.status == "draft"
    }
}

/// An earlier saved version listed in the editor.
pub struct RevisionRow {
    pub id: i64,
    pub label: String,
}

#[derive(Deserialize)]
pub struct PreviewForm {
    content: String,
}

pub async fn new_post(state: State<AppState>, me: Extension<CurrentUser>) -> Response {
    new_page_for(state, me, PostKind::Post).await
}

pub async fn new_page(state: State<AppState>, me: Extension<CurrentUser>) -> Response {
    new_page_for(state, me, PostKind::Page).await
}

/// GET /admin/posts/new, /admin/pages/new -> Empty editor.
async fn new_page_for(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    kind: PostKind,
) -> Response {
    let post = Post {
        status: "draft".to_string(),
        is_page: kind.is_page(),
        author_id: Some(me.id),
        author_name: Some(me.display_name().to_string()),
        ..Post::default()
    };
    editor(&state, me, post, &Ticked::default(), None).await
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
) -> Response {
    let site = settings::load(&state.pool).await;
    let tag_checkboxes = tags::list(&state.pool)
        .await
        .into_iter()
        .map(|t| {
            let checked = ticked.tags.contains(&t.id);
            (t, checked)
        })
        .collect();
    let category_checkboxes = categories::list(&state.pool)
        .await
        .into_iter()
        .map(|c| {
            let checked = ticked.categories.contains(&c.id);
            (c, checked)
        })
        .collect();

    let kind = PostKind::of(&post);
    let revisions = if post.id == 0 {
        Vec::new()
    } else {
        posts::list_revisions(&state.pool, post.id).await
    };
    let revisions = revisions
        .into_iter()
        .map(|revision| RevisionRow {
            id: revision.id,
            label: display_datetime(me.lang, site.timezone, &revision.saved_at),
        })
        .collect();
    let email_subscribers = if site.subscriptions_on && !post.is_page {
        if post.id == 0 {
            // New posts go to subscribers unless the box is unticked.
            Some(true)
        } else {
            let email = posts::email_state(&state.pool, post.id).await;
            (!email.is_sent && !posts::is_live(&post)).then_some(email.is_wanted)
        }
    } else {
        None
    };
    let authors = author_choices(state, &me, &post).await;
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
    let share_link = posts::find_preview_token(&state.pool, post.id)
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
            pictures_without_description: crate::content::markdown::count_images_without_alt(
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
        },
    )
        .into_response()
}

/// Who `me` may choose as the author of `post`: `(id, name)`. Empty when
/// there's nothing to choose.
async fn author_choices(state: &AppState, me: &CurrentUser, post: &Post) -> Vec<(i64, String)> {
    if !me.can_edit_all() || post.is_page {
        return Vec::new();
    }
    let people = crate::db::users::list(&state.pool).await;
    if people.len() < 2 {
        return Vec::new();
    }
    people
        .into_iter()
        .map(|p| (p.id, if p.name.is_empty() { p.email } else { p.name }))
        .collect()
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
    editor(&state, me, post, &ticked, None).await
}

pub async fn create_post(
    state: State<AppState>,
    me: Extension<CurrentUser>,
    form: Form<PostForm>,
) -> Response {
    create(state, me, form, PostKind::Post).await
}

pub async fn create_page(
    state: State<AppState>,
    me: Extension<CurrentUser>,
    form: Form<PostForm>,
) -> Response {
    create(state, me, form, PostKind::Page).await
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
    editor(state, me, post, &ticked, Some(message)).await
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
    kind: PostKind,
) -> Response {
    match posts::create(&state.pool, &me, kind.is_page(), &form).await {
        Ok(id) => {
            save_email_choice(&state, id, &form).await;
            save_pin(&state, &me, id, &form).await;
            Redirect::to(&format!("{}/{id}/edit", kind.admin_path())).into_response()
        }
        Err(PostError::MissingTitle) => {
            let author = Some(me.id);
            editor_with_error(&state, me, 0, kind.is_page(), author, &form, NO_TITLE).await
        }
        Err(PostError::Forbidden) => forbidden(me.lang),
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
            let is_page = posts::find_owner(&state.pool, id)
                .await
                .is_some_and(|post| post.is_page);
            let kind = if is_page {
                PostKind::Page
            } else {
                PostKind::Post
            };
            Redirect::to(&format!("{}/{id}/edit", kind.admin_path())).into_response()
        }
        Err(PostError::MissingTitle) => {
            let post = posts::find_owner(&state.pool, id).await.unwrap_or_default();
            editor_with_error(
                &state,
                me,
                id,
                post.is_page,
                post.author_id,
                &form,
                NO_TITLE,
            )
            .await
        }
        Err(PostError::Changed) => {
            let Some(current) = posts::find(&state.pool, id).await else {
                return (StatusCode::NOT_FOUND, Html(me.t("Post not found"))).into_response();
            };
            // The writer has been told, so saving again goes through. The
            // other version is then kept under "Earlier versions".
            form.version = Some(current.version);
            let (is_page, author_id) = (current.is_page, current.author_id);
            editor_with_error(&state, me, id, is_page, author_id, &form, CHANGED).await
        }
        Err(PostError::NotFound) => {
            (StatusCode::NOT_FOUND, Html(me.t("Post not found"))).into_response()
        }
        Err(PostError::Forbidden) => forbidden(me.lang),
        Err(PostError::Database) => database_error(me.lang),
    }
}

/// GET /admin/posts/:id/revisions/:rev -> One earlier version, for restoring in the editor.
pub async fn revision(
    State(state): State<AppState>,
    Extension(me): Extension<CurrentUser>,
    Path((id, rev)): Path<(i64, i64)>,
) -> Response {
    if !posts::can_edit_post(&state.pool, &me, id).await {
        return forbidden(me.lang);
    }
    match posts::find_revision(&state.pool, id, rev).await {
        Some(revision) => axum::Json(revision).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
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
    Html(crate::handlers::site::contact::insert_form(
        &html, language, None, None,
    ))
}
