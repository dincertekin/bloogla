//! Reading a WordPress export file (WordPress: Tools → Export, "All content").
//!
//! The file is XML ("WXR"): the site's name and address, its people, and one
//! `<item>` for every post, page and uploaded image, with their comments.
//! Only what Bloogla uses is read; everything else is skipped.

use quick_xml::Reader;
use quick_xml::events::Event;

use super::ImportError;

/// Everything read from an export file.
#[derive(Debug, Default)]
pub struct Export {
    pub site_title: String,
    /// The old site's address, like `https://ayseskitchen.com`.
    pub site_url: String,
    pub authors: Vec<Author>,
    pub items: Vec<Item>,
}

/// Someone who wrote on the old site.
#[derive(Debug, Default, Clone)]
pub struct Author {
    /// Their WordPress user name; posts name their author by it.
    pub login: String,
    pub email: String,
    pub name: String,
}

/// A post, page or uploaded image ("attachment").
#[derive(Debug, Default, Clone)]
pub struct Item {
    pub wordpress_id: i64,
    pub title: String,
    /// Its address on the old site.
    pub link: String,
    /// `post`, `page`, `attachment`, or others Bloogla skips.
    pub kind: String,
    /// `publish`, `draft`, `future`, `private`, `pending`, `trash`...
    pub status: String,
    /// The last part of its address, as WordPress stored it.
    pub slug: String,
    pub content: String,
    /// WordPress's "excerpt": what lists say about it, when written by hand.
    pub excerpt: String,
    /// In UTC, like `2024-05-01 09:30:00` (`0000-00-00 00:00:00` for drafts).
    pub date_utc: String,
    /// In the old site's time zone.
    pub date_local: String,
    /// The author's WordPress user name.
    pub author_login: String,
    /// Tag names.
    pub tags: Vec<String>,
    /// Category names, without WordPress's "Uncategorized".
    pub categories: Vec<String>,
    /// The cover image: the WordPress id of an attachment item.
    pub cover_id: Option<i64>,
    /// For attachments: where the file is.
    pub attachment_url: String,
    pub comments: Vec<Comment>,
}

/// What a `<category>` element of a post names.
#[derive(Clone, Copy, PartialEq)]
enum Term {
    Category,
    Tag,
}

/// The kind of a `<category>` element, from its `domain`, or `None` for one
/// to skip: post formats, and "Uncategorized", which WordPress gives every
/// post without a category.
fn term_of(start: &quick_xml::events::BytesStart) -> Option<Term> {
    let mut term = None;
    let mut uncategorized = false;
    for attribute in start.attributes().flatten() {
        match (attribute.key.as_ref(), attribute.value.as_ref()) {
            ("domain", "category") => term = Some(Term::Category),
            ("domain", "post_tag") => term = Some(Term::Tag),
            ("nicename", "uncategorized") => uncategorized = true,
            _ => {}
        }
    }
    if term == Some(Term::Category) && uncategorized {
        return None;
    }
    term
}

/// A reader's comment on a post.
#[derive(Debug, Default, Clone)]
pub struct Comment {
    pub wordpress_id: i64,
    /// The comment it answers (0 when it answers none).
    pub parent_id: i64,
    pub author: String,
    pub email: String,
    pub date_utc: String,
    pub content: String,
    /// Approved by the old site (not waiting, not spam).
    pub approved: bool,
    /// Empty for a comment; `pingback` or `trackback` for links from other sites.
    pub kind: String,
}

/// Read an export file. Fails with [`ImportError::NotWordPress`] or
/// [`ImportError::Damaged`].
pub fn read(xml: &[u8]) -> Result<Export, ImportError> {
    let mut reader = Reader::from_reader(xml);
    let mut parser = Parser::default();
    let mut buffer = Vec::new();
    loop {
        let event = reader.read_event_into(&mut buffer).map_err(|_| {
            if parser.is_wordpress {
                ImportError::Damaged
            } else {
                ImportError::NotWordPress
            }
        })?;
        if matches!(event, Event::Eof) {
            break;
        }
        parser.handle(event)?;
        buffer.clear();
    }

    if !parser.is_wordpress {
        return Err(ImportError::NotWordPress);
    }
    if !parser.open.is_empty() {
        return Err(ImportError::Damaged);
    }
    Ok(parser.export)
}

/// What's been read so far, and where in the file we are.
#[derive(Default)]
struct Parser {
    export: Export,
    is_wordpress: bool,
    /// The names of the open elements, outermost first.
    open: Vec<String>,
    /// The text of the element that is open now.
    text: String,
    /// The author, item and comment being read, until their element ends.
    author: Author,
    item: Item,
    comment: Comment,
    /// A `<wp:postmeta>` has a key, then its value.
    meta_key: String,
    /// Inside `<category domain="category">` (a category) or
    /// `domain="post_tag"` (a tag): which list the name goes to.
    in_term: Option<Term>,
}

