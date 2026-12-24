//! The SEO block every public page puts in `<head>`: description, canonical
//! link, Open Graph and Twitter cards, feed links and JSON-LD structured data.

use super::text::{escape_html, to_iso8601};

use serde_json::json;

/// Bloogla's logo, the icon of sites that haven't chosen one (Settings →
/// Site), and of the admin panel's sign-in and setup pages. The PNG is for
/// phones' home screens and for `/favicon.ico`.
pub const DEFAULT_ICON: &str = "/static/img/logo.svg";
pub const DEFAULT_ICON_PNG: &str = "/static/img/logo-180.png";

/// What a public page represents, for Open Graph and JSON-LD.
pub enum SeoKind<'a> {
    Website,
    Post {
        published_at: &'a str,
        /// When it was marked as updated, if it was.
        updated_at: Option<&'a str>,
        tags: Vec<&'a str>,
        /// The writer, when it differs from the site's publisher.
        author: Option<&'a str>,
        /// Address of the writer's page on this site.
        author_url: Option<&'a str>,
    },
}

/// Per-page metadata rendered into `<head>` by [`render_head`].
pub struct SeoMeta<'a> {
    pub title: &'a str,
    pub description: &'a str,
    /// Absolute URL of the canonical version of this page.
    pub canonical_url: &'a str,
    /// Image URL; relative paths are resolved against the base URL.
    pub image: Option<&'a str>,
    pub kind: SeoKind<'a>,
    pub noindex: bool,
}

/// Site-wide values shared by every page.
pub struct SiteInfo<'a> {
    pub name: &'a str,
    pub base_url: &'a str,
    pub publisher_type: &'a str,
    pub publisher_name: &'a str,
    /// Favicon URL, if one is set.
    pub icon: Option<&'a str>,
    /// A news site: posts are `NewsArticle`s (for Google News), not
    /// `BlogPosting`s.
    pub news: bool,
}

