//! The bare addresses and comments that comrak leaves alone and marked does
//! not. An address after an open bracket, right behind a tag or with a short
//! name like `www.x` would be cut at the marks in it. Written as `<address>`,
//! it is a link for comrak as well, and what is in it no longer counts.

use std::ops::Range;
use std::sync::LazyLock;

use comrak::arena_tree::NodeEdge;
use comrak::nodes::{Node, NodeValue};
use regex::Regex;

use crate::fit::{Beside, Change, Signs, Source};
use crate::html::pattern;

/// What is put before an address, and before one without a scheme.
pub(crate) const START: &str = "<";
pub(crate) const WWW_START: &str = "<http://";

impl Source {
    /// The changes for all of them.
    pub(crate) fn addresses(&self, root: Node<'_>, signs: Signs) -> Vec<Change> {
        let mut walk = Walk {
            source: self,
            signs,
            block: 0..0,
            ends: Vec::new(),
            brackets: Vec::new(),
            in_link: 0,
            in_anchor: false,
            done: 0,
            last_comment: None,
            changes: Vec::new(),
        };
        if ["://", "www.", "<!--"].iter().any(|sign| self.text().contains(sign)) {
            for edge in root.traverse() {
                match edge {
                    NodeEdge::Start(node) => walk.enter(node),
                    NodeEdge::End(node) => walk.leave(node),
                }
            }
        }
        walk.changes
    }
}

struct Walk<'s> {
    source: &'s Source,
    signs: Signs,
    /// The paragraph, heading or cell.
    block: Range<usize>,
    /// Where the marks around the current place are closed, the innermost last.
    /// An address does not go on behind that.
    ends: Vec<usize>,
    /// The open brackets of this block, `None` for one in an address.
    brackets: Vec<Option<usize>>,
    /// How many links and pictures the current place is in.
    in_link: usize,
    /// As in [`crate::read`]: after an `<a>` and before its end.
    in_anchor: bool,
    /// The end of the last address or comment. Nodes that start before it are
    /// none in the web interface.
    done: usize,
    /// Where the last end of a comment in this block is, once it was looked for.
    last_comment: Option<Option<usize>>,
    changes: Vec<Change>,
}