impl Parser {
    fn handle(&mut self, event: Event) -> Result<(), ImportError> {
        match event {
            Event::Start(start) => {
                let name = start.name().as_ref().to_string();
                if name == "category" {
                    self.in_term = term_of(&start);
                }
                self.open.push(name);
                self.text.clear();
            }
            // The reader already turned the file into text; line endings
            // become `\n` as XML says.
            Event::Text(part) => self.text.push_str(&part.xml10_content()),
            Event::CData(part) => self.text.push_str(&part.into_inner()),
            // `&amp;`, `&#233;`...: XML's way of writing characters.
            Event::GeneralRef(reference) => {
                let character = match reference.resolve_char_ref() {
                    Ok(Some(character)) => Some(character),
                    _ => named_character(&reference),
                };
                self.text.extend(character);
            }
            Event::End(_) => {
                let name = self.open.pop().ok_or(ImportError::Damaged)?;
                let value = std::mem::take(&mut self.text);
                self.close(&name, value);
            }
            _ => {}
        }
        Ok(())
    }

    fn is_inside(&self, parent: &str) -> bool {
        self.open.iter().any(|name| name == parent)
    }

    /// The element `name` ended; `value` is the text it held.
    fn close(&mut self, name: &str, value: String) {
        match name {
            "wp:wxr_version" => self.is_wordpress = true,

            // The site, directly inside <channel>.
            "title" if self.open.len() == 2 => self.export.site_title = value.trim().into(),
            "link" if self.open.len() == 2 && self.export.site_url.is_empty() => {
                self.export.site_url = value.trim().into();
            }
            "wp:base_blog_url" => self.export.site_url = value.trim().into(),

            // People.
            "wp:author_login" => self.author.login = value.trim().into(),
            "wp:author_email" => self.author.email = value.trim().into(),
            "wp:author_display_name" => self.author.name = value.trim().into(),
            "wp:author" => self.export.authors.push(std::mem::take(&mut self.author)),

            // A comment, inside an item.
            "wp:comment_id" => self.comment.wordpress_id = value.trim().parse().unwrap_or(0),
            "wp:comment_parent" => self.comment.parent_id = value.trim().parse().unwrap_or(0),
            "wp:comment_author" => self.comment.author = value.trim().into(),
            "wp:comment_author_email" => self.comment.email = value.trim().into(),
            "wp:comment_date_gmt" => self.comment.date_utc = value.trim().into(),
            "wp:comment_content" => self.comment.content = value,
            "wp:comment_approved" => self.comment.approved = value.trim() == "1",
            "wp:comment_type" => self.comment.kind = value.trim().into(),
            "wp:comment" => self.item.comments.push(std::mem::take(&mut self.comment)),

            // Extra values on an item; only the cover image is used.
            "wp:meta_key" => self.meta_key = value.trim().into(),
            "wp:meta_value" if self.meta_key == "_thumbnail_id" => {
                self.item.cover_id = value.trim().parse().ok();
            }

            // The item itself.
            "title" if self.is_inside("item") => self.item.title = value.trim().into(),
            "link" if self.is_inside("item") => self.item.link = value.trim().into(),
            "wp:post_id" => self.item.wordpress_id = value.trim().parse().unwrap_or(0),
            "wp:post_type" => self.item.kind = value.trim().into(),
            "wp:status" => self.item.status = value.trim().into(),
            "wp:post_name" => self.item.slug = value.trim().into(),
            "content:encoded" => self.item.content = value,
            "excerpt:encoded" => self.item.excerpt = value,
            "wp:post_date_gmt" => self.item.date_utc = value.trim().into(),
            "wp:post_date" => self.item.date_local = value.trim().into(),
            "dc:creator" => self.item.author_login = value.trim().into(),
            "wp:attachment_url" => self.item.attachment_url = value.trim().into(),
            "category" if self.in_term.is_some() => {
                let list = match self.in_term.take() {
                    Some(Term::Category) => &mut self.item.categories,
                    _ => &mut self.item.tags,
                };
                let name = value.trim().to_string();
                if !name.is_empty() && !list.contains(&name) {
                    list.push(name);
                }
            }
            "item" => self.export.items.push(std::mem::take(&mut self.item)),
            _ => {}
        }
    }
}

/// XML's five named characters.
fn named_character(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => None,
    }
}

