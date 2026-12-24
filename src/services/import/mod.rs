//! Importing a site from WordPress (Settings → Backup).
//!
//! Two steps, like restoring a backup: [`check`] reads the uploaded export
//! file and shows what's in it, without changing anything; [`start`] then
//! saves a backup of the site and brings the posts, pages, tags, images
//! and comments in, in the background, so a big site can take its time.
//! The screen asks [`view`] for the progress and, at the end, the report.

pub mod images;
pub mod wordpress;

use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::sync::Mutex;

use images::DownloadError;
use wordpress::{Export, Item};

use super::backup::write_backup_before;
use crate::app::state::AppState;
use crate::content::text::{normalize_summary, slugify, url_decode};
use crate::db::comments::{self, NewComment};
use crate::db::posts::{self, ImportedPost};
use crate::db::{categories, tags, users};

/// The largest export file accepted. Exports hold text, not images, so even
/// big sites stay well below this.
pub const MAX_FILE_BYTES: u64 = 200 << 20;

/// Why a file wasn't checked or imported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportError {
    Busy,
    CheckAgain,
    NotWordPress,
    Damaged,
}

impl ImportError {
    /// The sentence people see (English; translate it before showing it).
    pub fn message(self) -> &'static str {
        match self {
            Self::Busy => "An import is already running. Wait for it to finish.",
            Self::CheckAgain => "Check the file again first.",
            Self::NotWordPress => {
                "The file is not a WordPress export. In WordPress, use Tools → Export."
            }
            Self::Damaged => {
                "The file is damaged or incomplete. Export it from WordPress again and try once more."
            }
        }
    }
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for ImportError {}

const BACKUP_FAILED: &str = "Couldn't save a backup of your site as it is now, so nothing was imported. Check that there's enough free disk space, then try again.";

/// Where the import is. There's one for the whole site.
#[derive(Default)]
enum Stage {
    #[default]
    Idle,
    Checked(Box<Checked>),
    Running(Progress),
    Done(Report),
}

static STAGE: Mutex<Stage> = Mutex::new(Stage::Idle);

/// What the screen shows: a copy of the stage, without the file's contents.
#[derive(Clone)]
pub enum View {
    Idle,
    Checked(Summary),
    Running(Progress),
    Done(Report),
}

/// A checked file, waiting for "Import".
struct Checked {
    export: Export,
    summary: Summary,
}

/// What a checked file holds.
#[derive(Clone, Default)]
pub struct Summary {
    pub site_title: String,
    /// The old site, like `ayseskitchen.com`.
    pub site: String,
    pub posts: i64,
    pub pages: i64,
    pub categories: i64,
    pub tags: i64,
    /// Approved comments.
    pub comments: i64,
    /// Images on the old site that posts show.
    pub images: i64,
    pub authors: Vec<AuthorMatch>,
    /// Titles of posts whose address is already used here (skipped).
    pub taken: Vec<String>,
    /// One old address, to show how they keep working.
    pub example_address: Option<String>,
}

/// Someone who wrote on the old site, and who they are here.
#[derive(Clone)]
pub struct AuthorMatch {
    pub name: String,
    pub email: String,
    pub posts: i64,
    /// The name of the person here with the same email, if there is one.
    pub found: Option<String>,
}

/// How far a running import is.
#[derive(Clone, Default)]
pub struct Progress {
    pub site_title: String,
    pub step: Step,
    pub posts: i64,
    pub pages: i64,
    pub tags: i64,
    pub images_done: i64,
    pub images_total: i64,
    pub copy_images: bool,
    pub bring_comments: bool,
}

#[derive(Clone, Copy, Default, PartialEq, PartialOrd)]
pub enum Step {
    #[default]
    Backup,
    Posts,
    Images,
    Comments,
}

impl Progress {
    /// Posts and pages brought in so far.
    pub fn posts_and_pages(&self) -> i64 {
        self.posts + self.pages
    }
}

