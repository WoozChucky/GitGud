//! From comrak's tree to ours. Its HTML writer is not used.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::LazyLock;

use comrak::nodes::{ListType, Node, NodeValue};
use comrak::{parse_document, Arena, Options};
use regex::Regex;

use crate::fit::{is_blank, without_item, Source, EMPTY_COMMENT};
use crate::tree::tidy;
use crate::{html, Block, Breaks, Document, Inline, WebUrl};

/// How deep quotes, lists and marks go into each other. What is deeper is
/// shown as text, so that neither this walk nor drawing runs out of stack.
const MAX_DEPTH: usize = 100;
/// HTML is read again as Markdown once its tags are gone. Tags within tags can
/// make that necessary over and over, so all of it together may be this long.
const MAX_HTML: usize = 1024 * 1024;
/// How many blocks, cells and pieces of text there can be. A table can have far
/// more cells than its text has letters.
const MAX_PARTS: usize = 100_000;
/// How often a text is changed and read again to fit the web interface. Once is
/// enough unless one change brings up the next.
const MAX_FITS: usize = 3;
/// How many addresses with an escape or entity in them are passed over in one
/// piece of text before the rest stays text.
const MAX_MISSED: usize = 50;

pub(crate) fn document(text: &str, breaks: Breaks) -> Document {
    let reader = Reader {
        breaks,
        html: Cell::new(MAX_HTML),
        parts: Cell::new(MAX_PARTS),
        shortened: Cell::new(false),
    };
    let mut blocks = Blocks::default();
    reader.markdown(text, Place { depth: 0, links: true, tight: false }, &mut blocks);
    Document { blocks: blocks.done(), shortened: reader.shortened.get() }
}

struct Reader {
    breaks: Breaks,
    /// How much HTML may still be read again.
    html: Cell<usize>,
    /// How many parts there may still be.
    parts: Cell<usize>,
    shortened: Cell<bool>,
}

#[derive(Clone, Copy)]
struct Place {
    depth: usize,
    /// Off inside a link, where nothing else can be clicked.
    links: bool,
    /// Directly in an item of a list without space between the items.
    tight: bool,
}

impl Place {
    /// `None` when that would be too deep.
    fn deeper(self) -> Option<Place> {
        (self.depth < MAX_DEPTH).then_some(Place { depth: self.depth + 1, tight: false, ..self })
    }
}

/// Collects blocks. Text without a paragraph of its own, from tight lists and
/// from HTML, runs on until the next block, as on a web page.
#[derive(Default)]
struct Blocks {
    done: Vec<Block>,
    line: Vec<Inline>,
    /// Whether any text had a paragraph of its own.
    paragraphs: bool,
}

impl Blocks {
    fn push(&mut self, block: Block) {
        self.end_line();
        self.done.push(block);
    }

    /// Adds the block unless its text shows nothing.
    fn push_line(&mut self, block: impl FnOnce(Vec<Inline>) -> Block, line: Vec<Inline>) {
        self.end_line();
        let line = tidy(line);
        if !line.is_empty() {
            self.done.push(block(line));
        }
    }

    fn end_line(&mut self) {
        let line = tidy(std::mem::take(&mut self.line));
        if !line.is_empty() {
            self.done.push(Block::Paragraph(line));
        }
    }

    fn done(mut self) -> Vec<Block> {
        self.end_line();
        self.done
    }
}

fn options() -> Options<'static> {
    let mut options = Options::default();
    options.extension.table = true;
    options.extension.strikethrough = true;
    options.extension.tasklist = true;
    options.extension.autolink = true;
    options
}

