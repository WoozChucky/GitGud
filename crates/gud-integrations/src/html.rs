//! Azure DevOps keeps descriptions and comments as HTML; the rest of GitGud
//! speaks Markdown.

/// Keeps the structure people write with (paragraphs, lists, headings,
/// emphasis, code, links, pictures) and drops every other tag. Plain text
/// comes out as it went in.
pub(crate) fn html_to_markdown(html: &str) -> String {
    let mut out = String::new();
    let mut links: Vec<String> = Vec::new();
    // One entry per open list: the next number, or none for bullets.
    let mut lists: Vec<Option<u32>> = Vec::new();
    let mut hidden: Option<String> = None;
    let mut pre = false;
    let mut rest = html;
    while !rest.is_empty() {
        let Some((tag, after)) = next_tag(rest) else {
            let skip = usize::from(rest.starts_with('<'));
            let end = rest[skip..].find('<').map_or(rest.len(), |at| at + skip);
            if hidden.is_none() {
                push_text(&mut out, &rest[..end], pre);
            }
            rest = &rest[end..];
            continue;
        };
        rest = after;
        if let Some(name) = &hidden {
            if tag.closing && tag.name == *name {
                hidden = None;
            }
            continue;
        }
        match (tag.name.as_str(), tag.closing) {
            ("script" | "style", false) => hidden = Some(tag.name),
            ("br", _) => out.push('\n'),
            ("hr", _) => block(&mut out, "\n\n---\n\n"),
            ("div" | "tr", _) => block(&mut out, "\n"),
            ("td" | "th", true) => out.push_str("  "),
            ("p" | "table" | "blockquote", _) => block(&mut out, "\n\n"),
            ("pre", closing) => {
                pre = !closing;
                block(&mut out, if closing { "\n```\n\n" } else { "\n\n```\n" });
            }
            ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", closing) => {
                block(&mut out, if closing { "\n\n" } else { "\n\n### " });
            }
            ("ul" | "ol", false) => {
                block(&mut out, if lists.is_empty() { "\n\n" } else { "\n" });
                lists.push((tag.name == "ol").then_some(1));
            }
            ("ul" | "ol", true) => {
                lists.pop();
                block(&mut out, if lists.is_empty() { "\n\n" } else { "\n" });
            }
            ("li", false) => {
                block(&mut out, "\n");
                out.push_str(&"   ".repeat(lists.len().saturating_sub(1)));
                match lists.last_mut() {
                    Some(Some(n)) => {
                        out.push_str(&format!("{n}. "));
                        *n += 1;
                    }
                    _ => out.push_str("- "),
                }
            }
            ("b" | "strong", closing) if !pre => mark(&mut out, "**", closing),
            ("i" | "em", closing) if !pre => mark(&mut out, "*", closing),
            ("code", _) if !pre => out.push('`'),
            ("a", false) => {
                links.push(tag.attribute("href").unwrap_or_default());
                out.push('[');
            }
            ("a", true) => {
                if let Some(href) = links.pop() {
                    close_link(&mut out, &href);
                }
            }
            ("img", false) => {
                if let Some(src) = tag.attribute("src") {
                    let alt = tag.attribute("alt").unwrap_or_default();
                    out.push_str(&format!("![{alt}]({src})"));
                }
            }
            _ => {}
        }
    }
    let mut lines: Vec<&str> = out.lines().map(str::trim_end).collect();
    lines.dedup_by(|a, b| a.is_empty() && b.is_empty());
    lines.join("\n").trim().to_string()
}

struct Tag<'a> {
    name: String,
    closing: bool,
    attributes: &'a str,
}

impl Tag<'_> {
    fn attribute(&self, name: &str) -> Option<String> {
        let lower = self.attributes.to_ascii_lowercase();
        let start = lower.find(&format!("{name}="))? + name.len() + 1;
        let value = &self.attributes[start..];
        let value = match value.chars().next()? {
            quote @ ('"' | '\'') => value[1..].split(quote).next()?,
            _ => value.split(|c: char| c.is_whitespace() || c == '/').next()?,
        };
        Some(decode(value.trim()))
    }
}