/// What an import did.
#[derive(Clone, Default)]
pub struct Report {
    pub site_title: String,
    pub posts: i64,
    pub pages: i64,
    pub categories: i64,
    pub tags: i64,
    pub comments: i64,
    pub images: i64,
    pub failed_images: Vec<FailedImage>,
    /// Titles of posts skipped because their address was already used.
    pub skipped: Vec<String>,
    /// Set when the import stopped before it began (English).
    pub error: Option<&'static str>,
}

impl Report {
    /// How many images stayed where they were.
    pub fn failed_count(&self) -> i64 {
        self.failed_images.len() as i64
    }
}

/// An image that stayed on the old site.
#[derive(Clone)]
pub struct FailedImage {
    pub post: String,
    /// The address without `https://`, shorter to read.
    pub address: String,
    /// One of the reasons in [`images`] (English).
    pub reason: DownloadError,
}

/// The stage, for the screen.
pub fn view() -> View {
    match &*stage() {
        Stage::Idle => View::Idle,
        Stage::Checked(checked) => View::Checked(checked.summary.clone()),
        Stage::Running(progress) => View::Running(progress.clone()),
        Stage::Done(report) => View::Done(report.clone()),
    }
}

fn stage() -> std::sync::MutexGuard<'static, Stage> {
    // A panic while the lock was held leaves it "poisoned"; the stage inside
    // is still fine to use.
    STAGE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether an import is running (then nothing else may start).
pub fn is_running() -> bool {
    matches!(*stage(), Stage::Running(_))
}

/// Forget a checked file or a finished import's report.
pub fn reset() {
    let mut stage = stage();
    if !matches!(*stage, Stage::Running(_)) {
        *stage = Stage::Idle;
    }
}

/// Step 1: read the export file at `file` and see what's in it and what it
/// would do here. Nothing changes on the site.
pub async fn check(state: &AppState, file: &Path) -> Result<(), ImportError> {
    if is_running() {
        return Err(ImportError::Busy);
    }
    let bytes = tokio::fs::read(file)
        .await
        .map_err(|_| ImportError::NotWordPress)?;
    let export = tokio::task::spawn_blocking(move || wordpress::read(&bytes))
        .await
        .map_err(|_| ImportError::Damaged)??;
    let summary = summarize(state, &export).await;
    *stage() = Stage::Checked(Box::new(Checked { export, summary }));
    Ok(())
}

/// What WordPress's status becomes here; `None` for items Bloogla skips
/// (the trash, unfinished autosaves).
fn status(item: &Item) -> Option<&'static str> {
    match item.status.as_str() {
        "publish" => Some("published"),
        "future" => Some("scheduled"),
        "draft" | "pending" | "private" => Some("draft"),
        _ => None,
    }
}

/// The posts and pages of an export that are brought in.
fn importable(export: &Export) -> impl Iterator<Item = &Item> {
    export
        .items
        .iter()
        .filter(|item| matches!(item.kind.as_str(), "post" | "page") && status(item).is_some())
}

/// The address a post gets here: its WordPress one when that's usable.
fn slug_for(item: &Item) -> String {
    let wordpress_slug = url_decode(&item.slug);
    if wordpress_slug.trim().is_empty() {
        slugify(&item.title)
    } else {
        slugify(&wordpress_slug)
    }
}

/// The site an export comes from, like `ayseskitchen.com`.
fn site_of(export: &Export) -> String {
    images::host_of(&export.site_url).unwrap_or_default()
}

/// Every image on the old site a post shows: in its text, and its cover.
fn image_urls<'a>(item: &'a Item, covers: &'a HashMap<i64, String>) -> Vec<String> {
    let mut found = images::find(&item.content);
    if let Some(cover) = item.cover_id.and_then(|id| covers.get(&id))
        && !found.contains(cover)
    {
        found.push(cover.clone());
    }
    found
}