/// Build the SEO `<head>` block: description, canonical link, Open Graph,
/// Twitter card, RSS discovery link and JSON-LD structured data.
///
/// Themes include it with `{{ seo_head | safe }}`.
pub fn render_head(meta: &SeoMeta, site: &SiteInfo) -> String {
    let image = meta.image.map(|img| absolute_url(img, site.base_url));
    let og_type = match meta.kind {
        SeoKind::Website => "website",
        SeoKind::Post { .. } => "article",
    };

    let mut head = String::new();
    let mut tag = |line: String| {
        head.push_str(&line);
        head.push('\n');
    };

    // Tells tools that count blog engines that this site runs Bloogla.
    // Without the version, so nobody can spot sites that missed an update.
    tag(r#"<meta name="generator" content="Bloogla">"#.to_string());
    if !meta.description.is_empty() {
        tag(format!(
            r#"<meta name="description" content="{}">"#,
            escape_html(meta.description)
        ));
    }
    if let Some(icon) = site.icon {
        tag(format!(r#"<link rel="icon" href="{}">"#, escape_html(icon)));
        tag(format!(
            r#"<link rel="apple-touch-icon" href="{}">"#,
            escape_html(icon)
        ));
    } else {
        // No icon chosen: Bloogla's own (a handwritten B), from this site.
        tag(format!(
            r#"<link rel="icon" href="{DEFAULT_ICON}" type="image/svg+xml">"#
        ));
        tag(format!(
            r#"<link rel="apple-touch-icon" href="{DEFAULT_ICON_PNG}">"#
        ));
    }
    if meta.noindex {
        tag(r#"<meta name="robots" content="noindex">"#.to_string());
    } else {
        // Google may show the cover large, not only as a small square.
        tag(r#"<meta name="robots" content="max-image-preview:large">"#.to_string());
    }
    tag(format!(
        r#"<link rel="canonical" href="{}">"#,
        escape_html(meta.canonical_url)
    ));
    tag(format!(
        r#"<link rel="alternate" type="application/rss+xml" title="{}" href="{}/rss.xml">"#,
        escape_html(site.name),
        escape_html(site.base_url)
    ));

    for (property, value) in [
        ("og:site_name", site.name),
        ("og:type", og_type),
        ("og:title", meta.title),
        ("og:description", meta.description),
        ("og:url", meta.canonical_url),
    ] {
        if !value.is_empty() {
            tag(format!(
                r#"<meta property="{property}" content="{}">"#,
                escape_html(value)
            ));
        }
    }
    if let Some(ref img) = image {
        tag(format!(
            r#"<meta property="og:image" content="{}">"#,
            escape_html(img)
        ));
    }
    if let SeoKind::Post {
        published_at,
        updated_at,
        ref tags,
        ..
    } = meta.kind
    {
        tag(format!(
            r#"<meta property="article:published_time" content="{}">"#,
            escape_html(&to_iso8601(published_at))
        ));
        if let Some(updated_at) = updated_at {
            tag(format!(
                r#"<meta property="article:modified_time" content="{}">"#,
                escape_html(&to_iso8601(updated_at))
            ));
        }
        for t in tags {
            tag(format!(
                r#"<meta property="article:tag" content="{}">"#,
                escape_html(t)
            ));
        }
    }
    tag(format!(
        r#"<meta name="twitter:card" content="{}">"#,
        if image.is_some() {
            "summary_large_image"
        } else {
            "summary"
        }
    ));

    let publisher_type = match site.publisher_type {
        "Organization" => "Organization",
        _ => "Person",
    };
    let publisher = json!({ "@type": publisher_type, "name": site.publisher_name });
    let image_json = image
        .as_deref()
        .map_or(serde_json::Value::Null, |i| json!(i));
    let structured = match meta.kind {
        SeoKind::Website => json!({
            "@context": "https://schema.org",
            "@type": "WebSite",
            "name": site.name,
            "url": site.base_url,
            "description": meta.description,
            "publisher": publisher,
        }),
        SeoKind::Post {
            published_at,
            updated_at,
            ref tags,
            author,
            author_url,
        } => json!({
            "@context": "https://schema.org",
            "@type": if site.news { "NewsArticle" } else { "BlogPosting" },
            "headline": meta.title,
            "description": meta.description,
            "url": meta.canonical_url,
            "mainEntityOfPage": meta.canonical_url,
            "datePublished": to_iso8601(published_at),
            "dateModified": updated_at.map(to_iso8601),
            "image": image_json,
            "keywords": tags.join(", "),
            "author": author.map_or(publisher.clone(), |name| without_empty_fields(json!({
                "@type": "Person",
                "name": name,
                "url": author_url.map(|url| absolute_url(url, site.base_url)),
            }))),
            "publisher": publisher,
        }),
    };
    let structured = without_empty_fields(structured);
    // `</` inside a JSON string could close the <script> element early.
    let structured = structured.to_string().replace("</", "<\\/");
    tag(format!(
        r#"<script type="application/ld+json">{structured}</script>"#
    ));

    head
}

/// Drop `null` and empty-string fields so structured data only states what is known.
fn without_empty_fields(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.into_iter()
                .filter(|(_, v)| !v.is_null() && v.as_str() != Some(""))
                .collect(),
        ),
        other => other,
    }
}

/// Resolve a root-relative URL (e.g. `/uploads/a.jpg`) against the site's base URL.
pub fn absolute_url(url: &str, base_url: &str) -> String {
    if url.starts_with('/') && !url.starts_with("//") {
        format!("{base_url}{url}")
    } else {
        url.to_string()
    }
}

// ---- Code the owner adds to every page (Settings → Code & ads) ----

/// The longest code for every page kept (room for an analytics, an ads and
/// a consent snippet together).
const MAX_HEAD_CODE: usize = 20_000;

/// Shown when the code is longer than [`MAX_HEAD_CODE`].
pub const HEAD_CODE_TOO_LONG: &str = "This code is too long. It can have up to 20,000 characters.";
/// Shown when the code has something other than the tags allowed.
pub const HEAD_CODE_ONLY_TAGS: &str = "Only meta, link and script tags can go here.";
/// Shown for a script, or a link that loads from another site, while the
/// owner hasn't allowed code from other sites.
pub const HEAD_CODE_OUTSIDE: &str = "This code loads from another site or runs a script. To use it, turn on \"Allow code that loads from other sites\" first.";
/// Shown for an address that isn't https://.
pub const HEAD_CODE_HTTPS: &str =
    "Code from other sites needs an address that starts with https://.";
/// Shown for a meta tag that changes how pages behave.
pub const HEAD_CODE_HTTP_EQUIV: &str =
    "A meta tag with http-equiv changes how your site works, so it can't be added.";

/// Check the code someone pasted for every page, and give it back written
/// out cleanly, one tag per line.
///
/// Without `allow_outside_code` only `<meta>` and some `<link>` tags are
/// kept: the ones services ask for to prove a site is yours (Google, Bing,
/// Pinterest, Mastodon), so nothing runs code or loads from other sites.
/// With it (the owner's choice, for analytics or ads), `<script>` tags and
/// any `<link>` are kept too, as long as what they load comes over https://.
pub fn check_head_code(input: &str, allow_outside_code: bool) -> Result<String, &'static str> {
    let mut rest = input.trim();
    if rest.len() > MAX_HEAD_CODE {
        return Err(HEAD_CODE_TOO_LONG);
    }
    let mut tags = Vec::new();
    while !rest.is_empty() {
        // Comments (services' snippets start with one, like
        // `<!-- Google tag (gtag.js) -->`) are left out.
        if let Some(comment) = rest.strip_prefix("<!--") {
            let end = comment.find("-->").ok_or(HEAD_CODE_ONLY_TAGS)?;
            rest = comment[end + 3..].trim_start();
            continue;
        }
        let (name, attributes, after) = read_tag(rest).ok_or(HEAD_CODE_ONLY_TAGS)?;
        rest = after;
        let value = |wanted: &str| {
            attributes
                .iter()
                .find(|(name, _)| name == wanted)
                .map(|(_, value)| value.as_str())
        };
        // Code from another site must come over https:// (`javascript:`
        // addresses and plain http:// are refused).
        let https_only = |address: Option<&str>| match address {
            Some(address) if !address.starts_with("https://") => Err(HEAD_CODE_HTTPS),
            _ => Ok(()),
        };
        // What's between <script> and </script>, for inline scripts.
        let mut script_body = None;
        match name.as_str() {
            "meta" if value("http-equiv").is_some() => return Err(HEAD_CODE_HTTP_EQUIV),
            "meta" => {}
            "link" => {
                let rel = value("rel").unwrap_or_default().to_lowercase();
                if rel.is_empty() {
                    return Err(HEAD_CODE_ONLY_TAGS);
                }
                // These only name the site's own pages and profiles.
                let own_rel = rel
                    .split_whitespace()
                    .all(|r| matches!(r, "me" | "author" | "alternate"));
                if !own_rel && !allow_outside_code {
                    return Err(HEAD_CODE_OUTSIDE);
                }
                https_only(Some(value("href").unwrap_or_default()))?;
            }
            "script" if !allow_outside_code => return Err(HEAD_CODE_OUTSIDE),
            "script" => {
                https_only(value("src"))?;
                // The script ends at the first </script>. `to_ascii_lowercase`
                // keeps every byte where it was, so the position fits `rest`.
                let end = rest
                    .to_ascii_lowercase()
                    .find("</script")
                    .ok_or(HEAD_CODE_ONLY_TAGS)?;
                let close = rest[end..].find('>').ok_or(HEAD_CODE_ONLY_TAGS)?;
                script_body = Some(rest[..end].trim().to_string());
                rest = &rest[end + close + 1..];
            }
            _ => return Err(HEAD_CODE_ONLY_TAGS),
        }
        // Events like onload="..." would run code outside a script tag.
        if attributes.iter().any(|(name, _)| name.starts_with("on")) {
            return Err(HEAD_CODE_ONLY_TAGS);
        }
        let written: String = attributes
            .iter()
            .map(|(name, value)| format!(" {name}=\"{}\"", escape_html(value)))
            .collect();
        match script_body {
            Some(body) => tags.push(format!("<{name}{written}>{body}</{name}>")),
            None => tags.push(format!("<{name}{written}>")),
        }
        rest = rest.trim_start();
    }
    Ok(tags.join("\n"))
}

/// A tag's attributes: `(name, value)`, names in lowercase.
type Attributes = Vec<(String, String)>;

/// Read one tag at the start of `text`: its name, its attributes and the
/// text after it. `None` if it isn't a tag.
fn read_tag(text: &str) -> Option<(String, Attributes, &str)> {
    let inside = text.strip_prefix('<')?;
    let name_end = inside
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(inside.len());
    let name = inside[..name_end].to_ascii_lowercase();
    if name.is_empty() {
        return None;
    }
    let mut rest = &inside[name_end..];
    let mut attributes = Vec::new();
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("/>").or_else(|| rest.strip_prefix('>')) {
            return Some((name, attributes, after));
        }
        let attribute_end =
            rest.find(|c: char| c.is_whitespace() || matches!(c, '=' | '>' | '/'))?;
        let attribute = rest[..attribute_end].to_ascii_lowercase();
        if attribute.is_empty()
            || !attribute
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | ':' | '_'))
        {
            return None;
        }
        rest = rest[attribute_end..].trim_start();
        let mut value = String::new();
        if let Some(after_equals) = rest.strip_prefix('=') {
            let after_equals = after_equals.trim_start();
            let quote = after_equals.chars().next()?;
            if quote == '"' || quote == '\'' {
                let end = after_equals[1..].find(quote)?;
                value = after_equals[1..=end].to_string();
                rest = &after_equals[end + 2..];
            } else {
                let end = after_equals
                    .find(|c: char| c.is_whitespace() || c == '>')
                    .unwrap_or(after_equals.len());
                value = after_equals[..end].to_string();
                rest = &after_equals[end..];
            }
        }
        attributes.push((attribute, value));
    }
}