/// The tag or comment `text` starts with, and what follows it. `None` for a
/// `<` that only means "less than".
fn next_tag(text: &str) -> Option<(Tag<'_>, &str)> {
    if let Some(comment) = text.strip_prefix("<!--") {
        let end = comment.find("-->").map_or(comment.len(), |at| at + 3);
        return Some((Tag { name: String::new(), closing: false, attributes: "" }, &comment[end..]));
    }
    let inner = text.strip_prefix('<')?;
    let closing = inner.starts_with('/');
    let inner = inner.trim_start_matches('/');
    if !inner.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut quote = None;
    let end = inner.find(|c: char| match quote {
        Some(open) => {
            if c == open {
                quote = None;
            }
            false
        }
        None if c == '"' || c == '\'' => {
            quote = Some(c);
            false
        }
        None => c == '>',
    })?;
    let body = &inner[..end];
    let name_end = body.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(body.len());
    let tag = Tag { name: body[..name_end].to_ascii_lowercase(), closing, attributes: &body[name_end..] };
    Some((tag, &inner[end + 1..]))
}

/// Outside `<pre>`, runs of blanks count as one and a line starts without.
fn push_text(out: &mut String, text: &str, pre: bool) {
    let text = decode(text);
    if pre {
        out.push_str(&text);
        return;
    }
    for c in text.chars() {
        // A plain-text description keeps its line breaks.
        if c == '\n' {
            out.push('\n');
        } else if c.is_whitespace() {
            if !out.is_empty() && !out.ends_with(char::is_whitespace) {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
}

/// Ends the current block: line breaks already there count towards `gap`.
fn block(out: &mut String, gap: &str) {
    let have = out.len() - out.trim_end_matches('\n').len();
    let skip = if out.is_empty() { usize::MAX } else { have };
    let lead = gap.len() - gap.trim_start_matches('\n').len();
    out.push_str(&gap[lead.min(skip)..]);
}

/// Markdown wants emphasis marks to touch the words they enclose.
fn mark(out: &mut String, sign: &str, closing: bool) {
    if !closing {
        out.push_str(sign);
        return;
    }
    let kept = out.trim_end().len();
    let space = out.split_off(kept);
    if out.ends_with(sign) {
        out.truncate(kept - sign.len()); // nothing in between
    } else {
        out.push_str(sign);
    }
    out.push_str(&space);
}

/// A mention links to nothing useful: only web addresses stay links.
fn close_link(out: &mut String, href: &str) {
    if href.starts_with("http://") || href.starts_with("https://") {
        out.push_str(&format!("]({href})"));
    } else if let Some(at) = out.rfind('[') {
        out.remove(at);
    }
}

fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let entity =
            rest.find(';').filter(|end| *end <= 10).and_then(|end| Some((entity(&rest[1..end])?, end)));
        match entity {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)?
        }
    })
}

#[cfg(test)]
mod tests {
    use super::html_to_markdown as md;

    #[test]
    fn keeps_structure() {
        assert_eq!(md("<div>One&nbsp;<b>two </b>three</div><div>four<br></div>"), "One **two** three\nfour");
        assert_eq!(
            md("<p>Steps:</p><ol><li>Open</li><li>Close<ul><li>twice</li></ul></li></ol><p>Done</p>"),
            "Steps:\n\n1. Open\n2. Close\n   - twice\n\nDone"
        );
        assert_eq!(md("<h2>Title</h2>text"), "### Title\n\ntext");
        assert_eq!(md("<pre>a\n  b &lt; c</pre>"), "```\na\n  b < c\n```");
        assert_eq!(
            md(
                r#"see <a href="https://x.test/?a=1&amp;b=2">here</a> <img alt="shot" src='https://x.test/i.png'>"#
            ),
            "see [here](https://x.test/?a=1&b=2) ![shot](https://x.test/i.png)"
        );
    }

    #[test]
    fn drops_the_rest_and_leaves_text_alone() {
        assert_eq!(md("<span style=\"color:red;\">a</span><!-- x --><style>p{}</style><script>alert(1)</script><b></b>"), "a");
        assert_eq!(md("a < b && c > d\nline &unknown; &#39;q&#x27;"), "a < b && c > d\nline &unknown; 'q'");
        assert_eq!(md(r##"<a href="#" data-vss-mention="v">@Ann</a> hi"##), "@Ann hi");
        for broken in ["", "<", "<div", "</", "&", "<a href=", "<b>é</b", "<!-- é"] {
            md(broken);
        }
    }
}
