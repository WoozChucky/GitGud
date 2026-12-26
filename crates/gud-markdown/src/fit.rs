//! Where comrak reads a text differently from the web interface, the text is
//! changed a little before it is read again. The changes are blanks, line ends,
//! backslashes, empty comments, a tag, signs that nobody uses, and what
//! [`crate::address`] puts around addresses. None of them can be seen in the
//! tree that comes out.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

use comrak::arena_tree::NodeEdge;
use comrak::nodes::{Node, NodeHtmlBlock, NodeValue};
use regex::Regex;

use crate::address;
use crate::html::pattern;

/// Tags that start HTML wherever they are.
static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^(?:<[!?]|</?(?i-u:script|pre|style|textarea|address|article|aside|base|basefont|blockquote|body|caption|center|col|colgroup|dd|details|dialog|dir|div|dl|dt|fieldset|figcaption|figure|footer|form|frame|frameset|h[1-6]|head|header|hr|html|iframe|legend|li|link|main|menu|menuitem|meta|nav|noframes|ol|optgroup|option|p|param|search|section|summary|table|tbody|td|tfoot|th|thead|title|tr|track|ul)(?:[\s/>]|$))",
    )
});
/// A tag and nothing else in its line.
static ALONE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^</?[a-zA-Z][a-zA-Z0-9-]*(?:[ \t/][^<>]*)?>[ \t]*$"));
/// The marks of list items and of quotes in them.
static ITEM: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?:(?:[-+*]|[0-9]{1,9}[.)])[ \t]+|[ \t>]+)+"));

/// Two signs that are not in the text.
#[derive(Clone, Copy)]
pub(crate) struct Signs {
    /// Before a tag or bracket, so that it starts nothing of its own.
    pub(crate) plain: char,
    /// After a blank, where an address has to end.
    end: char,
}

impl Signs {
    /// `None` for a text that seems to use all of them; it is read as it is.
    fn unused(text: &str) -> Option<Signs> {
        let mut unused = ('\u{e000}'..'\u{e040}').filter(|sign| !text.contains(*sign));
        Some(Signs { plain: unused.next()?, end: unused.next()? })
    }
}

/// A text and where its lines start, to find the things that a tree leaves out.
pub(crate) struct Source {
    text: String,
    lines: Vec<usize>,
    signs: Option<Signs>,
    /// What was put into the text, in order.
    added: Vec<Range<usize>>,
}

/// What is put into the text, or a sign to take out again.
pub(crate) struct Change {
    pub(crate) at: usize,
    pub(crate) put: String,
    /// How much is taken out there.
    pub(crate) out: usize,
}

impl Change {
    pub(crate) fn put(at: usize, put: impl Into<String>) -> Change {
        Change { at, put: put.into(), out: 0 }
    }
}

impl Source {
    pub(crate) fn new(text: String) -> Source {
        let signs = Signs::unused(&text);
        let source = Source::with(text, signs, Vec::new());
        let mut changes = source.tags();
        // comrak finds no definition that ends with the text behind a `>`.
        if source.signs.is_some() && source.text.ends_with('>') {
            changes.push(Change::put(source.text.len(), LAST_LINE_END));
        }
        source.changed(changes)
    }