#[cfg(test)]
mod head_code_tests {
    use super::*;

    #[test]
    fn keeps_verification_tags_written_cleanly() {
        let pasted = "  <meta name=\"google-site-verification\" content=\"x7Gm\" />\n<META name='msvalidate.01' content=ABC>\n<link rel=\"me\" href=\"https://mastodon.social/@ayse\">  ";
        let clean = "<meta name=\"google-site-verification\" content=\"x7Gm\">\n<meta name=\"msvalidate.01\" content=\"ABC\">\n<link rel=\"me\" href=\"https://mastodon.social/@ayse\">";
        for allow_outside_code in [false, true] {
            assert_eq!(check_head_code(pasted, allow_outside_code).unwrap(), clean);
            assert_eq!(check_head_code("   ", allow_outside_code).unwrap(), "");
        }
    }

    #[test]
    fn without_permission_refuses_anything_that_runs_or_loads() {
        for pasted in [
            "<script>alert(1)</script>",
            "<script src=\"https://tracker.example/t.js\"></script>",
            "<link rel=\"stylesheet\" href=\"https://cdn.example/a.css\">",
            "<link rel=\"preload\" href=\"https://a.example/font.woff2\">",
        ] {
            assert_eq!(
                check_head_code(pasted, false),
                Err(HEAD_CODE_OUTSIDE),
                "{pasted}"
            );
        }
        assert_eq!(
            check_head_code("<link rel=\"me\" href=\"javascript:alert(1)\">", false),
            Err(HEAD_CODE_HTTPS)
        );
    }

