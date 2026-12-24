//! Taking posts and pages out (Settings → Backup → Export), for
//! moving to another blog tool. Drafts are included. (To keep a copy of the
//! whole site, people use Backup instead.)
//!
//! - [`wordpress_file`]: a WordPress export file, which WordPress and most
//!   blog tools can import. Posts are in HTML, as visitors see them, and
//!   images keep full addresses on this site, so WordPress can copy them.
//! - [`write_markdown_archive`]: one Markdown file per post and page, with
//!   the images, in a .zip.

use std::collections::HashMap;
use std::path::Path;

use chrono::{NaiveDateTime, TimeZone};

use crate::app::state::AppState;
use crate::content::text::escape_html;
use crate::db::comments::Comment;
use crate::db::posts::{self, ExportedPost};
use crate::db::settings::{self, Settings};
use crate::db::users::Person;
use crate::db::{categories, comments, media, tags, users};

async fn all_posts(state: &AppState) -> Vec<ExportedPost> {
    posts::list_for_export(&state.pool).await
}

/// Images in Media, oldest first: `(id, file name, original name)`.
async fn all_images(state: &AppState) -> Vec<(i64, String, String)> {
    let mut images = media::list(&state.pool).await;
    images.reverse();
    images
        .into_iter()
        .map(|image| (image.id, image.filename, image.original_name))
        .collect()
}

/// The WordPress export file for the whole site.
pub async fn wordpress_file(state: &AppState) -> String {
    let site = settings::load(&state.pool).await;
    let base = state.config.base_url.trim_end_matches('/');
    let posts = all_posts(state).await;
    let images = all_images(state).await;
    let people = users::list(&state.pool).await;
    let post_ids: Vec<i64> = posts.iter().map(|p| p.id).collect();
    let tags_by_post = tags::list_for_posts(&state.pool, &post_ids).await;
    let categories_by_post = categories::list_for_posts(&state.pool, &post_ids).await;
    let comments = comments::list_approved(&state.pool).await;
    let logins: HashMap<i64, &str> = people
        .iter()
        .map(|person| (person.id, person.email.as_str()))
        .collect();
    // Images get ids after the posts', so the two never clash.
    let first_image_id = post_ids.iter().max().copied().unwrap_or(0) + 1;
    let image_ids: HashMap<String, i64> = images
        .iter()
        .map(|(id, filename, _)| (format!("/uploads/{filename}"), first_image_id + id))
        .collect();

    let mut xml = String::new();
    push_channel(&mut xml, &site, base);
    for person in &people {
        push_author(&mut xml, person);
    }
    for post in &posts {
        let login = post
            .author_id
            .and_then(|id| logins.get(&id))
            .copied()
            .unwrap_or_default();
        let html = crate::content::render(state, &post.content).await;
        xml.push_str("<item>\n");
        push_post(&mut xml, post, &html, login, &site, base);
        for category in categories_by_post.get(&post.id).into_iter().flatten() {
            push_term(&mut xml, "category", &category.slug, &category.name);
        }
        for tag in tags_by_post.get(&post.id).into_iter().flatten() {
            push_term(&mut xml, "post_tag", &tag.slug, &tag.name);
        }
        if let Some(image_id) = post.cover_image.as_ref().and_then(|c| image_ids.get(c)) {
            xml.push_str(&format!(
                "<wp:postmeta><wp:meta_key>_thumbnail_id</wp:meta_key><wp:meta_value>{image_id}</wp:meta_value></wp:postmeta>\n"
            ));
        }
        for comment in comments.iter().filter(|c| c.post_id == post.id) {
            push_comment(&mut xml, comment, site.timezone);
        }
        xml.push_str("</item>\n");
    }
    // The images, as WordPress's "attachments": its importer downloads these.
    for (id, filename, original_name) in &images {
        let url = format!("{base}/uploads/{filename}");
        xml.push_str(&format!(
            "<item>\n<title>{}</title>\n<wp:post_id>{}</wp:post_id>\n<wp:post_name>{}</wp:post_name>\n<wp:status>inherit</wp:status>\n<wp:post_type>attachment</wp:post_type>\n<wp:attachment_url>{}</wp:attachment_url>\n</item>\n",
            cdata(original_name),
            first_image_id + id,
            cdata(&crate::content::text::slugify(original_name)),
            cdata(&url),
        ));
    }
    xml.push_str("</channel>\n</rss>\n");
    xml
}

