//! The documents that Jira Cloud has where Jira Server has text: a tree of
//! nodes in place of a description or a comment (Atlassian Document Format).
//! GitGud shows both as text, so what is only looks goes away here.

use std::fmt;

use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{json, Map, Value};

/// So deep a tree may be, in levels of JSON; a node is two. Jira itself allows
/// far less.
const DEEPEST: usize = 100;

/// So many quotes and lists in each other move their text to the right. With
/// all of them, a short document could become a text without end.
const MOST_INDENTED: usize = 10;

/// Reads JSON, and leaves out what is nested deeper than anything Jira writes.
/// `serde_json` alone gives up on all of an answer then: one description would
/// hide the whole list.
pub fn read(text: &str) -> serde_json::Result<Value> {
    let mut json = serde_json::Deserializer::from_str(text);
    let value = Cut(DEEPEST).deserialize(&mut json)?;
    json.end()?;
    Ok(value)
}

struct Cut(usize);

impl<'de> DeserializeSeed<'de> for Cut {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<Value, D::Error> {
        if self.0 == 0 {
            json.deserialize_ignored_any(IgnoredAny)?;
            return Ok(Value::Null);
        }
        json.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Cut {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON")
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_f64<E>(self, value: f64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Value, A::Error> {
        let mut values = Vec::new();
        while let Some(value) = list.next_element_seed(Cut(self.0 - 1))? {
            values.push(value);
        }
        Ok(Value::Array(values))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Value, A::Error> {
        let mut map = Map::new();
        while let Some(name) = fields.next_key()? {
            map.insert(name, fields.next_value_seed(Cut(self.0 - 1))?);
        }
        Ok(Value::Object(map))
    }
}

/// A description or a comment as text, whichever way it came. None when there
/// is nothing in it.
pub fn plain(value: &Value) -> Option<String> {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Object(_) => blocks(value, 0),
        _ => return None,
    };
    let text = text.trim_matches('\n').trim_end();
    (!text.trim().is_empty()).then(|| text.to_owned())
}

/// What somebody typed, for Jira Cloud. An empty line is between paragraphs.
pub fn document(text: &str) -> Value {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut paragraphs = Vec::new();
    let mut lines: Vec<Value> = Vec::new();
    // An empty line behind the last one ends its paragraph too.
    for line in text.lines().chain([""]) {
        // A node must not have an empty text.
        if !line.trim().is_empty() {
            if !lines.is_empty() {
                lines.push(json!({ "type": "hardBreak" }));
            }
            lines.push(json!({ "type": "text", "text": line }));
        } else if !lines.is_empty() {
            paragraphs.push(json!({ "type": "paragraph", "content": std::mem::take(&mut lines) }));
        }
    }
    json!({ "type": "doc", "version": 1, "content": paragraphs })
}

fn kind(node: &Value) -> &str {
    node.get("type").and_then(Value::as_str).unwrap_or_default()
}

fn children(node: &Value) -> &[Value] {
    node.get("content").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default()
}

fn attribute<'a>(node: &'a Value, name: &str) -> Option<&'a str> {
    node.get("attrs")?.get(name)?.as_str().filter(|text| !text.is_empty())
}

/// What stands in a line with other text. Of the nodes that GitGud does not know
/// those that have a text and nothing in them.
fn is_inline(node: &Value) -> bool {
    match kind(node) {
        "text" | "hardBreak" | "mention" | "emoji" | "date" | "status" | "inlineCard" | "mediaInline" => true,
        _ => children(node).is_empty() && (node.get("text").is_some() || attribute(node, "text").is_some()),
    }
}

/// The text of all that is in a node: a line of it, or blocks with an empty
/// line between them.
fn blocks(node: &Value, deep: usize) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut line = String::new();
    for child in children(node) {
        if is_inline(child) {
            inline(child, &mut line);
            continue;
        }
        parts.push(std::mem::take(&mut line));
        parts.push(block(child, deep));
    }
    parts.push(line);
    parts.retain(|part| !part.trim().is_empty());
    parts.join("\n\n")
}