impl Reader {
    fn markdown(&self, text: &str, place: Place, out: &mut Blocks) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut source = Source::new(text.clone());
        for fits in 0..=MAX_FITS {
            let arena = Arena::new();
            let root = parse_document(&arena, source.text(), &options());
            if fits < MAX_FITS {
                source = match source.fitted(root) {
                    Ok(source) => source,
                    Err(changed) => {
                        source = changed;
                        continue;
                    }
                };
            }
            if source.shows_change(root) {
                break;
            }
            return self.page(source, root, place, out);
        }
        // The changes got in each other's way, so the text is read without them.
        let source = Source::new(text);
        let arena = Arena::new();
        let root = parse_document(&arena, source.text(), &options());
        self.page(source, root, place, out);
    }

    fn page(&self, source: Source, root: Node<'_>, place: Place, out: &mut Blocks) {
        source.clean_tree(root);
        let page = Page { reader: self, source, in_anchor: Cell::new(false) };
        page.blocks(root, place, None, out);
    }

    /// Whether there may be so many more parts.
    fn room(&self, parts: usize) -> bool {
        let left = self.parts.get().checked_sub(parts);
        if left.is_none() {
            self.shortened.set(true);
        }
        self.parts.set(left.unwrap_or(0));
        left.is_some()
    }

    /// Whether the text left of some HTML may be read as Markdown, and where.
    fn again(&self, text: &str, place: Place) -> Option<Place> {
        // Even a short text needs some work.
        let left = self.html.get().checked_sub(text.len() + 256);
        let deeper = left.and_then(|_| place.deeper());
        match left {
            Some(left) if deeper.is_some() => self.html.set(left),
            _ => self.shortened.set(true),
        }
        deeper
    }
}

/// One text and the tree comrak made of it.
struct Page<'r> {
    reader: &'r Reader,
    source: Source,
    /// After an `<a>` and before its end, where bare addresses are no links. As
    /// in the web interface, the end can be missing.
    in_anchor: Cell<bool>,
}