/// The start of the file: the site itself.
fn push_channel(xml: &mut String, site: &Settings, base: &str) {
    xml.push_str(r#"<?xml version="1.0" encoding="UTF-8" ?>
<rss version="2.0" xmlns:excerpt="http://wordpress.org/export/1.2/excerpt/" xmlns:content="http://purl.org/rss/1.0/modules/content/" xmlns:wfw="http://wellformedweb.org/CommentAPI/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:wp="http://wordpress.org/export/1.2/">
<channel>
"#);
    xml.push_str(&format!(
        "<title>{}</title>\n<link>{}</link>\n<description>{}</description>\n<language>{}</language>\n",
        escape_html(&site.blog_name),
        escape_html(base),
        escape_html(&site.blog_description),
        site.language.code(),
    ));
    xml.push_str(&format!(
        "<wp:wxr_version>1.2</wp:wxr_version>\n<wp:base_site_url>{0}</wp:base_site_url>\n<wp:base_blog_url>{0}</wp:base_blog_url>\n",
        escape_html(base)
    ));
}

fn push_author(xml: &mut String, person: &Person) {
    let (id, email, name) = (person.id, &person.email, &person.name);
    xml.push_str(&format!(
            "<wp:author><wp:author_id>{id}</wp:author_id><wp:author_login>{}</wp:author_login><wp:author_email>{}</wp:author_email><wp:author_display_name>{}</wp:author_display_name></wp:author>\n",
            cdata(email),
            cdata(email),
            cdata(name),
        ));
}

/// A post's own fields. `html` is its text, `login` its author's.
fn push_post(
    xml: &mut String,
    post: &ExportedPost,
    html: &str,
    login: &str,
    site: &Settings,
    base: &str,
) {
    let path = crate::server::routes::post_path(&post.slug, post.is_page);
    let (date_utc, date_local, date_rss) = dates(&post.published_at, site.timezone);
    let status = match post.status.as_str() {
        "draft" => "draft",
        "scheduled" => "future",
        _ => "publish",
    };
    xml.push_str(&format!(
            "<title>{}</title>\n<link>{}</link>\n<pubDate>{date_rss}</pubDate>\n<dc:creator>{}</dc:creator>\n<guid isPermaLink=\"false\">{}/?p={}</guid>\n",
            escape_html(&post.title),
            escape_html(&format!("{base}{path}")),
            cdata(login),
            escape_html(base),
            post.id,
        ));
    xml.push_str(&format!(
        "<content:encoded>{}</content:encoded>\n<excerpt:encoded>{}</excerpt:encoded>\n",
        cdata(&with_absolute_image_urls(html, base)),
        cdata(&post.summary),
    ));
    xml.push_str(&format!(
            "<wp:post_id>{}</wp:post_id>\n<wp:post_date>{date_local}</wp:post_date>\n<wp:post_date_gmt>{date_utc}</wp:post_date_gmt>\n<wp:comment_status>open</wp:comment_status>\n<wp:ping_status>closed</wp:ping_status>\n<wp:post_name>{}</wp:post_name>\n<wp:status>{status}</wp:status>\n<wp:post_parent>0</wp:post_parent>\n<wp:menu_order>0</wp:menu_order>\n<wp:post_type>{}</wp:post_type>\n<wp:post_password></wp:post_password>\n<wp:is_sticky>{}</wp:is_sticky>\n",
            post.id,
            cdata(&post.slug),
            if post.is_page { "page" } else { "post" },
            i32::from(site.pinned_post == Some(post.id)),
        ));
    if let Some(updated_at) = &post.updated_at {
        let (date_utc, date_local, _) = dates(updated_at, site.timezone);
        xml.push_str(&format!(
                "<wp:post_modified>{date_local}</wp:post_modified>\n<wp:post_modified_gmt>{date_utc}</wp:post_modified_gmt>\n"
            ));
    }
}

/// A category (`domain` is `category`) or a tag (`post_tag`) of a post.
fn push_term(xml: &mut String, domain: &str, slug: &str, name: &str) {
    xml.push_str(&format!(
        "<category domain=\"{domain}\" nicename=\"{}\">{}</category>\n",
        escape_html(slug),
        cdata(name)
    ));
}

fn push_comment(xml: &mut String, comment: &Comment, tz: chrono_tz::Tz) {
    let (date_utc, date_local, _) = dates(&comment.created_at, tz);
    xml.push_str(&format!(
                "<wp:comment><wp:comment_id>{}</wp:comment_id><wp:comment_author>{}</wp:comment_author><wp:comment_author_email>{}</wp:comment_author_email><wp:comment_date>{date_local}</wp:comment_date><wp:comment_date_gmt>{date_utc}</wp:comment_date_gmt><wp:comment_content>{}</wp:comment_content><wp:comment_approved>1</wp:comment_approved><wp:comment_type>comment</wp:comment_type><wp:comment_parent>{}</wp:comment_parent></wp:comment>\n",
                comment.id,
                cdata(&comment.author_name),
                cdata(&comment.author_email),
                cdata(&comment.content),
                comment.parent_id.unwrap_or(0),
            ));
}

/// Text inside `<![CDATA[...]]>`, which keeps HTML as it is. The one thing
/// it can't hold, `]]>`, is split across two sections.
fn cdata(text: &str) -> String {
    format!("<![CDATA[{}]]>", text.replace("]]>", "]]]]><![CDATA[>"))
}

/// HTML with this site's image addresses written in full
/// (`/uploads/a.jpg` → `https://example.com/uploads/a.jpg`), so they still
/// work from another site.
fn with_absolute_image_urls(html: &str, base: &str) -> String {
    html.replace("\"/uploads/", &format!("\"{base}/uploads/"))
        .replace(", /uploads/", &format!(", {base}/uploads/"))
}

/// A stored date (UTC) as WordPress writes it: in UTC, in the site's time
/// zone, and for RSS.
fn dates(utc: &str, tz: chrono_tz::Tz) -> (String, String, String) {
    let parsed = NaiveDateTime::parse_from_str(utc, "%Y-%m-%d %H:%M:%S")
        .unwrap_or_else(|_| chrono::Utc::now().naive_utc());
    let local = tz.from_utc_datetime(&parsed);
    (
        parsed.format("%Y-%m-%d %H:%M:%S").to_string(),
        local.format("%Y-%m-%d %H:%M:%S").to_string(),
        chrono::Utc.from_utc_datetime(&parsed).to_rfc2822(),
    )
}

/// The front matter at the top of a Markdown file: the title, date,
/// categories, tags and so on, in the form Hugo, Jekyll and most Markdown tools read. Values are
/// written as JSON strings, which those tools read too, so quotes and
/// colons in a title are safe.
fn front_matter(post: &ExportedPost, category_names: &[String], tag_names: &[String]) -> String {
    let quote = |text: &str| serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into());
    let iso = |date: &str| {
        NaiveDateTime::parse_from_str(date, "%Y-%m-%d %H:%M:%S")
            .map(|d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string())
            .unwrap_or_default()
    };
    let mut out = format!(
        "---\ntitle: {}\ndate: {}\n",
        quote(&post.title),
        iso(&post.published_at)
    );
    if let Some(updated_at) = &post.updated_at {
        out.push_str(&format!("lastmod: {}\n", iso(updated_at)));
    }
    if post.status == "draft" {
        out.push_str("draft: true\n");
    }
    for (key, names) in [("categories", category_names), ("tags", tag_names)] {
        if !names.is_empty() {
            let list: Vec<String> = names.iter().map(|name| quote(name)).collect();
            out.push_str(&format!("{key}: [{}]\n", list.join(", ")));
        }
    }
    if !post.summary.is_empty() {
        out.push_str(&format!("description: {}\n", quote(&post.summary)));
    }
    if let Some(cover) = &post.cover_image {
        out.push_str(&format!("cover: {}\n", quote(cover)));
    }
    out.push_str("---\n\n");
    out
}