/// `deep` is how many quotes and lists it is in.
fn block(node: &Value, deep: usize) -> String {
    match kind(node) {
        "bulletList" | "decisionList" => list(node, deep, |_| "- ".into()),
        "orderedList" => {
            let first = node.pointer("/attrs/order").and_then(Value::as_u64).unwrap_or(1);
            list(node, deep, |at| format!("{}. ", first.saturating_add(at)))
        }
        "taskList" => {
            let items = children(node).iter().map(|item| match kind(item) {
                // One in the other, without an item around it.
                "taskList" => indented(&block(item, deep + 1), "  ", "  ", deep),
                _ => {
                    let mark = if attribute(item, "state") == Some("DONE") { "[x] " } else { "[ ] " };
                    indented(&blocks(item, deep + 1), mark, "    ", deep)
                }
            });
            items.collect::<Vec<_>>().join("\n")
        }
        "blockquote" => indented(&blocks(node, deep + 1), "> ", "> ", deep),
        "rule" => "———".into(),
        "table" => children(node).iter().map(|line| row(line, deep)).collect::<Vec<_>>().join("\n"),
        "blockCard" | "embedCard" => card(node),
        "media" => media(node).into(),
        // Among them all that GitGud does not know: its text stays.
        _ => {
            let title = attribute(node, "title").unwrap_or_default();
            let text = blocks(node, deep);
            match (title, text.as_str()) {
                ("", _) => text,
                (title, "") => title.into(),
                (title, text) => format!("{title}\n\n{text}"),
            }
        }
    }
}

fn list(node: &Value, deep: usize, mark: impl Fn(u64) -> String) -> String {
    let items = (0..).zip(children(node)).map(|(at, item)| {
        let mark = mark(at);
        // Lists in lists stand close to their item.
        let text = match children(item).iter().any(is_inline) {
            true => blocks(item, deep + 1),
            false => {
                let parts = children(item).iter().map(|child| block(child, deep + 1));
                parts.filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n")
            }
        };
        indented(&text, &mark, &" ".repeat(mark.len()), deep)
    });
    items.collect::<Vec<_>>().join("\n")
}

fn row(row: &Value, deep: usize) -> String {
    let cells =
        children(row).iter().map(|cell| blocks(cell, deep).split_whitespace().collect::<Vec<_>>().join(" "));
    cells.collect::<Vec<_>>().join(" | ")
}