impl Page<'_> {
    /// `mark` is the box of a task, which stands before the first paragraph.
    fn blocks(&self, parent: Node<'_>, place: Place, mut mark: Option<&str>, out: &mut Blocks) {
        for node in parent.children().take_while(|_| self.reader.room(1)) {
            match &node.data().value {
                NodeValue::Paragraph => {
                    let mark = mark.take();
                    if let (None, false, Some(bold)) = (mark, place.tight, self.only_bold(node)) {
                        out.push_line(Block::Heading, self.inlines(bold, place));
                        continue;
                    }
                    let mut line: Vec<Inline> =
                        mark.map(|mark| Inline::Text(mark.into())).into_iter().collect();
                    line.extend(self.inlines(node, place));
                    if place.tight {
                        out.line.extend(line);
                    } else {
                        out.paragraphs = true;
                        out.push_line(Block::Paragraph, line);
                    }
                }
                NodeValue::Heading(_) => out.push_line(Block::Heading, self.inlines(node, place)),
                NodeValue::CodeBlock(code) => {
                    let text = code.literal.strip_suffix('\n').unwrap_or(&code.literal);
                    let closed = code.fenced && code.closed;
                    out.push(Block::Code(
                        if closed { text } else { without_blank_lines(node, text) }.to_owned(),
                    ));
                }
                NodeValue::ThematicBreak(_) => out.push(Block::Rule),
                NodeValue::HtmlBlock(html) => self.html_block(&html.literal, place, out),
                NodeValue::BlockQuote => match place.deeper() {
                    Some(place) => out.push(Block::Quote(self.inner(node, place, None).done())),
                    None => out.line.push(self.flat(node)),
                },
                NodeValue::List(list) => {
                    let Some(place) = place.deeper() else {
                        out.line.push(self.flat(node));
                        continue;
                    };
                    let tight = match list.tight {
                        true => !node.children().any(ends_in_open_code),
                        false => node.children().any(ends_in_header) && !self.source.has_blank_line(node),
                    };
                    let place = Place { tight, ..place };
                    // HTML can put paragraphs into the items of a tight list.
                    let mut paragraphs = false;
                    let items = node.children().take_while(|_| self.reader.room(1)).map(|item| {
                        let item = self.inner(item, place, task(item));
                        paragraphs |= item.paragraphs;
                        item.done()
                    });
                    let items = items.collect();
                    let start = u32::try_from(list.start).unwrap_or(u32::MAX).max(1);
                    let start = (list.list_type == ListType::Ordered).then_some(start);
                    out.push(Block::List { start, tight: !paragraphs, items });
                }
                NodeValue::Table(_) => {
                    let columns = node.first_child().map_or(0, |header| header.children().count());
                    let rows = node.children().take_while(|_| self.reader.room(columns));
                    let mut rows = rows.map(|row| self.cells(row, place));
                    let header = rows.next().unwrap_or_default();
                    let rows = rows.collect();
                    out.push(Block::Table { header, rows });
                }
                // Not made with these options; its text stays readable.
                _ => out.line.push(Inline::Text(text_of(node))),
            }
        }
    }

    fn inner(&self, node: Node<'_>, place: Place, mut mark: Option<&str>) -> Blocks {
        let mut inner = Blocks::default();
        if let NodeValue::TaskItem(task) = &node.data().value {
            // A box without a text in its line is not a task.
            let shown = match task.symbol {
                Some('X') => "[X]",
                Some(_) => "[x]",
                None => "[ ]",
            };
            let mut lines = self.source.of(node).unwrap_or("").lines();
            let alone = lines.next().is_some_and(|line| without_item(line).trim_end() == shown);
            let text =
                node.first_child().is_some_and(|first| matches!(first.data().value, NodeValue::Paragraph));
            if alone && text && lines.next().is_some_and(|next| !is_blank(next)) {
                mark = Some(shown);
            } else if alone || !text {
                mark = None;
                inner.line.push(Inline::Text(shown.to_owned()));
            }
        }
        self.blocks(node, place, mark, &mut inner);
        inner
    }

    fn cells(&self, row: Node<'_>, place: Place) -> Vec<Vec<Inline>> {
        row.children().map(|cell| tidy(self.inlines(cell, place))).collect()
    }

    fn html_block(&self, html: &str, place: Place, out: &mut Blocks) {
        if html.trim_end() == EMPTY_COMMENT {
            return;
        }
        let Some(text) = html::plain(html) else {
            // Without the end of its line, as in the web interface.
            out.line.push(Inline::Text(html.trim_end_matches('\n').to_owned()));
            return;
        };
        match self.reader.again(&text, place) {
            Some(place) => self.reader.markdown(&text, place, out),
            None => out.line.push(Inline::Text(text)),
        }
    }

    fn inlines(&self, parent: Node<'_>, place: Place) -> Vec<Inline> {
        let mut line = Vec::new();
        for node in parent.children().take_while(|_| self.reader.room(1)) {
            self.inline(node, place, &mut line);
        }
        line
    }

    fn inline(&self, node: Node<'_>, place: Place, line: &mut Vec<Inline>) {
        let value = &node.data().value;
        let mark = match value {
            NodeValue::Text(text) => {
                let free = place.links && !self.in_anchor.get();
                let source = free.then(|| self.source.written(node)).flatten();
                return addresses(text, &source.unwrap_or_default(), line);
            }
            NodeValue::Code(code) => return line.push(Inline::Code(code.literal.clone())),
            NodeValue::SoftBreak if self.reader.breaks == Breaks::Joined => {
                return line.push(Inline::Text(" ".into()))
            }
            NodeValue::SoftBreak | NodeValue::LineBreak => return line.push(Inline::Break),
            NodeValue::HtmlInline(html) => return self.html_inline(html, place, line),
            NodeValue::Image(link) => {
                let source = self.source.written(node);
                let alternative = source.and_then(|source| alternative(&without_marks(&source)));
                let alternative = alternative.unwrap_or_else(|| text_of(node));
                let text = if alternative.is_empty() { link.url.clone() } else { alternative };
                return self.link(&link.url, vec![Inline::Text(text)], place, line);
            }
            NodeValue::Strong(_) => Inline::Strong,
            NodeValue::Emph(_) => Inline::Emphasis,
            NodeValue::Strikethrough(_) => Inline::Strike,
            NodeValue::Link(link) if is_bare(node, &link.url) => {
                let text = vec![Inline::Text(decode(&text_of(node)))];
                // As in the web interface, not for a name that starts in another script.
                let host = link.url.split_once("://").map_or("", |(_, rest)| rest);
                if self.in_anchor.get() || !host.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '-')
                {
                    return line.extend(text);
                }
                return self.link(&decode(&link.url), text, place, line);
            }
            NodeValue::Link(link) => {
                let mut label = match place.deeper() {
                    Some(place) => self.inlines(node, Place { links: false, ..place }),
                    None => vec![self.flat(node)],
                };
                // The end of a line at the end of a label is only a blank.
                let end = node.last_child().map(|last| last.data().value.clone());
                if let Some(NodeValue::SoftBreak | NodeValue::LineBreak) = end {
                    if label.pop_if(|last| *last == Inline::Break).is_some() {
                        label.push(Inline::Text(" ".into()));
                    }
                }
                return self.link(&link.url, label, place, line);
            }
            _ => return line.push(Inline::Text(text_of(node))),
        };
        line.push(match place.deeper() {
            Some(place) => mark(self.inlines(node, place)),
            None => self.flat(node),
        });
    }

    /// Any other address than one on the web leaves only its text.
    fn link(&self, url: &str, label: Vec<Inline>, place: Place, line: &mut Vec<Inline>) {
        match WebUrl::new(url).filter(|_| place.links) {
            Some(url) => line.push(Inline::Link { url, label }),
            None => line.extend(label),
        }
    }

    fn html_inline(&self, html: &str, place: Place, line: &mut Vec<Inline>) {
        let starts = |tag: &str| html.get(..tag.len()).is_some_and(|start| start.eq_ignore_ascii_case(tag));
        if starts("<a ") {
            self.in_anchor.set(true);
        } else if starts("</a>") {
            self.in_anchor.set(false);
        }
        let Some(text) = html::plain(html) else {
            return line.push(Inline::Text(html.to_owned()));
        };
        if starts("<br") {
            return line.push(Inline::Break);
        }
        let text = text.replace(['\r', '\n'], " ");
        if text.trim().is_empty() {
            return line.push(Inline::Text(text));
        }
        let Some(place) = self.reader.again(&text, place) else {
            return line.push(Inline::Text(text));
        };
        // What a single tag leaves is a link, or another tag that had this one
        // in it, or anything after a `>` in it. The bracket makes sure that it
        // is read as a line of text and not as a list or HTML of its own.
        let source = Source::as_it_is(format!("({text}"));
        let arena = Arena::new();
        let root = parse_document(&arena, source.text(), &options());
        let page = Page { reader: self.reader, source, in_anchor: Cell::new(false) };
        let start = line.len();
        for paragraph in root.children() {
            line.extend(page.inlines(paragraph, place));
        }
        if let Some(Inline::Text(first)) = line.get_mut(start) {
            *first = first.strip_prefix('(').unwrap_or(first).to_owned();
        }
        if text.ends_with(' ') {
            line.push(Inline::Text(" ".into()));
        }
    }

    /// The bold part of a paragraph that is only that, or that and a colon: it
    /// is meant as a heading. With a blank behind it, it is not one in the web
    /// interface either.
    fn only_bold<'a>(&self, paragraph: Node<'a>) -> Option<Node<'a>> {
        let mut parts = paragraph.children();
        let bold = parts.next().filter(|node| matches!(node.data().value, NodeValue::Strong(_)))?;
        let heading = match parts.next() {
            None => {
                let after = self.source.after(bold);
                after.is_empty() || after.trim().is_empty() && ends_last_item(paragraph)
            }
            Some(node) => matches!(&node.data().value, NodeValue::Text(text) if text.trim() == ":"),
        };
        (heading && parts.next().is_none()).then_some(bold)
    }

    /// Everything below a node that is too deep, as text.
    fn flat(&self, node: Node<'_>) -> Inline {
        self.reader.shortened.set(true);
        Inline::Text(text_of(node))
    }
}