/// Write the Markdown .zip at `archive`: `posts/<address>.md`,
/// `pages/<address>.md` and the images in `uploads/`, so `/uploads/...`
/// addresses in the posts keep working when the folder is served as is.
pub async fn write_markdown_archive(state: &AppState, archive: &Path) -> std::io::Result<()> {
    let posts = all_posts(state).await;
    let post_ids: Vec<i64> = posts.iter().map(|p| p.id).collect();
    let tags_by_post = tags::list_for_posts(&state.pool, &post_ids).await;
    let categories_by_post = categories::list_for_posts(&state.pool, &post_ids).await;
    let files: Vec<(String, String)> = posts
        .iter()
        .map(|post| {
            let tag_names: Vec<String> = tags_by_post
                .get(&post.id)
                .into_iter()
                .flatten()
                .map(|t| t.name.clone())
                .collect();
            let category_names: Vec<String> = categories_by_post
                .get(&post.id)
                .into_iter()
                .flatten()
                .map(|c| c.name.clone())
                .collect();
            let folder = if post.is_page { "pages" } else { "posts" };
            let front = front_matter(post, &category_names, &tag_names);
            let text = format!("{front}{}\n", post.content.trim());
            (format!("{folder}/{}.md", post.slug), text)
        })
        .collect();
    let uploads = state
        .config
        .folder
        .join(crate::services::images::UPLOAD_DIR);
    let images: Vec<String> = all_images(state)
        .await
        .into_iter()
        .map(|(_, f, _)| f)
        .collect();
    let archive = archive.to_path_buf();
    tokio::task::spawn_blocking(move || write_zip(&archive, &files, &uploads, &images)).await?
}

fn write_zip(
    archive: &Path,
    files: &[(String, String)],
    uploads: &Path,
    images: &[String],
) -> std::io::Result<()> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let file = std::fs::File::create(archive)?;
    let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
    // Text is small and compresses well; images are already compressed.
    let text = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, content) in files {
        zip.start_file(name.as_str(), text)?;
        zip.write_all(content.as_bytes())?;
    }
    for name in images {
        let Ok(mut source) = std::fs::File::open(uploads.join(name)) else {
            continue; // a file deleted by hand: the rest still goes out
        };
        zip.start_file(format!("uploads/{name}"), stored)?;
        std::io::copy(&mut source, &mut zip)?;
    }
    zip.finish()?.flush()
}