/// The addresses of uploaded images, by their WordPress id.
fn cover_urls(export: &Export) -> HashMap<i64, String> {
    export
        .items
        .iter()
        .filter(|item| item.kind == "attachment" && !item.attachment_url.is_empty())
        .map(|item| (item.wordpress_id, item.attachment_url.clone()))
        .collect()
}

async fn summarize(state: &AppState, export: &Export) -> Summary {
    let site = site_of(export);
    let covers = cover_urls(export);
    let mut summary = Summary {
        site_title: export.site_title.clone(),
        site: site.clone(),
        ..Summary::default()
    };
    let mut tag_names: Vec<&str> = Vec::new();
    let mut category_names: Vec<&str> = Vec::new();
    let mut images_on_site: Vec<String> = Vec::new();
    let mut slugs_in_file: Vec<String> = Vec::new();
    let mut posts_by_login: HashMap<&str, i64> = HashMap::new();

    for item in importable(export) {
        let slug = slug_for(item);
        if slugs_in_file.contains(&slug) || is_taken(state, &slug).await {
            summary.taken.push(item.title.clone());
            continue;
        }
        slugs_in_file.push(slug);
        if item.kind == "page" {
            summary.pages += 1;
        } else {
            summary.posts += 1;
        }
        if summary.example_address.is_none() && !item.link.is_empty() {
            summary.example_address = Some(strip_scheme(&item.link));
        }
        *posts_by_login.entry(&item.author_login).or_default() += 1;
        for tag in &item.tags {
            if !tag_names.contains(&tag.as_str()) {
                tag_names.push(tag);
            }
        }
        for category in &item.categories {
            if !category_names.contains(&category.as_str()) {
                category_names.push(category);
            }
        }
        summary.comments += item
            .comments
            .iter()
            .filter(|c| should_import_comment(c))
            .count() as i64;
        for url in image_urls(item, &covers) {
            let full = images::full_size(&url);
            if images::host_of(&url).as_deref() == Some(site.as_str())
                && !images_on_site.contains(&full)
            {
                images_on_site.push(full);
            }
        }
    }
    summary.tags = tag_names.len() as i64;
    summary.categories = category_names.len() as i64;
    summary.images = images_on_site.len() as i64;

    for author in &export.authors {
        let posts = posts_by_login
            .get(author.login.as_str())
            .copied()
            .unwrap_or(0);
        if posts == 0 {
            continue;
        }
        let found = users::find_name_by_email(&state.pool, &author.email).await;
        summary.authors.push(AuthorMatch {
            name: if author.name.is_empty() {
                author.login.clone()
            } else {
                author.name.clone()
            },
            email: author.email.clone(),
            posts,
            found,
        });
    }
    summary
}

/// Whether a post here already uses `slug` (or it's one Bloogla keeps for
/// itself, like `admin`).
async fn is_taken(state: &AppState, slug: &str) -> bool {
    let Ok(mut connection) = state.pool.acquire().await else {
        return true;
    };
    match posts::unique_slug(&mut connection, slug, None).await {
        Ok(free) => free != slug,
        Err(_) => true,
    }
}

/// Comments that come along: approved ones, not links from other sites.
fn should_import_comment(comment: &wordpress::Comment) -> bool {
    comment.approved && matches!(comment.kind.as_str(), "" | "comment")
}

fn strip_scheme(url: &str) -> String {
    url.split_once("://")
        .map_or(url, |(_, rest)| rest)
        .to_string()
}