    #[test]
    fn with_permission_keeps_analytics_and_ads_code() {
        let pasted = r#"<!-- Google tag (gtag.js) -->
<script async src="https://www.googletagmanager.com/gtag/js?id=G-ABC123"></script>
<script>
  window.dataLayer = window.dataLayer || [];
  function gtag(){dataLayer.push(arguments);}
  gtag('js', new Date());
  gtag('config', 'G-ABC123');
</SCRIPT >
<script async src="https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js?client=ca-pub-1" crossorigin="anonymous"></script>
<link rel="preconnect" href="https://fonts.example">"#;
        let kept = check_head_code(pasted, true).unwrap();
        assert_eq!(
            kept,
            "<script async=\"\" src=\"https://www.googletagmanager.com/gtag/js?id=G-ABC123\"></script>\n\
             <script>window.dataLayer = window.dataLayer || [];\n  function gtag(){dataLayer.push(arguments);}\n  gtag('js', new Date());\n  gtag('config', 'G-ABC123');</script>\n\
             <script async=\"\" src=\"https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js?client=ca-pub-1\" crossorigin=\"anonymous\"></script>\n\
             <link rel=\"preconnect\" href=\"https://fonts.example\">"
        );
    }

    #[test]
    fn with_permission_still_refuses_what_could_break_the_page() {
        // What's pasted, then the answer without and with permission.
        for (pasted, without, with) in [
            (
                "<script src=\"http://plain.example/t.js\"></script>",
                HEAD_CODE_OUTSIDE,
                HEAD_CODE_HTTPS,
            ),
            (
                "<link rel=\"stylesheet\" href=\"//cdn.example/a.css\">",
                HEAD_CODE_OUTSIDE,
                HEAD_CODE_HTTPS,
            ),
            (
                "<script>never closed",
                HEAD_CODE_OUTSIDE,
                HEAD_CODE_ONLY_TAGS,
            ),
            (
                "<!-- never closed",
                HEAD_CODE_ONLY_TAGS,
                HEAD_CODE_ONLY_TAGS,
            ),
            (
                "<style>body{display:none}</style>",
                HEAD_CODE_ONLY_TAGS,
                HEAD_CODE_ONLY_TAGS,
            ),
            (
                "<noscript><img src=x></noscript>",
                HEAD_CODE_ONLY_TAGS,
                HEAD_CODE_ONLY_TAGS,
            ),
            ("Some text", HEAD_CODE_ONLY_TAGS, HEAD_CODE_ONLY_TAGS),
            (
                "<meta name=\"a\" content=\"b\" onload=\"alert(1)\">",
                HEAD_CODE_ONLY_TAGS,
                HEAD_CODE_ONLY_TAGS,
            ),
            (
                "<meta name=\"a\" content=\"b\"><img src=x onerror=alert(1)>",
                HEAD_CODE_ONLY_TAGS,
                HEAD_CODE_ONLY_TAGS,
            ),
            (
                "<meta name=\"a\" content=\"unclosed",
                HEAD_CODE_ONLY_TAGS,
                HEAD_CODE_ONLY_TAGS,
            ),
            (
                "<link href=\"https://a.example\">",
                HEAD_CODE_ONLY_TAGS,
                HEAD_CODE_ONLY_TAGS,
            ),
            (
                "<meta http-equiv=\"refresh\" content=\"0;url=https://evil.example\">",
                HEAD_CODE_HTTP_EQUIV,
                HEAD_CODE_HTTP_EQUIV,
            ),
        ] {
            assert_eq!(check_head_code(pasted, false), Err(without), "{pasted}");
            assert_eq!(check_head_code(pasted, true), Err(with), "{pasted}");
        }
        let too_long = "<meta name=\"a\" content=\"b\">".repeat(1000);
        assert_eq!(check_head_code(&too_long, true), Err(HEAD_CODE_TOO_LONG));
        // A quote in a value can't break out of the attribute.
        assert_eq!(
            check_head_code("<meta name='a' content='x\"><script>'>", false).unwrap(),
            "<meta name=\"a\" content=\"x&quot;&gt;&lt;script&gt;\">"
        );
    }
}
