//! Compares with the web interface: `samples/samples.json` holds the texts,
//! `samples/web.json` what `Markdown.tsx` makes of them, written and checked by
//! `app/ui/shared/markdown.samples.test.tsx`.

use gud_markdown::{parse, Block, Breaks, Inline};
use serde_json::{json, Map, Value};

fn line(inlines: &[Inline]) -> Value {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text(text) => json!(text),
            Inline::Code(text) => json!(["code", text]),
            Inline::Strong(inner) => json!(["strong", line(inner)]),
            Inline::Emphasis(inner) => json!(["emphasis", line(inner)]),
            Inline::Strike(inner) => json!(["strike", line(inner)]),
            Inline::Break => json!(["break"]),
            Inline::Link { url, label } => json!(["link", url.as_str(), line(label)]),
        })
        .collect()
}

fn row(cells: &[Vec<Inline>]) -> Value {
    cells.iter().map(|cell| line(cell)).collect()
}

fn tree(blocks: &[Block]) -> Value {
    blocks
        .iter()
        .map(|block| match block {
            Block::Heading(inner) => json!(["heading", line(inner)]),
            Block::Paragraph(inner) => json!(["paragraph", line(inner)]),
            Block::Code(text) => json!(["code", text]),
            Block::Quote(inner) => json!(["quote", tree(inner)]),
            Block::List { start, tight, items } => {
                let tight = if *tight { "tight" } else { "loose" };
                json!(["list", start, tight, items.iter().map(|item| tree(item)).collect::<Value>()])
            }
            Block::Table { header, rows } => {
                json!(["table", row(header), rows.iter().map(|cells| row(cells)).collect::<Value>()])
            }
            Block::Rule => json!(["rule"]),
        })
        .collect()
}

fn read(json: &str) -> Map<String, Value> {
    serde_json::from_str(json).unwrap()
}

/// Where the web interface shows something else, why, and what is shown here.
/// Where marked is at fault, what is shown here follows the rules of CommonMark
/// and GitHub. Where comrak is, the text is too rare to work around it.
const DIFFERENT: [(&str, &str, &str); 17] = [
    ("bom", "marked takes the mark at the start of some files for a letter", r##"[["heading",["a"]]]"##),
    (
        "emphasis_in_words",
        "marked loses track of ** with more than one *mark* inside a word in it",
        r##"[["heading",["A framework for ",["emphasis",["ser"]],"ializing and ",["emphasis",["de"]],"serializing."]]]"##,
    ),
    (
        "link_brackets",
        "marked finds no link with brackets three deep in its text",
        r##"[["paragraph",[["link","https://x.test",["new Node([line, column, source[, chunk[, name]]])"]]]]]"##,
    ),
    (
        "link_backtick",
        "marked finds no link with a single backtick in its text",
        r##"[["paragraph",[["link","https://x.test",["a ` b"]]]]]"##,
    ),
    (
        "emphasis_touching",
        "marked does not let ** close what a **** in between could not",
        r##"[["paragraph",[["strong",["a.****b"]],"c"]]]"##,
    ),
    (
        "emphasis_two_stars",
        "marked does not let the * inside a ** close one before it",
        r##"[["paragraph",["2",["emphasis",["3 a **2"]],"3 b**"]]]"##,
    ),
    (
        "emphasis_star_before_end",
        "marked closes a * and half of a ** with the same **",
        r##"[["paragraph",[["strong",["a b *:"]],"[c]"]]]"##,
    ),
    (
        "emphasis_before_email",
        "marked takes the marks before an e-mail address for a part of it",
        r##"[["paragraph",["a.",["strong",["b@x.test c"]]]]]"##,
    ),
    (
        "link_broken_with_marks",
        "marked shows no marks in brackets that look like a link and are none",
        r##"[["paragraph",["[",["strong",["a"]],"](b c.md)"]]]"##,
    ),
    (
        "address_entity_in_brackets",
        "marked reads on behind the &lt; that ends an address",
        r##"[["paragraph",["[",["link","https://x.test/a",["https://x.test/a"]],"<b]"]]]"##,
    ),
    (
        "address_escaped_in_brackets",
        "marked takes a backslash in brackets for a part of the address",
        r##"[["paragraph",["[https://x.test/a_b] [",["link","https://x.test/c]",["https://x.test/c]"]]]]]"##,
    ),
    (
        "address_mark_at_end",
        "marked counts the _ in an address, so that the one behind it closes nothing",
        r##"[["paragraph",[["emphasis",["see ",["link","https://x.test/_layouts/y",["https://x.test/_layouts/y"]]]]]]]"##,
    ),
    (
        "table_empty_row",
        "marked takes a single | for one more row",
        r##"[["table",[["a"]],[]],["paragraph",["|"]]]"##,
    ),
    (
        "table_tag_after_list",
        "marked takes a line with only a tag below a list for a row of the table in it",
        r##"[["list",null,"tight",[[["table",[["a"]],[[["b"]]]]]]]]"##,
    ),
    (
        "tag_item_table",
        "marked takes a table below a list into an item that is only a tag",
        r##"[["list",null,"tight",[[]]],["table",[["a"]],[]],["list",null,"tight",[[["paragraph",["b"]]]]]]"##,
    ),
    (
        "tag_in_attribute_break",
        "a line break in the text for a picture is a blank here",
        r##"[["paragraph",[["link","https://x.test/i",["a b"]]]]]"##,
    ),
    (
        "strike_over_marks",
        "comrak finds no ~~ around both a single ~ and a * that closes behind it",
        r##"[["paragraph",["~~2",["emphasis",["3 ~10~~ 2"]],"3"]]]"##,
    ),
];

#[test]
fn every_sample_gives_the_tree_of_the_web_interface() {
    let samples = read(include_str!("samples/samples.json"));
    let web = read(include_str!("samples/web.json"));
    assert_eq!(samples.keys().collect::<Vec<_>>(), web.keys().collect::<Vec<_>>());
    let mut wrong = Vec::new();
    for (name, text) in &samples {
        let text = text.as_str().unwrap();
        let kept = &web[name]["kept"];
        let known = DIFFERENT.iter().find(|(known, _, _)| known == name);
        let here: Option<Value> = known.map(|(_, _, here)| serde_json::from_str(here).unwrap());
        for (breaks, want) in
            [(Breaks::Kept, kept), (Breaks::Joined, web[name].get("joined").unwrap_or(kept))]
        {
            assert_ne!(here.as_ref(), Some(want), "{name} is the same by now, take it off the list");
            let want = here.as_ref().unwrap_or(want);
            let document = parse(text, breaks);
            assert!(!document.shortened, "{name}");
            let got = tree(&document.blocks);
            if got != *want {
                wrong.push(format!("{name}, {breaks:?}: {text:?}\n    want {want}\n     got {got}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), samples.len() * 2, wrong.join("\n"));
}