/// Step 2: start importing the checked file in the background. Posts whose
/// author isn't found here go to `owner_id` (the person importing).
pub fn start(
    state: AppState,
    owner_id: i64,
    copy_images: bool,
    bring_comments: bool,
) -> Result<(), ImportError> {
    let checked = {
        let mut current = stage();
        match std::mem::take(&mut *current) {
            Stage::Checked(checked) => {
                *current = Stage::Running(Progress {
                    site_title: checked.summary.site_title.clone(),
                    copy_images,
                    bring_comments,
                    ..Progress::default()
                });
                checked
            }
            other => {
                let error = if matches!(other, Stage::Running(_)) {
                    ImportError::Busy
                } else {
                    ImportError::CheckAgain
                };
                *current = other;
                return Err(error);
            }
        }
    };
    tokio::spawn(async move {
        let report = run(
            &state,
            checked.export,
            owner_id,
            copy_images,
            bring_comments,
        )
        .await;
        tracing::info!(
            "Imported {} posts, {} pages and {} images from WordPress",
            report.posts,
            report.pages,
            report.images
        );
        *stage() = Stage::Done(report);
    });
    Ok(())
}

/// Change the progress the screen shows.
fn progress(change: impl FnOnce(&mut Progress)) {
    if let Stage::Running(progress) = &mut *stage() {
        change(progress);
    }
}

/// A post brought in, for the images and comments steps.
struct Imported<'a> {
    id: i64,
    item: &'a Item,
    content: String,
}

async fn run(
    state: &AppState,
    export: Export,
    owner_id: i64,
    copy_images: bool,
    bring_comments: bool,
) -> Report {
    let mut report = Report {
        site_title: export.site_title.clone(),
        ..Report::default()
    };

    // A backup first, like before a restore: this is the way back.
    if let Err(e) = write_backup_before("import", &state.pool, &state.config.folder).await {
        tracing::error!("Import stopped, the safety backup failed: {e}");
        report.error = Some(BACKUP_FAILED);
        return report;
    }

    // Posts, pages and their categories and tags.
    progress(|p| p.step = Step::Posts);
    let authors = match_authors(state, &export, owner_id).await;
    let covers = cover_urls(&export);
    let mut imported: Vec<Imported> = Vec::new();
    let mut tag_names: Vec<String> = Vec::new();
    let mut category_names: Vec<String> = Vec::new();
    for item in importable(&export) {
        let slug = slug_for(item);
        if is_taken(state, &slug).await {
            report.skipped.push(item.title.clone());
            continue;
        }
        let author_id = authors.get(&item.author_login).copied().unwrap_or(owner_id);
        let cover = if copy_images {
            None // set once the image is copied
        } else {
            item.cover_id.and_then(|id| covers.get(&id)).cloned()
        };
        match insert_post(state, item, &slug, author_id, cover.as_deref()).await {
            Ok(id) => {
                if item.kind == "page" {
                    report.pages += 1;
                } else {
                    report.posts += 1;
                }
                for tag in &item.tags {
                    if !tag_names.contains(tag) {
                        tag_names.push(tag.clone());
                    }
                }
                for category in &item.categories {
                    if !category_names.contains(category) {
                        category_names.push(category.clone());
                    }
                }
                let (posts_now, pages_now, tags_now) =
                    (report.posts, report.pages, tag_names.len() as i64);
                progress(|p| {
                    p.posts = posts_now;
                    p.pages = pages_now;
                    p.tags = tags_now;
                });
                imported.push(Imported {
                    id,
                    item,
                    content: wordpress::strip_block_markers(&item.content),
                });
            }
            Err(e) => {
                tracing::error!("Couldn't import “{}”: {e}", item.title);
                report.skipped.push(item.title.clone());
            }
        }
    }
    report.tags = tag_names.len() as i64;
    report.categories = category_names.len() as i64;

    if copy_images {
        progress(|p| p.step = Step::Images);
        copy_all_images(
            state,
            &site_of(&export),
            &covers,
            &mut imported,
            &mut report,
        )
        .await;
    }

    if bring_comments {
        progress(|p| p.step = Step::Comments);
        report.comments = import_comments(state, &imported).await;
    }
    report
}

