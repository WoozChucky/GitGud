//! HTML that people put into issues, turned into Markdown. The same rules, in
//! the same order, as `plain` in `app/ui/shared/Markdown.tsx`.

use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::url::is_web;

/// For patterns written in this crate only: its tests use each of them, so a
/// wrong one cannot get out.
pub(crate) fn pattern(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

// `(?i-u:…)`: upper case or not, but only the letters of ASCII, as in JavaScript.
static COMMENT: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?s)<!--.*?(?:-->|$)"));
static PICTURE: LazyLock<Regex> = LazyLock::new(|| pattern(r"<(?i-u:img)\s[^<>]*>"));
static LINK: LazyLock<Regex> = LazyLock::new(|| pattern(r"<(?i-u:a)\s[^<>]*>([^<>\[\]]*)</(?i-u:a)>"));
static SUMMARY: LazyLock<Regex> = LazyLock::new(|| pattern(r"<(?i-u:summary)>([^<>]*)</(?i-u:summary)>"));
static BREAK: LazyLock<Regex> = LazyLock::new(|| pattern(r"<(?i-u:br|hr)\s*/?>"));
/// Tags people use for layout in issues; their text matters, they do not.
static LAYOUT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"</?(?i-u:a|b|blockquote|center|code|details|div|em|font|h[1-6]|i|kbd|li|ol|p|picture|small|source|span|strong|sub|summary|sup|table|tbody|td|th|thead|tr|u|ul)(?:\s[^<>]*)?/?>",
    )
});
static ALT: LazyLock<Regex> = LazyLock::new(|| attribute("alt"));
static SRC: LazyLock<Regex> = LazyLock::new(|| attribute("src"));
static HREF: LazyLock<Regex> = LazyLock::new(|| attribute("href"));

fn attribute(name: &str) -> Regex {
    pattern(&format!(r#"\s(?i-u:{name})\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))"#))
}

/// HTML as Markdown: comments and layout go, web pictures and links stay as
/// links. Any other tag is left alone. `None` if nothing changed, then the HTML
/// is shown as it is.
pub(crate) fn plain(html: &str) -> Option<String> {
    let text = COMMENT.replace_all(html, "");
    let text =
        PICTURE.replace_all(&text, |tag: &Captures| link(group(tag, 0), value(&ALT, tag), value(&SRC, tag)));
    let text =
        LINK.replace_all(&text, |tag: &Captures| link(group(tag, 0), group(tag, 1), value(&HREF, tag)));
    let text = SUMMARY.replace_all(&text, "\n\n**$1**\n\n");
    let text = BREAK.replace_all(&text, "  \n");
    let text = LAYOUT.replace_all(&text, "");
    (text != html).then(|| text.into_owned())
}

fn group<'t>(captures: &Captures<'t>, index: usize) -> &'t str {
    captures.get(index).map_or("", |found| found.as_str())
}

fn value<'t>(name: &Regex, tag: &Captures<'t>) -> &'t str {
    name.captures(group(tag, 0))
        .and_then(|found| {
            found.iter().skip(1).flatten().map(|value| value.as_str()).find(|value| !value.is_empty())
        })
        .unwrap_or("")
}

/// `tag` itself, unless it leads to a web address that can stand in Markdown.
fn link(tag: &str, text: &str, url: &str) -> String {
    let after_scheme = url.split_once("://").map_or("", |(_, rest)| rest);
    let odd = |c: char| c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>');
    if !is_web(url) || after_scheme.is_empty() || after_scheme.contains(odd) {
        return tag.to_owned();
    }
    let text = text.replace(['[', ']', '<', '>', '\\'], "");
    let text = text.trim();
    format!("[{}]({url})", if text.is_empty() { "image" } else { text })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_goes_and_web_addresses_stay_as_links() {
        for (html, markdown) in [
            ("a<!-- b -->c<!-- d", "ac"),
            (r#"<img alt="a [b]" src="https://x.test/a">"#, "[a b](https://x.test/a)"),
            ("<IMG src=https://x.test/a>", "[image](https://x.test/a)"),
            ("<a class='b' href='https://x.test'> c </a>", "[c](https://x.test)"),
            ("<summary>a</summary>", "\n\n**a**\n\n"),
            ("a<br>b<hr />", "a  \nb  \n"),
            ("<p align=\"center\">a</p><b>b</b>", "ab"),
            ("<a href=\"javascript:x\">a</a>", "a"),
            ("<a href=\"https://x.test/a(b)\">a</a>", "a"),
        ] {
            assert_eq!(plain(html).as_deref(), Some(markdown), "{html}");
        }
    }

    #[test]
    fn other_html_is_left_alone() {
        for html in [
            "",
            "a < b",
            "<script>alert(1)</script>",
            "<img src=x onerror=alert(1)>",
            r"<img src='\\server\share'>",
            "<foo>",
            "<img src=\"https://\">",
            "<brand>",
            "<\u{17f}pan>",
        ] {
            assert_eq!(plain(html), None, "{html}");
        }
    }
}