/// Finds the bare addresses that comrak leaves alone and marked does not: after
/// an open bracket, right behind a tag, and short names like `www.x`.
///
/// `source` is what the text was read from: an address with an escape or entity
/// in it was not meant as one.
fn addresses(text: &str, mut source: &str, line: &mut Vec<Inline>) {
    static START: LazyLock<Regex> =
        LazyLock::new(|| html::pattern(r"(?:(?i-u:https?)://|www\.)[a-zA-Z0-9-]"));
    let mut done = 0;
    let mut from = 0;
    let mut missed = 0;
    while let Some(start) = START.find_at(text, from) {
        let web = !start.as_str().starts_with("www.");
        let before = text.get(..start.start()).and_then(|before| before.chars().next_back());
        let free = before.is_none_or(|c| match web {
            true => !c.is_ascii_alphabetic(),
            false => c.is_whitespace() || matches!(c, '*' | '_' | '~' | '('),
        });
        if !free {
            from = start.end();
            continue;
        }
        let rest = text.get(start.start()..).unwrap_or("");
        let address = without_end(rest.split(|c: char| c.is_whitespace() || c == '<').next().unwrap_or(""));
        let Some((written, unread)) = source.split_once(address) else {
            // Each time, all of the source was looked through.
            missed += 1;
            if missed == MAX_MISSED {
                break;
            }
            from = start.end();
            continue;
        };
        source = unread;
        if !web && written.ends_with(';') {
            // Behind an entity, even if that is a blank.
            from = start.end();
            continue;
        }
        let url = if web { address.to_owned() } else { format!("http://{address}") };
        line.push(Inline::Text(text.get(done..start.start()).unwrap_or("").to_owned()));
        let label = vec![Inline::Text(address.to_owned())];
        match WebUrl::new(&url) {
            Some(url) => line.push(Inline::Link { url, label }),
            None => line.extend(label),
        }
        done = start.start() + address.len();
        from = done;
    }
    line.push(Inline::Text(text.get(done..).unwrap_or("").to_owned()));
}

