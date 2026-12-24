//! The boxes a theme adds for posts (`shortcodes/<name>.html`), so the editor
//! can show them and give each value a field. Nothing extra to write for
//! theme authors: what a box takes is read from its template.

use std::fs;
use std::path::Path;

/// One box, e.g. `[note "Text" title="…"]`.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeBox {
    pub name: String,
    /// The template shows the texts in quotes (`args`).
    pub has_text: bool,
    /// It goes through the texts one by one, so there can be more of them.
    pub has_lines: bool,
    /// Its `key="value"` settings (`params.key`), in the template's order.
    pub settings: Vec<String>,
}

/// The boxes of the theme in `dir`, by name.
pub fn read(dir: &Path) -> Vec<ThemeBox> {
    let Ok(files) = fs::read_dir(dir.join("shortcodes")) else {
        return Vec::new();
    };
    let mut boxes: Vec<ThemeBox> = files
        .flatten()
        .filter_map(|file| {
            let path = file.path();
            let name = path.file_name()?.to_str()?.strip_suffix(".html")?;
            Some(describe(name, &fs::read_to_string(&path).ok()?))
        })
        .collect();
    boxes.sort_by(|a, b| a.name.cmp(&b.name));
    boxes
}

/// What a box takes, read from its template.
pub fn describe(name: &str, template: &str) -> ThemeBox {
    let code = strip_template_comments(template);
    let mut settings: Vec<String> = Vec::new();
    for after in code.split("params.").skip(1) {
        let key: String = after
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !key.is_empty() && !settings.contains(&key) {
            settings.push(key);
        }
    }
    ThemeBox {
        name: name.to_string(),
        has_text: code.contains("args"),
        has_lines: code.contains(" in args"),
        settings,
    }
}

/// The template without its `{# … #}` comments, which may mention anything.
fn strip_template_comments(template: &str) -> String {
    let mut code = String::new();
    let mut rest = template;
    while let Some(start) = rest.find("{#") {
        code.push_str(&rest[..start]);
        match rest[start..].find("#}") {
            Some(end) => rest = &rest[start + end + 2..],
            None => return code,
        }
    }
    code + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_is_described_by_its_template() {
        let note = describe(
            "note",
            r"{#- params.nothing in args -#}{% if params.title %}{{ params.title }}{% endif %}{% for a in args %}{{ a }}{% endfor %}{{ params.tip }}",
        );
        assert!(note.has_text && note.has_lines);
        assert_eq!(note.settings, ["title", "tip"]);

        let quote = describe("pull", r#"{{ args | join(sep=" ") }}"#);
        assert!(quote.has_text && !quote.has_lines);
        assert!(quote.settings.is_empty());
    }
}