fn indented(text: &str, first: &str, rest: &str, deep: usize) -> String {
    if deep >= MOST_INDENTED {
        return text.to_owned();
    }
    let lines = text.lines().enumerate().map(|(at, line)| {
        let before = if at == 0 { first } else { rest };
        format!("{before}{line}").trim_end().to_owned()
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn inline(node: &Value, line: &mut String) {
    let text = node.get("text").and_then(Value::as_str);
    match kind(node) {
        "hardBreak" => line.push('\n'),
        "text" => {
            let text = text.unwrap_or_default();
            line.push_str(text);
            let marks = node.get("marks").and_then(Value::as_array).into_iter().flatten();
            let link = marks.filter(|mark| kind(mark) == "link").find_map(|mark| attribute(mark, "href"));
            if let Some(link) = link.filter(|link| !text.contains(link)) {
                line.push_str(&format!(" ({link})"));
            }
        }
        "date" => line.push_str(&date(node).unwrap_or_default()),
        "emoji" => {
            line.push_str(attribute(node, "text").or(attribute(node, "shortName")).unwrap_or_default())
        }
        "inlineCard" => line.push_str(&card(node)),
        "mediaInline" => line.push_str(media(node)),
        // Of somebody who is gone, only who it was.
        "mention" if attribute(node, "text").is_none() => {
            line.push('@');
            line.push_str(attribute(node, "id").unwrap_or("?"));
        }
        _ => line.push_str(attribute(node, "text").or(text).unwrap_or_default()),
    }
}

/// A picture or a file. A description with nothing else is not an empty one.
fn media(node: &Value) -> &str {
    attribute(node, "alt").or(attribute(node, "url")).unwrap_or("[attachment]")
}

/// A link. It has an address, or what is known about the page in its place.
fn card(node: &Value) -> String {
    let data = |name| node.pointer("/attrs/data")?.get(name)?.as_str().filter(|text| !text.is_empty());
    let url = attribute(node, "url").or_else(|| data("url"));
    match (data("name"), url) {
        (Some(name), Some(url)) => format!("{name} ({url})"),
        (name, url) => name.or(url).unwrap_or_default().to_owned(),
    }
}

/// `2026-12-25`. Jira writes milliseconds, its documentation seconds.
fn date(node: &Value) -> Option<String> {
    let time = node.get("attrs")?.get("timestamp")?;
    let time = time.as_i64().or_else(|| time.as_str()?.parse().ok())?;
    let seconds = if time.abs() > 100_000_000_000 { time / 1000 } else { time };
    crate::time::day(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(content: Value) -> Value {
        json!({ "type": "doc", "version": 1, "content": content })
    }

    fn paragraph(text: &str) -> Value {
        json!({ "type": "paragraph", "content": [{ "type": "text", "text": text }] })
    }

    /// A line of a table is one line.
    #[test]
    fn line_breaks_in_a_cell_become_spaces() {
        let broken = json!({ "type": "paragraph", "content": [
            { "type": "text", "text": "one" }, { "type": "hardBreak" }, { "type": "text", "text": "two" },
        ] });
        let cell = |content: Value| json!({ "type": "tableCell", "content": content });
        let row = json!({ "type": "tableRow", "content": [cell(json!([broken, paragraph("three")])), cell(json!([paragraph("4")]))] });
        let table = doc(json!([{ "type": "table", "content": [row] }]));
        assert_eq!(plain(&table).as_deref(), Some("one two three | 4"));
    }

    #[test]
    fn a_document_becomes_text() {
        let item = |content: Value| json!({ "type": "listItem", "content": content });
        let nested = json!({ "type": "orderedList", "attrs": { "order": 3 }, "content": [item(json!([paragraph("deep")]))] });
        let text = plain(&doc(json!([
            { "type": "heading", "attrs": { "level": 2 }, "content": [{ "type": "text", "text": "Steps" }] },
            { "type": "paragraph", "content": [
                { "type": "text", "text": "Ask ", "marks": [{ "type": "strong" }] },
                { "type": "mention", "attrs": { "id": "5b10", "text": "@Mia" } },
                { "type": "text", "text": " by " },
                { "type": "date", "attrs": { "timestamp": "1766620800000" } },
                { "type": "hardBreak" },
                { "type": "emoji", "attrs": { "shortName": ":smile:", "text": "😄" } },
                { "type": "text", "text": " the page", "marks": [{ "type": "link", "attrs": { "href": "https://x.test/a" } }] },
            ] },
            { "type": "bulletList", "content": [
                item(json!([paragraph("one"), nested])), item(json!([paragraph("two")])),
            ] },
            { "type": "codeBlock", "attrs": { "language": "rust" }, "content": [{ "type": "text", "text": "fn a() {\n    b();\n}" }] },
            { "type": "blockquote", "content": [paragraph("said")] },
            { "type": "rule" },
            { "type": "taskList", "content": [
                { "type": "taskItem", "attrs": { "state": "DONE" }, "content": [{ "type": "text", "text": "written" }] },
                { "type": "taskItem", "attrs": { "state": "TODO" }, "content": [{ "type": "text", "text": "read" }] },
            ] },
            { "type": "table", "content": [
                { "type": "tableRow", "content": [
                    { "type": "tableHeader", "content": [paragraph("A")] }, { "type": "tableHeader", "content": [paragraph("B")] },
                ] },
                { "type": "tableRow", "content": [
                    { "type": "tableCell", "content": [paragraph("1")] }, { "type": "tableCell", "content": [paragraph("2")] },
                ] },
            ] },
            { "type": "expand", "attrs": { "title": "More" }, "content": [paragraph("hidden")] },
        ])));
        let expected = [
            "Steps",
            "Ask @Mia by 2025-12-25\n😄 the page (https://x.test/a)",
            "- one\n  3. deep\n- two",
            "fn a() {\n    b();\n}",
            "> said",
            "———",
            "[x] written\n[ ] read",
            "A | B\n1 | 2",
            "More\n\nhidden",
        ];
        assert_eq!(text.unwrap(), expected.join("\n\n"));
    }

    #[test]
    fn what_is_not_known_keeps_its_text() {
        let odd = json!([
            { "type": "newThing", "content": [paragraph("kept"), { "type": "text", "text": "and this" }] },
            { "type": "paragraph", "content": [{ "type": "newWord", "text": "new " }, { "type": "status", "attrs": { "text": "DONE" } }] },
            { "no": "type" },
            "a string",
            null,
        ]);
        assert_eq!(plain(&doc(odd)).unwrap(), "kept\n\nand this\n\nnew DONE");
    }

    /// The description may be nothing but a picture.
    #[test]
    fn what_has_no_text_says_what_it_is() {
        let line = |node: Value| plain(&doc(json!([{ "type": "paragraph", "content": [node] }])));
        let picture = |attrs: Value| {
            plain(&doc(json!([{ "type": "mediaSingle", "content": [{ "type": "media", "attrs": attrs }] }])))
        };
        assert_eq!(picture(json!({ "type": "file", "id": "7" })).as_deref(), Some("[attachment]"));
        assert_eq!(picture(json!({ "type": "file", "alt": "a.png" })).as_deref(), Some("a.png"));
        let there = json!({ "type": "external", "url": "https://x.test/a.png" });
        assert_eq!(picture(there).as_deref(), Some("https://x.test/a.png"));
        let inline = json!({ "type": "mediaInline", "attrs": { "id": "7" } });
        assert_eq!(line(inline).as_deref(), Some("[attachment]"));
        let nobody = json!({ "type": "mention", "attrs": { "id": "5b10", "text": "" } });
        assert_eq!(line(nobody).as_deref(), Some("@5b10"));
        let card = |data: Value| json!({ "type": "inlineCard", "attrs": { "data": data } });
        let known = json!({ "@type": "Document", "name": "Plan", "url": "https://x.test/plan" });
        assert_eq!(line(card(known.clone())).as_deref(), Some("Plan (https://x.test/plan)"));
        assert_eq!(line(card(json!({ "name": "Plan" }))).as_deref(), Some("Plan"));
        assert_eq!(
            line(card(json!({ "url": "https://x.test/plan" }))).as_deref(),
            Some("https://x.test/plan")
        );
        let block = json!([{ "type": "blockCard", "attrs": { "data": known } }]);
        assert_eq!(plain(&doc(block)).as_deref(), Some("Plan (https://x.test/plan)"));
    }

    /// Each quote would write all of its lines anew, with a longer start.
    #[test]
    fn deep_quotes_do_not_grow_without_end() {
        let line = json!([{ "type": "text", "text": "a" }, { "type": "hardBreak" }]);
        let lines: Vec<Value> =
            std::iter::repeat_n(line.as_array().unwrap().clone(), 1000).flatten().collect();
        let mut node = json!({ "type": "paragraph", "content": lines });
        for _ in 0..45 {
            node = json!({ "type": "blockquote", "content": [node] });
        }
        let text = plain(&doc(json!([node]))).unwrap();
        assert_eq!(text.lines().count(), 1000);
        assert_eq!(text.lines().next(), Some(format!("{}a", "> ".repeat(10)).as_str()));
    }

    #[test]
    fn text_stays_text_and_nothing_stays_nothing() {
        assert_eq!(plain(&json!("h2. Steps\n * one")).as_deref(), Some("h2. Steps\n * one"));
        for empty in
            [json!(null), json!(""), json!(" \n"), json!(7), json!({}), doc(json!([])), doc(json!(null))]
        {
            assert_eq!(plain(&empty), None, "{empty}");
        }
    }

    #[test]
    fn a_document_nested_1000_deep_is_cut() {
        let mut text = String::from(
            r#"{"issues":[{"key":"A-1","description":{"type":"doc","content":[{"type":"paragraph","content":[{"type":"text","text":"seen"}]},"#,
        );
        text.push_str(&r#"{"type":"blockquote","content":["#.repeat(1000));
        text.push_str(&"]}".repeat(1000));
        text.push_str(r#"]}},{"key":"A-2"}]}"#);
        let answer = read(&text).unwrap();
        assert_eq!(plain(&answer["issues"][0]["description"]).as_deref(), Some("seen"));
        assert_eq!(answer["issues"][1]["key"], "A-2");
    }

    #[test]
    fn json_is_read_as_it_is() {
        let text = r#"{"a":[1,-2,0.5,true,null,"é\n"],"b":{"c":18446744073709551615}}"#;
        assert_eq!(read(text).unwrap(), serde_json::from_str::<Value>(text).unwrap());
        for bad in ["", "{", "[1,]", "{} x", "<html>"] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn what_was_typed_becomes_a_document_and_text_again() {
        let sent = document("One\r\ntwo\n\n\n  - three\n");
        let expected = doc(json!([
            { "type": "paragraph", "content": [
                { "type": "text", "text": "One" }, { "type": "hardBreak" }, { "type": "text", "text": "two" },
            ] },
            paragraph("  - three"),
        ]));
        assert_eq!(sent, expected);
        assert_eq!(plain(&sent).as_deref(), Some("One\ntwo\n\n  - three"));
        assert_eq!(document(" \n"), doc(json!([])));
    }
}