/// An address without the signs that belong to the sentence around it.
fn without_end(address: &str) -> &str {
    let count = |sign: char| address.matches(sign).count();
    let mut extra = count(')').saturating_sub(count('('));
    address.trim_end_matches(|c: char| match c {
        ')' if extra > 0 => {
            extra -= 1;
            true
        }
        _ => matches!(c, '?' | '!' | '.' | ',' | ':' | '*' | '_' | '\'' | '"' | '~' | ';'),
    })
}

/// Whether a block is the end of a list. Blanks behind it are gone in the web
/// interface.
fn ends_last_item(block: Node<'_>) -> bool {
    for node in block.ancestors() {
        if node.next_sibling().is_some() {
            return false;
        }
        if matches!(node.data().value, NodeValue::Item(_) | NodeValue::TaskItem(_)) {
            return true;
        }
    }
    false
}

/// Code that nobody closed ends with the quote or list around it. The blank
/// lines before that are taken for the space behind the quote or list, except
/// that inside of them only the last is.
fn without_blank_lines<'t>(code: Node<'_>, text: &'t str) -> &'t str {
    let Some(around) = code.parent() else { return text };
    let text = if ends_last_item(code) { text.trim_end_matches([' ', '\t']) } else { text };
    match around.data().value {
        NodeValue::Document => text,
        NodeValue::Item(_) | NodeValue::TaskItem(_) if around.next_sibling().is_none() => text.trim_end(),
        _ => text.strip_suffix('\n').unwrap_or(text),
    }
}

/// Whether an item ends with a blank line in code that nobody closed. For the
/// web interface that is space between the items.
fn ends_in_open_code(item: Node<'_>) -> bool {
    let mut last = item.next_sibling().and(Some(item));
    while let Some(node) = last {
        match &node.data().value {
            NodeValue::Item(_) | NodeValue::TaskItem(_) | NodeValue::List(_) => {}
            NodeValue::CodeBlock(code) if code.fenced && !code.closed => {
                return code.literal == "\n" || code.literal.ends_with("\n\n");
            }
            _ => return false,
        }
        last = node.last_child();
    }
    false
}

/// Whether an item ends with a table that has no rows. comrak sees space behind
/// it even if there is none.
fn ends_in_header(item: Node<'_>) -> bool {
    let last = item.last_child();
    last.is_some_and(|last| matches!(last.data().value, NodeValue::Table(_)) && last.children().count() == 1)
}

fn task(item: Node<'_>) -> Option<&'static str> {
    match &item.data().value {
        NodeValue::TaskItem(task) if task.symbol.is_some() => Some("\u{2611} "),
        NodeValue::TaskItem(_) => Some("\u{2610} "),
        _ => None,
    }
}

/// Text over several lines without the marks of the quotes and lists around it.
fn without_marks(text: &str) -> Cow<'_, str> {
    if !text.contains('\n') {
        return Cow::Borrowed(text);
    }
    let lines = text.split('\n').enumerate();
    // The first line starts behind them.
    let lines = lines.map(|(n, line)| if n == 0 { line } else { line.trim_start_matches([' ', '\t', '>']) });
    Cow::Owned(lines.collect::<Vec<_>>().join("\n"))
}