    fn with(text: String, signs: Option<Signs>, added: Vec<Range<usize>>) -> Source {
        let next = text.match_indices('\n').map(|(end, _)| end + 1);
        let lines = std::iter::once(0).chain(next).collect();
        Source { text, lines, signs, added }
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    fn at(&self, line: usize, column: usize) -> Option<usize> {
        Some(self.lines.get(line.checked_sub(1)?)? + column.checked_sub(1)?)
    }

    /// What follows a node in its last line.
    pub(crate) fn after(&self, node: Node<'_>) -> &str {
        let end = node.data().sourcepos.end;
        let rest = self.at(end.line, end.column + 1).and_then(|start| self.text.get(start..));
        rest.and_then(|rest| rest.lines().next()).unwrap_or("")
    }

    pub(crate) fn start(&self, node: Node<'_>) -> Option<usize> {
        let start = node.data().sourcepos.start;
        self.at(start.line, start.column)
    }

    pub(crate) fn range(&self, node: Node<'_>) -> Option<Range<usize>> {
        let end = node.data().sourcepos.end;
        Some(self.start(node)?..self.at(end.line, end.column + 1)?)
    }

    /// What a node was read from. Over several lines, the marks of quotes and
    /// lists around it are in there too.
    pub(crate) fn of(&self, node: Node<'_>) -> Option<&str> {
        self.text.get(self.range(node)?)
    }

    /// The same without what was put in, as the author wrote it.
    pub(crate) fn written(&self, node: Node<'_>) -> Option<Cow<'_, str>> {
        let Range { mut start, end } = self.range(node)?;
        let whole = self.text.get(start..end)?;
        let mut added = self.added_in(start..end).peekable();
        if added.peek().is_none() {
            return Some(Cow::Borrowed(whole));
        }
        let mut text = String::with_capacity(whole.len());
        for added in added {
            text.push_str(self.text.get(start..added.start).unwrap_or(""));
            start = added.end;
        }
        text.push_str(self.text.get(start..end).unwrap_or(""));
        Some(Cow::Owned(text))
    }

    /// What was put into a part of the text or over its ends.
    pub(crate) fn added_in(&self, part: Range<usize>) -> impl Iterator<Item = &Range<usize>> {
        let first = self.added.partition_point(|added| added.end <= part.start);
        self.added.iter().skip(first).take_while(move |added| added.start < part.end)
    }

    /// What was put into the text to make a node, from where the node starts.
    fn own(&self, node: Node<'_>) -> Option<&str> {
        let at = self.start(node)?;
        let added = self.added_in(at..at + 1).next()?;
        self.text.get(at..added.end)
    }

    /// Whether a node was put in for something to be between two marks.
    pub(crate) fn is_between(&self, node: Node<'_>) -> bool {
        self.own(node) == Some(BETWEEN)
    }

    pub(crate) fn has_blank_line(&self, node: Node<'_>) -> bool {
        self.of(node).is_none_or(|source| source.lines().any(is_blank))
    }

    /// Takes the signs out of a text from the tree.
    pub(crate) fn clean(&self, text: &mut String) {
        let Some(signs) = self.signs else { return };
        if text.contains(signs.end) {
            *text = text.replace([' ', signs.end].iter().collect::<String>().as_str(), "");
        }
        if text.contains(signs.plain) {
            text.retain(|c| c != signs.plain);
        }
    }

    pub(crate) fn clean_tree(&self, root: Node<'_>) {
        if self.added.is_empty() {
            return;
        }
        for node in root.descendants() {
            if self.own(node) == Some(address::WWW_START) {
                if let Some(label) = node.first_child() {
                    if let NodeValue::Text(text) = &mut label.data_mut().value {
                        *text = text.strip_prefix("http://").unwrap_or(text).to_owned().into();
                    }
                }
            }
            match &mut node.data_mut().value {
                NodeValue::Text(text) => self.clean(text.to_mut()),
                NodeValue::Code(code) => self.clean(&mut code.literal),
                NodeValue::CodeBlock(code) => self.clean(&mut code.literal),
                NodeValue::HtmlBlock(html) => self.clean(&mut html.literal),
                NodeValue::HtmlInline(html) => self.clean(html),
                NodeValue::Link(link) | NodeValue::Image(link) => self.clean(&mut link.url),
                _ => {}
            }
        }
    }

    fn changed(self, mut changes: Vec<Change>) -> Source {
        if changes.is_empty() {
            return self;
        }
        changes.sort_by_key(|change| change.at);
        // For what comes after the last change.
        changes.push(Change::put(self.text.len(), ""));
        let mut text = String::with_capacity(self.text.len() + changes.len() * 4);
        let mut added = Vec::with_capacity(self.added.len() + changes.len());
        let mut before = self.added.into_iter().peekable();
        let mut done = 0;
        for change in changes {
            while let Some(range) = before.next_if(|range| range.start < change.at) {
                // Otherwise it was taken out.
                if let Some(from) = range.start.checked_sub(done) {
                    added.push(text.len() + from..text.len() + from + range.len());
                }
            }
            text.push_str(self.text.get(done..change.at).unwrap_or(""));
            if !change.put.is_empty() {
                added.push(text.len()..text.len() + change.put.len());
                text.push_str(&change.put);
            }
            done = done.max(change.at + change.out);
        }
        Source::with(text, self.signs, added)
    }

    /// The text to read instead, or the same one if the tree is right. One kind
    /// of change at a time: another block makes other marks, and an address takes
    /// the marks in it away.
    pub(crate) fn fitted(self, root: Node<'_>) -> Result<Source, Source> {
        let Some(signs) = self.signs else { return Ok(self) };
        let kinds = [Source::blocks, Source::addresses, Source::all_marks];
        let changes = kinds.iter().map(|find| find(&self, root, signs)).find(|changes| !changes.is_empty());
        match changes {
            Some(changes) => Err(self.changed(changes)),
            None => Ok(self),
        }
    }

    fn blocks(&self, root: Node<'_>, signs: Signs) -> Vec<Change> {
        let mut changes = Vec::new();
        // The last line that `after_tag_item` has been through.
        let mut looked = 0;
        for node in root.descendants() {
            match &node.data().value {
                NodeValue::HtmlBlock(html) if html.block_type == 7 => {
                    let known = node.data().sourcepos.start.line <= looked;
                    let at = self.start(node).filter(|_| !known && continues(node));
                    changes.extend(at.map(|at| Change::put(at, signs.plain)));
                    self.after_tag_item(node, signs, &mut looked, &mut changes);
                }
                NodeValue::Paragraph | NodeValue::Heading(_) => {
                    // Only definitions were before this tag, so it is HTML of its own.
                    let at = self.start(node);
                    let rest = at.and_then(|at| self.text.get(at..));
                    if let (Some(at), true) = (at, rest.is_some_and(|rest| rest.starts_with(signs.plain))) {
                        changes.extend(self.line_before(node));
                        changes.push(Change { at, put: String::new(), out: signs.plain.len_utf8() });
                    }
                    changes.extend(self.no_text(node));
                    self.after_tag_item(node, signs, &mut looked, &mut changes);
                }
                NodeValue::Table(_) => changes.extend(self.definitions(node)),
                _ => {}
            }
        }
        changes
    }

    fn all_marks(&self, root: Node<'_>, signs: Signs) -> Vec<Change> {
        let mut changes = Vec::new();
        // How many pictures a node is in. Their text is shown as it was written.
        let mut pictures = 0;
        for edge in root.traverse() {
            let (node, starts) = match edge {
                NodeEdge::Start(node) => (node, true),
                NodeEdge::End(node) => (node, false),
            };
            let picture = matches!(node.data().value, NodeValue::Image(_));
            if !starts {
                pictures -= usize::from(picture);
                continue;
            }
            if pictures > 0 {
                pictures += usize::from(picture);
                continue;
            }
            match &node.data().value {
                NodeValue::Paragraph
                | NodeValue::Heading(_)
                | NodeValue::TableCell
                | NodeValue::Strong(_)
                | NodeValue::Emph(_)
                | NodeValue::Strikethrough(_) => self.marks(node, signs, &mut changes),
                NodeValue::Link(_) | NodeValue::Image(_) => {
                    changes.extend(self.blank_label(node).map(|at| Change::put(at, signs.plain)));
                    // A bare address has no marks in it.
                    if !picture && self.of(node).is_some_and(|source| source.starts_with('[')) {
                        self.marks(node, signs, &mut changes);
                    }
                    pictures += usize::from(picture);
                }
                _ => {}
            }
        }
        changes
    }

    /// Whether a change would be seen: what was text when it was made can be
    /// code after the next one. Signs are taken out of code as well.
    pub(crate) fn shows_change(&self, root: Node<'_>) -> bool {
        let Some(signs) = self.signs else { return false };
        let put = |added: &Range<usize>| self.text.get(added.clone()).unwrap_or("");
        let seen = |added: &Range<usize>| {
            let put = put(added);
            put != LAST_LINE_END && !put.contains(signs.end) && !put.trim_matches(signs.plain).is_empty()
        };
        if !self.added.iter().any(seen) {
            return false;
        }
        // Blanks before a line that was moved in count only in blocks of code.
        let block = |node: Node<'_>| matches!(node.data().value, NodeValue::CodeBlock(_));
        let inside = |node: Node<'_>| {
            let Some(Range { start, end }) = self.range(node) else { return true };
            let mut added = self.added_in(start..end);
            added.any(|added| seen(added) && (block(node) || !put(added).trim().is_empty()))
        };
        let is_address = |node| matches!(self.own(node), Some(address::START | address::WWW_START));
        root.descendants().any(|node| match &node.data().value {
            NodeValue::Code(_) | NodeValue::CodeBlock(_) => inside(node),
            NodeValue::HtmlBlock(html) => html.literal.trim() != EMPTY_COMMENT && inside(node),
            NodeValue::HtmlInline(html) => html != EMPTY_COMMENT && !self.is_between(node) && inside(node),
            // A backslash or an entity is not in the text that comes out.
            NodeValue::Text(_) => {
                let html = |added: &Range<usize>| put(added).contains(['<', '>']);
                !node.parent().is_some_and(is_address)
                    && self.range(node).is_none_or(|range| self.added_in(range).any(html))
            }
            NodeValue::Link(link) | NodeValue::Image(link) => {
                let bare = self.of(node).is_some_and(|source| !source.starts_with(['[', '!']));
                let put_in = [EMPTY_COMMENT, BETWEEN].iter().any(|put| link.url.contains(put));
                put_in || bare && !is_address(node) && inside(node)
            }
            _ => false,
        })
    }

    /// A line with only a tag goes on with the paragraph or table before it.
    /// comrak lets it end the table, and the list or quote if the line does not
    /// repeat their marks. This finds most such lines, `fitted` the rest and
    /// those that are none.
    fn tags(&self) -> Vec<Change> {
        let mut changes = Vec::new();
        let Some(signs) = self.signs.filter(|_| self.text.contains('<')) else { return changes };
        // How many quotes the paragraph or table is in that could go on.
        let mut paragraph = None;
        let mut in_html = false;
        for (start, line) in self.lines.iter().filter_map(|&start| Some((start, self.text.get(start..)?))) {
            let line = line.split('\n').next().unwrap_or("");
            let inner = line.trim_start_matches([' ', '\t', '>']);
            if inner.is_empty() {
                (paragraph, in_html) = (None, false);
                continue;
            }
            if in_html {
                continue;
            }
            let marks = line.len() - inner.len();
            let quotes = line.bytes().take(marks).filter(|&mark| mark == b'>').count();
            if paragraph.is_some_and(|around| quotes <= around)
                && ALONE.is_match(inner)
                && !BLOCK.is_match(inner)
            {
                changes.push(Change::put(start + marks, signs.plain));
                continue;
            }
            let inner = without_item(inner);
            in_html = BLOCK.is_match(inner) || ALONE.is_match(inner);
            // The address of a definition can be in the next line.
            let other = is_other(inner) || inner.ends_with("]:");
            paragraph = (!in_html && !other).then_some(quotes);
        }
        changes
    }

    /// A line and the length of the marks of quotes and blanks before its text.
    fn line(&self, line: usize) -> Option<(usize, &str, usize)> {
        let start = self.at(line, 1)?;
        let text = self.text.get(start..)?.split('\n').next()?;
        Some((start, text, text.len() - text.trim_start_matches([' ', '\t', '>']).len()))
    }

    /// Lines after an item that is only a tag belong to the item, as they do
    /// after any other text. comrak ends the list there. Looks at all lines up
    /// to a blank one at once, because one item follows the other.
    fn after_tag_item(&self, block: Node<'_>, signs: Signs, looked: &mut usize, changes: &mut Vec<Change>) {
        if block.data().sourcepos.start.line <= *looked {
            return;
        }
        let mut item = block.previous_sibling();
        while let Some(node) = item {
            match &node.data().value {
                NodeValue::HtmlBlock(html) if html.block_type == 7 && follows(node, block) => break,
                NodeValue::List(_) | NodeValue::Item(_) | NodeValue::TaskItem(_) => {}
                _ => return,
            }
            item = node.last_child();
        }
        let Some(item) = item.map(|item| item.data().sourcepos.start) else { return };
        // How far lines have to be moved in, or nothing after an item with text.
        // A blank more does no harm, one less would: behind the `>` of a quote it
        // does not count, and a tab counts for several.
        let width = |marks: &str| marks.len() + marks.matches('\t').count() * 3 + 1;
        let marks = self.line(item.line).and_then(|(_, text, _)| text.get(..item.column - 1));
        let mut indent = marks.map(width);
        let quotes = |text: &str| {
            text.bytes().take_while(|mark| b" >".contains(mark)).filter(|&mark| mark == b'>').count()
        };
        let around = self.line(item.line).map_or(0, |(_, text, _)| quotes(text));
        for number in block.data().sourcepos.start.line.. {
            let Some((start, line, marks)) = self.line(number) else { return };
            let inner = line.get(marks..).unwrap_or("");
            if inner.is_empty() || quotes(line) != around || is_other(inner) || BLOCK.is_match(inner) {
                return;
            }
            *looked = number;
            let content = without_item(inner);
            if content.len() < inner.len() {
                if is_other(content) || BLOCK.is_match(content) {
                    return;
                }
                let marks = line.get(..line.len() - content.len()).unwrap_or("");
                indent = ALONE.is_match(content).then(|| width(marks));
            } else if let Some(indent) = indent {
                changes.push(Change::put(start + marks, " ".repeat(indent.saturating_sub(marks))));
            } else if ALONE.is_match(inner) {
                changes.push(Change::put(start + marks, signs.plain));
            }
        }
    }

    /// Definitions of links directly above a table: comrak takes them for text.
    /// An empty comment ends their paragraph.
    fn definitions(&self, table: Node<'_>) -> Option<Change> {
        let above = table.previous_sibling()?;
        if !matches!(above.data().value, NodeValue::Paragraph)
            || !follows(above, table)
            || !self.of(above)?.starts_with('[')
        {
            return None;
        }
        self.line_before(table)
    }

    /// Directly after definitions of links, comrak takes a rule of dashes and an
    /// empty item for text. No other paragraph starts with such a line.
    fn no_text(&self, paragraph: Node<'_>) -> Option<Change> {
        let first = self.of(paragraph)?.lines().next()?.trim_end();
        let rule = first.len() > 2 && first.bytes().all(|sign| sign == b'-');
        let item = first.len() < 12 && without_item(&format!("{first} ")).is_empty();
        (rule || item).then(|| self.line_before(paragraph)).flatten()
    }

    /// Whether a sign stands behind a backslash that belongs to it.
    pub(crate) fn is_escaped(&self, at: usize) -> bool {
        let before = self.text.as_bytes().get(..at).unwrap_or(&[]);
        before.iter().rev().take_while(|&&sign| sign == b'\\').count() % 2 == 1
    }

    /// Whether the bracket that was opened before `at` could be the text of a
    /// link for marked: one without other brackets, or with pairs of them, two
    /// deep at most, and the name of a definition behind it.
    fn starts_label(&self, at: usize, end: usize) -> bool {
        let rest = self.text.as_bytes().get(at..end).unwrap_or(&[]);
        let mut signs = rest.iter();
        let (mut depth, mut pairs) = (0, false);
        while let Some(sign) = signs.next() {
            match sign {
                b'\\' => drop(signs.next()),
                b'[' if depth == 2 => return false,
                b'[' => (depth, pairs) = (depth + 1, true),
                b']' if depth > 0 => depth -= 1,
                b']' if !pairs => return true,
                b']' => {
                    let name = signs.as_slice().strip_prefix(b"[").unwrap_or(&[]);
                    return name
                        .iter()
                        .position(|sign| b"[]".contains(sign))
                        .is_some_and(|close| close > 0 && name.get(close) == Some(&b']'));
                }
                _ => {}
            }
        }
        false
    }

    /// Whether an address can start in the middle of a text that goes up to `end`.
    pub(crate) fn can_start(&self, at: usize, www: bool, end: usize) -> bool {
        let before = self.text.get(..at).and_then(|before| before.chars().next_back());
        before.is_none_or(|c| match www {
            false => !c.is_ascii_alphabetic(),
            true if c.is_whitespace() || matches!(c, '*' | '_' | '~' | '(') => true,
            // Such a bracket is read for itself.
            true if c == '[' && self.starts_label(at, end) => true,
            true => c.is_ascii_punctuation() && self.is_escaped(at - 1),
        })
    }

    /// Whether a line starts with more blanks than those that put it into
    /// `parent`, which is an item or no list at all.
    pub(crate) fn is_moved_in(&self, line: usize, parent: Node<'_>) -> bool {
        let Some((_, line, marks)) = self.line(line) else { return false };
        let item = match &parent.data().value {
            NodeValue::Item(_) | NodeValue::TaskItem(_) => Some(parent.data().sourcepos.start),
            _ => None,
        };
        let item = item.and_then(|item| self.line(item.line)?.1.split_at_checked(item.column - 1));
        let content = item.map_or(0, |(before, item)| {
            let mark = item.trim_start_matches(|c: char| c.is_ascii_digit()).get(1..).unwrap_or("");
            let mark = item.get(..item.len() - mark.len()).unwrap_or("");
            let text = item.trim_start_matches(mark);
            let blanks = text.get(..text.len() - text.trim_start_matches([' ', '\t']).len()).unwrap_or("");
            let start = width(&format!("{before}{mark}"));
            let text = width(&format!("{before}{mark}{blanks}"));
            // Without a text, or before code, only one blank belongs to the mark.
            if text - start > 4 || blanks.len() == item.len() - mark.len() {
                start + 1
            } else {
                text
            }
        });
        width(line.get(..marks).unwrap_or("")) > content
    }

    pub(crate) fn ends_in_blank(&self, block: Node<'_>) -> bool {
        self.line(block.data().sourcepos.end.line).is_some_and(|(_, line, _)| line.ends_with([' ', '\t']))
    }

    /// Some HTML as marked cuts it out: with the end of its last line, but not
    /// if an empty line follows.
    pub(crate) fn html<'h>(&self, node: Node<'_>, html: &'h NodeHtmlBlock) -> &'h str {
        let text = html.literal.trim_end_matches('\n');
        let next = node.data().sourcepos.start.line + html.literal.matches('\n').count();
        let Some((start, line, marks)) = self.line(next) else { return text };
        // Where a tag ends some HTML, only what is behind the marks counts.
        let blanks =
            || html.block_type < 6 && node.parent().is_some_and(|parent| self.is_moved_in(next, parent));
        let own_end = || {
            let put = self.added.last().filter(|added| added.end == start);
            put.is_none_or(|added| self.text.get(added.clone()) != Some(LAST_LINE_END))
        };
        let kept = marks < line.len() || start == self.text.len() && own_end() || blanks();
        if kept {
            html.literal.get(..=text.len()).unwrap_or(text)
        } else {
            text
        }
    }

    /// An empty comment in a line of its own before a block.
    fn line_before(&self, block: Node<'_>) -> Option<Change> {
        let start = block.data().sourcepos.start;
        let line = self.at(start.line, 1)?;
        let marks = self.text.get(line..self.at(start.line, start.column)?)?;
        let known = marks.trim_matches([' ', '\t', '>']).is_empty();
        known.then(|| Change::put(line, format!("{marks}{EMPTY_COMMENT}\n")))
    }

    /// Where the `[ ]` in `[a][ ]` starts, which belongs to the text.
    fn blank_label(&self, link: Node<'_>) -> Option<usize> {
        let source = self.of(link)?;
        let inner = source.strip_suffix(']')?;
        let before = inner.trim_end();
        let label = before.len().checked_sub(1)?;
        (before.len() < inner.len() && before.ends_with("][")).then_some(self.start(link)? + label)
    }

    /// Looks at the marks that comrak left as text directly in a node.
    fn marks(&self, parent: Node<'_>, signs: Signs, changes: &mut Vec<Change>) {
        let mut open = Open::default();
        if let NodeValue::Strong(_) | NodeValue::Emph(_) | NodeValue::Strikethrough(_) = &parent.data().value
        {
            if let Some(run) = self.start(parent).and_then(|at| self.run_around(at)) {
                open.push(run);
            }
        }
        let mut strikes = Vec::new();
        let mut others = Open::default();
        for node in parent.children() {
            let (Some(at), Some(source)) = (self.start(node), self.of(node)) else { continue };
            match &node.data().value {
                NodeValue::Text(_) => {
                    for run in self.runs(at, source) {
                        if open.close(&run).is_none() && run.opens {
                            open.push(run);
                        }
                        if run.sign == b'~' && run.length <= 2 {
                            strikes.push(run);
                        } else if run.sign != b'~' {
                            self.beside_strike(run, &mut others, changes);
                        }
                    }
                }
                // An address takes in all signs up to a blank. In the web
                // interface, marks around it end where they are closed. Those
                // that are opened in an address, as in `/__init__.py`, are none,
                // but what closes them closes nothing else.
                NodeValue::Link(link) if link.url.ends_with(source) => {
                    let mut in_address = true;
                    for run in self.runs(at, source) {
                        match open.close(&run) {
                            Some(start) if in_address && !start.in_address => {
                                changes
                                    .push(Change::put(run.at, [' ', signs.end].iter().collect::<String>()));
                                in_address = false;
                            }
                            None if run.opens => open.push(Run { in_address, ..run }),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        unpaired(&strikes, changes);
    }

    /// The whole run that a mark is part of, unless it is so long that nobody
    /// meant it: each of its signs can be a mark in a mark.
    fn run_around(&self, at: usize) -> Option<Run> {
        let (before, after) = self.text.as_bytes().split_at_checked(at)?;
        let sign = after.first()?;
        let count =
            |signs: &mut dyn Iterator<Item = &u8>| signs.take(100).take_while(|&next| next == sign).count();
        let first = at - count(&mut before.iter().rev());
        if at - first + count(&mut after.iter()) >= 100 {
            return None;
        }
        self.runs(first, self.text.get(first..at + 1)?).into_iter().next()
    }

    /// comrak looks past a `~` beside other marks, so that it does not see the
    /// marks in `~a~**"b"**`. A tag between them is something to see.
    fn beside_strike(&self, run: Run, open: &mut Open, changes: &mut Vec<Change>) {
        let Some(start) = open.close(&run) else {
            if run.opens {
                open.push(run);
            }
            return;
        };
        let start = start.at;
        let end = run.at + run.length;
        let strike = |at: usize| self.text.as_bytes().get(at) == Some(&b'~');
        if start.checked_sub(1).is_some_and(strike) {
            changes.push(Change::put(start, BETWEEN));
        }
        // The web interface looks past it as well behind a `*`.
        if run.sign == b'_' && strike(end) {
            changes.push(Change::put(end, BETWEEN));
        }
    }

    /// The runs of marks in a part of the text, without those after a backslash.
    fn runs(&self, start: usize, part: &str) -> Vec<Run> {
        let mut runs = Vec::new();
        let bytes = part.as_bytes();
        // A part can start behind the backslash that belongs to its first sign.
        let mut at = usize::from(self.is_escaped(start));
        while let Some(&sign) = bytes.get(at) {
            if !matches!(sign, b'*' | b'_' | b'~') {
                at += if sign == b'\\' { 2 } else { 1 };
                continue;
            }
            let from = start + at;
            let all = self.text.as_bytes().get(from..).unwrap_or(&[]);
            let length = all.iter().take_while(|&&next| next == sign).count();
            let before = self.text.get(..from).and_then(|text| text.chars().next_back());
            let after = self.text.get(from + length..).and_then(|text| text.chars().next());
            let (before, after) = (Beside::new(before), Beside::new(after));
            let left = after == Beside::Letter || after == Beside::Sign && before != Beside::Letter;
            let right = before == Beside::Letter || before == Beside::Sign && after != Beside::Letter;
            let word = sign == b'_';
            runs.push(Run {
                at: from,
                sign,
                length,
                opens: left && (!word || !right || before == Beside::Sign),
                closes: right && (!word || !left || after == Beside::Sign),
                in_address: false,
            });
            at += length;
        }
        runs
    }
}

const LAST_LINE_END: &str = "\n";
/// What the change for definitions leaves in the tree.
pub(crate) const EMPTY_COMMENT: &str = "<!---->";
/// Goes between two marks. A comment would be text behind another one that is
/// not closed.
const BETWEEN: &str = "<z->";

#[derive(Clone, Copy)]
struct Run {
    at: usize,
    sign: u8,
    length: usize,
    opens: bool,
    closes: bool,
    /// Whether it is only a part of an address.
    in_address: bool,
}

/// The runs that can still be closed.
#[derive(Default)]
struct Open {
    runs: Vec<Run>,
    /// How many there are of a sign and length, so as not to look for none.
    counts: HashMap<(u8, usize), usize>,
}

impl Open {
    fn push(&mut self, run: Run) {
        *self.counts.entry((run.sign, run.length)).or_default() += 1;
        self.runs.push(run);
    }

    /// The run that `end` closes. Those behind it are gone, too.
    fn close(&mut self, end: &Run) -> Option<Run> {
        let same = (end.sign, end.length);
        if !end.closes || self.counts.get(&same).is_none_or(|&count| count == 0) {
            return None;
        }
        while let Some(run) = self.runs.pop() {
            if let Some(count) = self.counts.get_mut(&(run.sign, run.length)) {
                *count -= 1;
            }
            if (run.sign, run.length) == same {
                return Some(run);
            }
        }
        None
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Beside {
    Blank,
    Sign,
    Letter,
}

impl Beside {
    pub(crate) fn new(c: Option<char>) -> Beside {
        static SIGN: LazyLock<Regex> = LazyLock::new(|| pattern(r"[\p{P}\p{S}]"));
        match c {
            None => Beside::Blank,
            Some(c) if c.is_whitespace() => Beside::Blank,
            Some(c) if c.is_ascii_punctuation() => Beside::Sign,
            Some(c) if !c.is_ascii() && SIGN.is_match(c.encode_utf8(&mut [0; 4])) => Beside::Sign,
            Some(_) => Beside::Letter,
        }
    }
}

/// Whether a line holds nothing but the marks of quotes.
pub(crate) fn is_blank(line: &str) -> bool {
    line.trim_matches([' ', '\t', '>']).is_empty()
}

/// The columns up to the end of the marks before a text, from the last quote.
fn width(marks: &str) -> usize {
    let mut width = 0;
    let mut start = 0;
    let mut quote = false;
    for mark in marks.chars() {
        width += if mark == '\t' { 4 - width % 4 } else { 1 };
        // The first blank behind a quote belongs to it.
        if mark == '>' || quote && mark == ' ' {
            start = width;
        }
        quote = mark == '>';
    }
    width - start
}

/// A line without the marks of the items and quotes that start in it.
pub(crate) fn without_item(inner: &str) -> &str {
    ITEM.find(inner).map_or(inner, |item| inner.get(item.end()..).unwrap_or(""))
}

/// Whether a line is no text, apart from tags.
fn is_other(inner: &str) -> bool {
    inner.starts_with('#')
        || inner.starts_with("```")
        || inner.starts_with("~~~")
        || inner.trim_matches(['-', '=', '*', '_', ' ', '\t']).is_empty()
}

/// Whether a block starts in the line after a table, or after a paragraph
/// inside the block before.
fn continues(block: Node<'_>) -> bool {
    let mut before = block.previous_sibling();
    if let Some(table) = before.filter(|node| matches!(node.data().value, NodeValue::Table(_))) {
        return follows(table, block);
    }
    while let Some(node) = before {
        if matches!(node.data().value, NodeValue::Paragraph) {
            return follows(node, block);
        }
        before = node.last_child();
    }
    false
}

/// Whether there is no blank line between two blocks.
fn follows(above: Node<'_>, below: Node<'_>) -> bool {
    above.data().sourcepos.end.line + 1 == below.data().sourcepos.start.line
}

/// comrak gives up on `~~a ~1 b~~` because of the single `~`. A backslash
/// before all that do not belong to a pair lets it find the pair.
fn unpaired(runs: &[Run], changes: &mut Vec<Change>) {
    let mut open: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
    let mut pairs = Vec::new();
    for (index, run) in runs.iter().enumerate() {
        let Some(open) = open.get_mut(run.length - 1) else { continue };
        match open.pop_if(|_| run.closes) {
            Some(start) => pairs.push((start, index)),
            None if run.opens => open.push(index),
            None => {}
        }
    }
    pairs.sort_unstable();
    // The ends of the pairs around, the innermost last.
    let mut around: Vec<usize> = Vec::new();
    let mut pairs = pairs.into_iter().peekable();
    for (index, run) in runs.iter().enumerate() {
        if around.pop_if(|end| *end == index).is_some() {
            continue;
        }
        if let Some((_, end)) = pairs.next_if(|(start, _)| *start == index) {
            if around.last().is_none_or(|last| end < *last) {
                around.push(end);
                continue;
            }
        }
        if !around.is_empty() {
            changes.extend((0..run.length).map(|sign| Change::put(run.at + sign, "\\")));
        }
    }
}