/// Save the comments of the imported posts. Gives back how many.
async fn import_comments(state: &AppState, imported: &[Imported<'_>]) -> i64 {
    let mut count = 0;
    for post in imported {
        // Replies find the comment they answer by its WordPress id.
        let mut ids_here = HashMap::new();
        for comment in post
            .item
            .comments
            .iter()
            .filter(|c| should_import_comment(c))
        {
            let parent = ids_here.get(&comment.parent_id).copied();
            if let Some(id) = insert_comment(state, post.id, parent, comment).await {
                ids_here.insert(comment.wordpress_id, id);
                count += 1;
            }
        }
    }
    count
}

/// The people here, by their WordPress user name: matched by email.
async fn match_authors(state: &AppState, export: &Export, owner_id: i64) -> HashMap<String, i64> {
    let mut here = HashMap::new();
    for author in &export.authors {
        let id = users::find_id_by_email(&state.pool, &author.email).await;
        here.insert(author.login.clone(), id.unwrap_or(owner_id));
    }
    here
}

/// Save one post or page with its categories and tags. Gives back its new id.
async fn insert_post(
    state: &AppState,
    item: &Item,
    slug: &str,
    author_id: i64,
    cover: Option<&str>,
) -> Result<i64, sqlx::Error> {
    let title = if item.title.trim().is_empty() {
        slug.replace('-', " ")
    } else {
        item.title.trim().to_string()
    };
    let content = wordpress::strip_block_markers(&item.content);
    let summary = normalize_summary(&crate::content::markdown::to_plain_text(&item.excerpt));
    let new_post = ImportedPost {
        title: &title,
        slug,
        content: &content,
        cover_image: cover,
        status: status(item).unwrap_or("draft"),
        published_at: &publish_date(item),
        is_page: item.kind == "page",
        author_id,
        summary: &summary,
    };
    let id = posts::add_imported(&state.pool, &new_post).await?;

    let category_ids = categories::find_or_create_ids(&state.pool, &item.categories).await;
    let mut tx = state.pool.begin().await?;
    let tag_ids = tags::create_missing(&mut tx, &[], &[item.tags.join(",")]).await?;
    tags::set_for_post(&mut tx, id, &tag_ids).await?;
    categories::set_for_post(&mut tx, id, &category_ids).await?;
    tx.commit().await?;

    // A WordPress address Bloogla had to change (`künefe` → `kunefe`) still
    // leads here: old links end with it (see `site::pages::fallback`).
    let old_slug = url_decode(&item.slug);
    if !old_slug.is_empty() && old_slug != slug {
        posts::add_old_slug(&state.pool, &old_slug, id).await;
    }
    Ok(id)
}

/// When it was published, in UTC (`2024-05-01 09:30:00`). Drafts have no
/// UTC date in WordPress, so their local one is used, or now.
fn publish_date(item: &Item) -> String {
    let parses = |date: &str| {
        chrono::NaiveDateTime::parse_from_str(date, "%Y-%m-%d %H:%M:%S")
            .ok()
            .map(|d| d.format("%Y-%m-%d %H:%M:%S").to_string())
    };
    parses(&item.date_utc)
        .or_else(|| parses(&item.date_local))
        .unwrap_or_else(|| chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string())
}

/// Save a comment (an answer to `parent_id`, if given). Gives back its new id.
async fn insert_comment(
    state: &AppState,
    post_id: i64,
    parent_id: Option<i64>,
    comment: &wordpress::Comment,
) -> Option<i64> {
    let author = if comment.author.trim().is_empty() {
        "Anonymous"
    } else {
        comment.author.trim()
    };
    let date = chrono::NaiveDateTime::parse_from_str(&comment.date_utc, "%Y-%m-%d %H:%M:%S")
        .unwrap_or_else(|_| chrono::Utc::now().naive_utc());
    let saved = comments::create(
        &state.pool,
        &NewComment {
            post_id,
            author_name: author,
            author_email: comment.email.trim(),
            content: comment.content.trim(),
            status: "approved",
            created_at: Some(date.format("%Y-%m-%d %H:%M:%S").to_string()),
            parent_id,
        },
    )
    .await;
    saved.ok()
}

/// Copy every image the imported posts show from the old site into Media,
/// and point the posts at the copies. Images on other sites, or ones that
/// fail, stay where they are and are listed in the report.
async fn copy_all_images(
    state: &AppState,
    site: &str,
    covers: &HashMap<i64, String>,
    imported: &mut [Imported<'_>],
    report: &mut Report,
) {
    // Each full-size image once, with the posts' addresses for it.
    let mut wanted: Vec<String> = Vec::new();
    let mut addresses: HashMap<String, Vec<String>> = HashMap::new();
    for post in imported.iter() {
        for url in image_urls(post.item, covers) {
            let full = images::full_size(&url);
            if images::host_of(&url).as_deref() != Some(site) {
                // On another site: not copied, but said so once.
                if !report
                    .failed_images
                    .iter()
                    .any(|f| f.address == strip_scheme(&url))
                {
                    report.failed_images.push(FailedImage {
                        post: post.item.title.clone(),
                        address: strip_scheme(&url),
                        reason: DownloadError::OtherSite,
                    });
                }
                continue;
            }
            if !wanted.contains(&full) {
                wanted.push(full.clone());
            }
            let list = addresses.entry(full).or_default();
            if !list.contains(&url) {
                list.push(url);
            }
        }
    }
    let total = wanted.len() as i64;
    progress(|p| p.images_total = total);

    // Download each one: the full size first, else the size a post used.
    let mut copies: HashMap<String, Result<String, DownloadError>> = HashMap::new();
    for (done, full) in wanted.iter().enumerate() {
        let mut tries = vec![full.clone()];
        let used = addresses.get(full).map(Vec::as_slice).unwrap_or_default();
        tries.extend(used.iter().filter(|a| *a != full).cloned());
        let mut result = Err(DownloadError::Unreachable);
        for address in tries {
            result = copy_image(state, &address).await;
            if result != Err(DownloadError::NotFound) {
                break;
            }
        }
        if result.is_ok() {
            report.images += 1;
        }
        copies.insert(full.clone(), result);
        progress(|p| p.images_done = done as i64 + 1);
    }

    // Point each post at the copies, and note the ones that stayed behind.
    for post in imported.iter_mut() {
        let mut replace: Vec<(String, String)> = Vec::new();
        let mut cover = None;
        let cover_url = post.item.cover_id.and_then(|id| covers.get(&id));
        for url in image_urls(post.item, covers) {
            let full = images::full_size(&url);
            match copies.get(&full) {
                Some(Ok(copy)) => {
                    if cover_url == Some(&url) {
                        cover = Some(copy.clone());
                    }
                    replace.push((url, copy.clone()));
                }
                Some(Err(reason)) => {
                    if cover_url == Some(&url) {
                        cover = Some(url.clone());
                    }
                    let address = strip_scheme(&full);
                    if !report.failed_images.iter().any(|f| f.address == address) {
                        report.failed_images.push(FailedImage {
                            post: post.item.title.clone(),
                            address,
                            reason: *reason,
                        });
                    }
                }
                None => {}
            }
        }
        post.content = images::replace_image_urls(&post.content, &replace);
        posts::set_content_and_cover(&state.pool, post.id, &post.content, cover.as_deref()).await;
    }
}

/// Download one image and add it to Media. Gives back its new address.
async fn copy_image(state: &AppState, url: &str) -> Result<String, DownloadError> {
    let max = crate::services::images::MAX_UPLOAD_BYTES as u64;
    let address = url.to_string();
    let bytes = tokio::task::spawn_blocking(move || images::download(&address, max))
        .await
        .map_err(|_| DownloadError::Unreachable)??;
    let name = url
        .split(['?', '#'])
        .next()
        .and_then(|path| path.rsplit('/').next())
        .unwrap_or("image");
    let filename = crate::services::images::add_image(state, &url_decode(name), bytes)
        .await
        .map_err(|_| DownloadError::NotAnImage)?;
    Ok(format!("/uploads/{filename}"))
}