/// The alternative text of a picture as it was written, with its marks: that is
/// how the web interface shows it.
fn alternative(picture: &str) -> Option<String> {
    let text = picture.strip_prefix("![")?;
    let mut found = String::new();
    let mut open = 0;
    let ticks = Ticks::new(text);
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let mut length = c.len_utf8();
        match c {
            '\\' if rest.starts_with(r"\[") || rest.starts_with(r"\]") => {
                rest = rest.get(1..)?;
                length = 1;
            }
            '\\' => length += rest.chars().nth(1).map_or(0, char::len_utf8),
            '`' => length = ticks.code(text.len() - rest.len()),
            '[' => open += 1,
            ']' if open == 0 => return Some(decode(&found)),
            ']' => open -= 1,
            _ => {}
        }
        let (part, next) = rest.split_at_checked(length)?;
        found.push_str(part);
        rest = next;
    }
    None
}

/// Where a text has backticks, by how many stand together.
struct Ticks {
    /// Start and length, in order.
    runs: Vec<(usize, usize)>,
    /// The last start for each length.
    last: HashMap<usize, usize>,
}

impl Ticks {
    fn new(text: &str) -> Ticks {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for (at, _) in text.match_indices('`') {
            match runs.last_mut() {
                Some((start, length)) if *start + *length == at => *length += 1,
                _ => runs.push((at, 1)),
            }
        }
        let last = runs.iter().map(|&(start, length)| (length, start)).collect();
        Ticks { runs, last }
    }

    /// The length of the code that starts here, or of its ticks if they open
    /// none.
    fn code(&self, at: usize) -> usize {
        let first = self.runs.partition_point(|&(start, length)| start + length <= at);
        let mut runs = self.runs.get(first..).unwrap_or(&[]).iter();
        let Some(ticks) = runs.next().map(|&(start, length)| start + length - at) else { return 1 };
        // Without this, each run could be compared with all others.
        if self.last.get(&ticks).is_none_or(|&last| last <= at) {
            return ticks;
        }
        let end = runs.find(|&&(_, length)| length == ticks);
        end.map_or(ticks, |&(start, length)| start + length - at)
    }
}

/// Whether an address stands in the text as it is, without any brackets.
fn is_bare(node: Node<'_>, url: &str) -> bool {
    let place = node.data().sourcepos;
    let text = text_of(node);
    url.ends_with(&text)
        && place.start.line == place.end.line
        && place.end.column + 1 - place.start.column == text.len()
}

/// Replaces entities, which comrak leaves in bare addresses, by what they stand
/// for. With a backslash before all other signs, they are all it finds.
fn decode(address: &str) -> String {
    if !address.contains('&') {
        return address.to_owned();
    }
    // The parser takes blanks away from the ends.
    let blank = [' ', '\t', '\n'];
    let inner = address.trim_matches(blank);
    let start = address.len() - address.trim_start_matches(blank).len();
    let mut text = String::with_capacity(address.len() * 2);
    for c in inner.chars() {
        if c.is_ascii_punctuation() && !matches!(c, '&' | '#' | ';') {
            text.push('\\');
        }
        text.push(c);
    }
    let decoded = text_of(parse_document(&Arena::new(), &text, &options()));
    let decoded = decoded.strip_prefix(' ').unwrap_or(&decoded);
    let end = address.len() - start - inner.len();
    format!("{}{decoded}{}", " ".repeat(start), " ".repeat(end))
}

/// The text below a node, however deep.
fn text_of(node: Node<'_>) -> String {
    let mut text = String::new();
    for node in node.descendants() {
        match &node.data().value {
            NodeValue::Text(part) => text.push_str(part),
            NodeValue::Code(code) => text.push_str(&code.literal),
            NodeValue::CodeBlock(code) => text.push_str(&code.literal),
            NodeValue::SoftBreak | NodeValue::LineBreak | NodeValue::Paragraph => text.push(' '),
            _ => {}
        }
    }
    text
}