impl Walk<'_> {
    fn enter(&mut self, node: Node<'_>) {
        match &node.data().value {
            NodeValue::Paragraph | NodeValue::Heading(_) | NodeValue::TableCell => {
                self.block = self.source.range(node).unwrap_or(0..0);
                self.last_comment = None;
                self.brackets.clear();
                self.ends = vec![self.block.end];
            }
            NodeValue::Strong(_) | NodeValue::Emph(_) | NodeValue::Strikethrough(_) => {
                let around = self.end();
                let real = self.source.start(node).is_some_and(|start| start >= self.done);
                let end = node.last_child().and_then(|last| self.source.range(last)).filter(|_| real);
                self.ends.push(end.map_or(around, |inner| inner.end.min(around)));
            }
            NodeValue::Link(_) | NodeValue::Image(_) => {
                self.in_link += 1;
                // One that comrak found. Those put in `<>` are through already.
                let bare = |range: &Range<usize>| {
                    let text = self.source.text().get(range.clone()).unwrap_or("");
                    !text.starts_with(['<', '[', '!'])
                };
                if let Some(range) = self.source.range(node).filter(bare) {
                    self.brackets(range, true);
                }
            }
            NodeValue::HtmlInline(html) => {
                self.in_anchor = in_anchor(html, self.in_anchor);
                if let Some(at) = self.source.start(node).filter(|_| html.starts_with("<!--")) {
                    self.comment(at);
                }
            }
            NodeValue::Text(_) => {
                if let Some(range) = self.source.range(node) {
                    self.text(range);
                }
            }
            _ => {}
        }
    }

    /// Where an address ends at the latest.
    fn end(&self) -> usize {
        self.ends.last().copied().unwrap_or(0)
    }

    fn leave(&mut self, node: Node<'_>) {
        match &node.data().value {
            NodeValue::Strong(_) | NodeValue::Emph(_) | NodeValue::Strikethrough(_) => {
                self.ends.pop();
            }
            NodeValue::Link(_) | NodeValue::Image(_) => self.in_link -= 1,
            _ => {}
        }
    }

    fn text(&mut self, range: Range<usize>) {
        static FOUND: LazyLock<Regex> =
            LazyLock::new(|| pattern(r"<!--|(?:(?i-u:https?|ftp)://|www\.)[a-zA-Z0-9-]"));
        let source = self.source;
        let mut from = range.start.max(self.done);
        while let Some(found) = source.text().get(from..range.end).and_then(|rest| FOUND.find(rest)) {
            let at = from + found.start();
            self.brackets(from..at, false);
            from = at + found.len();
            if found.as_str() == "<!--" {
                self.comment(at);
            } else if self.in_link == 0 && !self.in_anchor {
                let www = found.as_str().starts_with("www.");
                // Behind another node, anything can start.
                if at == range.start || source.can_start(at, www, self.end()) {
                    self.address(at, www);
                }
            }
            from = from.max(self.done);
        }
        self.brackets(from..range.end, false);
    }

    /// A bracket that is closed in an address starts no link. An entity makes it
    /// one of the text.
    fn brackets(&mut self, part: Range<usize>, in_address: bool) {
        if self.in_link > 0 && !in_address {
            return;
        }
        let source = self.source;
        let start = part.start;
        for (index, sign) in source.text().get(part).unwrap_or("").match_indices(['[', ']']) {
            let at = start + index;
            if !in_address && source.is_escaped(at) {
                continue;
            }
            if sign == "[" {
                self.brackets.push((!in_address).then_some(at));
            } else if let Some(open) = self.brackets.pop().flatten().filter(|_| in_address) {
                self.changes.push(Change { at: open, put: "&#91;".to_owned(), out: 1 });
            }
        }
    }

    fn address(&mut self, at: usize, www: bool) {
        let end = self.end();
        let rest = self.source.text().get(at..end).unwrap_or("");
        let blank = |c: char| c.is_whitespace() && c != '\u{85}' || c == '\u{feff}' || c == '<';
        let address = without_end(rest.split(blank).next().unwrap_or(""));
        if address.is_empty() {
            return;
        }
        self.done = at + address.len();
        self.brackets(at..self.done, true);
        // A sign keeps the marks beside the address what they are, and the
        // address from being the one of a link.
        let plain = self.signs.plain;
        if at > self.block.start {
            self.changes.push(Change::put(at, plain));
        }
        self.changes.push(Change::put(at, if www { WWW_START } else { START }));
        for (index, c) in address.char_indices().filter(|(_, c)| *c == '>' || c.is_ascii_control()) {
            self.changes.push(Change { at: at + index, put: format!("&#{};", u32::from(c)), out: 1 });
        }
        // An earlier change was made for a mark that is none.
        self.changes.extend(self.source.added_in(at..self.done).map(|added| Change {
            at: added.start,
            put: String::new(),
            out: added.len(),
        }));
        self.changes.push(Change::put(self.done, ">"));
        if Beside::new(address.chars().next_back()) == Beside::Letter {
            self.changes.push(Change::put(self.done, plain));
        }
    }

    /// comrak does not see the end of a comment behind one more dash.
    fn comment(&mut self, at: usize) {
        let inner = at + "<!--".len();
        let Some(rest) = self.source.text().get(inner..self.block.end) else { return };
        let empty = rest.starts_with('>') || rest.starts_with("->");
        if at < self.done || empty || self.source.is_escaped(at) {
            return;
        }
        // Without this, each could look through the whole block for an end.
        let last = *self.last_comment.get_or_insert_with(|| rest.rfind("-->").map(|end| inner + end));
        if last.is_none_or(|last| last < inner) {
            return;
        }
        let Some(end) = rest.find("-->") else { return };
        if rest.get(..end).is_some_and(|comment| comment.ends_with('-')) {
            self.changes.push(Change::put(inner + end, self.signs.plain));
        }
        self.done = inner + end + "-->".len();
    }
}

/// Whether the text behind some HTML is in an `<a>`, if the text before it was
/// or not.
pub(crate) fn in_anchor(html: &str, before: bool) -> bool {
    let starts = |tag: &str| html.get(..tag.len()).is_some_and(|start| start.eq_ignore_ascii_case(tag));
    starts("<a ") || before && !starts("</a>")
}

/// An address without the signs and entities that belong to the sentence around
/// it.
fn without_end(mut address: &str) -> &str {
    let count = |sign: char| address.matches(sign).count();
    let mut extra = count(')').saturating_sub(count('('));
    while let Some(sign) = address.chars().next_back() {
        let before = address.get(..address.len() - sign.len_utf8()).unwrap_or("");
        address = match sign {
            ')' if extra > 0 => {
                extra -= 1;
                before
            }
            ';' => {
                let name = before.trim_end_matches(|c: char| c.is_ascii_alphanumeric());
                name.strip_suffix('&').filter(|_| name.len() < before.len()).unwrap_or(before)
            }
            '?' | '!' | '.' | ',' | ':' | '*' | '_' | '\'' | '"' | '~' => before,
            _ => break,
        };
    }
    address
}