/// Remove the block editor's markers (`<!-- wp:paragraph -->`), which only
/// WordPress understands, so the post reads cleanly in Bloogla's editor.
pub fn strip_block_markers(content: &str) -> String {
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    loop {
        let marker = [rest.find("<!-- wp:"), rest.find("<!-- /wp:")]
            .into_iter()
            .flatten()
            .min();
        let Some(start) = marker else { break };
        let Some(length) = rest[start..].find("-->") else {
            break;
        };
        out.push_str(&rest[..start]);
        rest = &rest[start + length + 3..];
    }
    out.push_str(rest);

    // Removed markers leave runs of blank lines; keep one.
    let mut tidy = String::with_capacity(out.len());
    let mut blank_lines = 0;
    for line in out.lines() {
        if line.trim().is_empty() {
            blank_lines += 1;
            if blank_lines > 1 {
                continue;
            }
        } else {
            blank_lines = 0;
        }
        tidy.push_str(line);
        tidy.push('\n');
    }
    tidy.trim().to_string()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A small export, written like WordPress writes it.
    pub const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>
<rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/"
    xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:wp="http://wordpress.org/export/1.2/">
<channel>
    <title>Ayşe&#039;s Kitchen</title>
    <link>https://ayseskitchen.com</link>
    <wp:wxr_version>1.2</wp:wxr_version>
    <wp:base_blog_url>https://ayseskitchen.com</wp:base_blog_url>
    <wp:author><wp:author_login><![CDATA[ayse]]></wp:author_login><wp:author_email><![CDATA[ayse@example.com]]></wp:author_email><wp:author_display_name><![CDATA[Ayşe Yılmaz]]></wp:author_display_name></wp:author>
    <item>
        <title><![CDATA[Lemon & honey cake]]></title>
        <link>https://ayseskitchen.com/2024/05/lemon-cake/</link>
        <dc:creator><![CDATA[ayse]]></dc:creator>
        <content:encoded><![CDATA[<!-- wp:paragraph -->
<p>Bake it.</p>
<!-- /wp:paragraph -->]]></content:encoded>
        <wp:post_id>12</wp:post_id>
        <wp:post_date_gmt><![CDATA[2024-05-01 09:30:00]]></wp:post_date_gmt>
        <wp:post_name><![CDATA[lemon-cake]]></wp:post_name>
        <wp:status><![CDATA[publish]]></wp:status>
        <wp:post_type><![CDATA[post]]></wp:post_type>
        <category domain="category" nicename="uncategorized"><![CDATA[Uncategorized]]></category>
        <category domain="category" nicename="desserts"><![CDATA[Desserts]]></category>
        <category domain="post_tag" nicename="a-b">A &amp; B</category>
        <category domain="post_format" nicename="post-format-aside"><![CDATA[Aside]]></category>
        <wp:postmeta><wp:meta_key><![CDATA[_thumbnail_id]]></wp:meta_key><wp:meta_value><![CDATA[30]]></wp:meta_value></wp:postmeta>
        <wp:comment>
            <wp:comment_author><![CDATA[Reader]]></wp:comment_author>
            <wp:comment_date_gmt><![CDATA[2024-05-02 10:00:00]]></wp:comment_date_gmt>
            <wp:comment_content><![CDATA[Lovely!]]></wp:comment_content>
            <wp:comment_approved><![CDATA[1]]></wp:comment_approved>
            <wp:comment_type><![CDATA[comment]]></wp:comment_type>
        </wp:comment>
    </item>
    <item>
        <title>cake.jpg</title>
        <wp:post_id>30</wp:post_id>
        <wp:post_type><![CDATA[attachment]]></wp:post_type>
        <wp:attachment_url><![CDATA[https://ayseskitchen.com/wp-content/uploads/2024/05/cake.jpg]]></wp:attachment_url>
    </item>
</channel>
</rss>"#;

    #[test]
    fn reads_the_site_people_posts_and_comments() {
        let export = read(SAMPLE.as_bytes()).unwrap();
        assert_eq!(export.site_title, "Ayşe's Kitchen");
        assert_eq!(export.site_url, "https://ayseskitchen.com");
        assert_eq!(export.authors.len(), 1);
        assert_eq!(export.authors[0].email, "ayse@example.com");
        assert_eq!(export.authors[0].name, "Ayşe Yılmaz");

        let post = &export.items[0];
        assert_eq!(post.title, "Lemon & honey cake");
        assert_eq!(post.kind, "post");
        assert_eq!(post.status, "publish");
        assert_eq!(post.slug, "lemon-cake");
        assert_eq!(post.date_utc, "2024-05-01 09:30:00");
        assert_eq!(post.author_login, "ayse");
        // Categories and tags apart; post formats are neither, and every
        // post's "Uncategorized" is left out.
        assert_eq!(post.categories, ["Desserts"]);
        assert_eq!(post.tags, ["A & B"]);
        assert_eq!(post.cover_id, Some(30));
        assert_eq!(post.comments.len(), 1);
        assert!(post.comments[0].approved);
        assert_eq!(post.comments[0].content, "Lovely!");
        assert_eq!(strip_block_markers(&post.content), "<p>Bake it.</p>");

        let image = &export.items[1];
        assert_eq!(image.kind, "attachment");
        assert!(image.attachment_url.ends_with("/2024/05/cake.jpg"));
    }

    #[test]
    fn other_files_are_refused_with_a_clear_message() {
        assert_eq!(
            read(b"<html><body>Hi</body></html>").unwrap_err(),
            ImportError::NotWordPress
        );
        assert_eq!(
            read(b"not xml at all <<<").unwrap_err(),
            ImportError::NotWordPress
        );
        assert_eq!(read(b"").unwrap_err(), ImportError::NotWordPress);
        // A real export, cut off in the middle.
        let cut = &SAMPLE[..SAMPLE.len() / 2];
        assert_eq!(read(cut.as_bytes()).unwrap_err(), ImportError::Damaged);
    }
}
