//! A text that was read, as one list of lines from top to bottom, so that only
//! those in view have to be drawn. Everything here is as large as what a
//! server sent, and is done away from the interface.

use std::ops::Range;

use gpui::SharedString;
use gud_markdown::{Block, Document, Inline, WebUrl};

/// Longer paragraphs are several lines that follow each other without a gap.
const LONGEST: usize = 3000;
/// The rest of a cell with more than this is left out: it cannot be divided.
const LONGEST_CELL: usize = 2000;
const MOST_COLUMNS: usize = 40;
/// So deep there is no room any more; what is deeper stays there.
const DEEPEST: f32 = 240.;

/// The room on both sides of code in a sentence, which stands on a ground of its
/// own: narrow blanks that no line ends at. They are not part of what was
/// written: see [`said`].
pub(super) const ROOM: char = '\u{202f}';

/// A text without the room in it, for whoever reads or copies it.
pub(super) fn said(text: &str) -> String {
    text.replace(ROOM, "")
}

/// How a part of a text looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Mark {
    pub strong: bool,
    pub emphasis: bool,
    pub strike: bool,
    pub code: bool,
    /// Not the code itself but the [`ROOM`] beside it.
    pub room: bool,
    /// A sign that would be a coloured picture otherwise.
    pub symbol: bool,
    /// Its number among all links.
    pub link: Option<usize>,
}

/// What stands before the first line of an item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Marker {
    Number(SharedString),
    /// By how many lists are around its own.
    Bullet(usize),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Words {
    pub text: SharedString,
    /// In order, without gaps for what looks like the rest.
    pub marks: Vec<(Range<usize>, Mark)>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Part {
    Text(Words),
    Heading(Words),
    Code {
        text: SharedString,
        /// Which of the blocks, for how far it is scrolled.
        block: usize,
        is_first: bool,
        is_last: bool,
    },
    Row {
        cells: Vec<Words>,
        table: usize,
        /// Of its rows; the first one is the header.
        row: usize,
    },
    Rule,
}

/// The line at the left of a quote.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Bar {
    pub at: f32,
    /// The quote begins here, so not in the space above.
    pub is_first: bool,
}

#[derive(Debug, PartialEq)]
pub(super) struct Line {
    /// The space above it.
    pub above: f32,
    /// How far from the left it begins.
    pub inset: f32,
    pub bars: Vec<Bar>,
    pub marker: Option<Marker>,
    pub part: Part,
    /// It goes on with what the one before began, and this was between them.
    pub joint: Option<&'static str>,
}

impl Words {
    /// Where code stands, with the room beside it.
    pub fn code(&self) -> Vec<Range<usize>> {
        let mut found: Vec<Range<usize>> = Vec::new();
        let mut is_open = false;
        for (range, mark) in &self.marks {
            match found.last_mut().filter(|last| is_open && last.end == range.start) {
                _ if !mark.code => is_open = false,
                Some(last) => {
                    last.end = range.end;
                    is_open = !mark.room;
                }
                None => {
                    found.push(range.clone());
                    is_open = true;
                }
            }
        }
        found
    }
}

impl Line {
    pub fn in_quote(&self) -> bool {
        !self.bars.is_empty()
    }

    /// Each piece of text in it.
    pub fn texts(&self) -> Vec<&SharedString> {
        match &self.part {
            Part::Text(words) | Part::Heading(words) => vec![&words.text],
            Part::Code { text, .. } => vec![text],
            Part::Row { cells, .. } => cells.iter().map(|cell| &cell.text).collect(),
            Part::Rule => Vec::new(),
        }
    }
}

#[derive(Debug)]
pub(super) struct Link {
    pub url: WebUrl,
    /// Where it stands.
    pub line: usize,
    pub cell: usize,
    pub range: Range<usize>,
    /// What it says, for a screen reader.
    pub label: SharedString,
}

/// The longest texts of each column, as line and column. The width of the table
/// depends on them.
pub(super) type Table = Vec<Vec<usize>>;

#[derive(Debug, Default)]
pub(super) struct Lines {
    pub lines: Vec<Line>,
    pub links: Vec<Link>,
    /// The longest line of each block of code.
    pub codes: Vec<usize>,
    pub tables: Vec<Table>,
    /// How many rows each table has.
    pub rows: Vec<usize>,
    pub shortened: bool,
}

/// Signs that change the order of what follows are shown by their number: they
/// could make a text look like another one. So are those that would end a line.
pub fn visible(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for char in text.chars() {
        match char {
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}' => {
                shown.push_str(&format!("<U+{:04X}>", u32::from(char)));
            }
            '\n' | '\t' => shown.push(char),
            _ if char.is_control() => {}
            _ => shown.push(char),
        }
    }
    shown
}

/// The same for what has to fit into one line, such as a title or a name that
/// a server sent. Nobody reads more than this of one.
pub fn one_line(text: &str) -> SharedString {
    const MOST: usize = 1000;
    let short: String = text.chars().take(MOST).collect();
    let words: Vec<_> = short.split_whitespace().collect();
    visible(&words.join(" ")).into()
}

/// A text in which no sign means anything.
pub(super) fn plain(text: &str) -> Document {
    const MOST: usize = 256 * 1024;
    let shown = text.get(..text.floor_char_boundary(MOST)).unwrap_or_default().trim();
    let block = Block::Paragraph(vec![Inline::Text(shown.replace("\r\n", "\n"))]);
    Document { blocks: vec![block], shortened: text.len() > MOST }
}

pub(super) fn lines(document: Document) -> Lines {
    let mut make = Make::default();
    make.lines.shortened = document.shortened;
    make.blocks(document.blocks);
    make.lines
}

#[derive(Default)]
struct Make {
    lines: Lines,
    /// The largest of the margins that meet here.
    gap: f32,
    inset: f32,
    bars: Vec<Bar>,
    marker: Option<Marker>,
    /// How many lists are around this.
    depth: usize,
}

impl Make {
    fn push(&mut self, part: Part, joint: Option<&'static str>) {
        let gap = std::mem::take(&mut self.gap);
        let above = if self.lines.lines.is_empty() || joint.is_some() { 0. } else { gap };
        let (bars, marker) = (self.bars.clone(), self.marker.take());
        self.bars.iter_mut().for_each(|bar| bar.is_first = false);
        self.lines.lines.push(Line { above, inset: self.inset, bars, marker, part, joint });
    }

    fn margin(&mut self, margin: f32) {
        self.gap = self.gap.max(margin);
    }

    /// More room at the left. Gives back how much there was before.
    fn indent(&mut self, by: f32) -> f32 {
        let before = self.inset;
        self.inset = (before + by).min(DEEPEST);
        before
    }

    fn blocks(&mut self, blocks: Vec<Block>) {
        for block in blocks {
            self.block(block, 10.);
        }
    }

    /// `below` is the margin of a paragraph.
    fn block(&mut self, block: Block, below: f32) {
        match block {
            Block::Heading(inner) => {
                self.margin(20.);
                self.text(inner, true);
                self.margin(6.);
            }
            Block::Paragraph(inner) => {
                self.text(inner, false);
                self.margin(below);
            }
            Block::Code(text) => {
                self.code(&text);
                self.margin(10.);
            }
            Block::Quote(blocks) => {
                self.bars.push(Bar { at: self.inset, is_first: true });
                let before = self.indent(15.);
                self.blocks(blocks);
                self.inset = before;
                self.bars.pop();
                self.margin(10.);
            }
            Block::List { start, tight, items } => self.list(start, tight, items),
            Block::Table { header, rows } => {
                self.table(header, rows);
                self.margin(10.);
            }
            Block::Rule => {
                self.margin(14.);
                self.push(Part::Rule, None);
                self.margin(14.);
            }
        }
    }

    fn list(&mut self, start: Option<u32>, tight: bool, items: Vec<Vec<Block>>) {
        if self.depth > 0 {
            self.margin(6.);
        }
        self.depth += 1;
        let before = self.indent(22.);
        for (item, number) in items.into_iter().zip(0u32..) {
            self.marker = Some(match start {
                Some(start) => Marker::Number(format!("{}.", start.saturating_add(number)).into()),
                None => Marker::Bullet(self.depth - 1),
            });
            let last = item.len().saturating_sub(1);
            for (at, block) in item.into_iter().enumerate() {
                self.block(block, if tight || at == last { 0. } else { 10. });
            }
            if self.marker.is_some() {
                self.push(Part::Text(Words::default()), None); // an empty item
            }
            self.margin(7.);
        }
        self.inset = before;
        self.depth -= 1;
        if self.depth == 0 {
            self.margin(10.);
        }
    }

    fn code(&mut self, text: &str) {
        let block = self.lines.codes.len();
        let mut lines = Vec::new();
        for line in text.split('\n') {
            let line = visible(line.trim_end_matches('\r')).replace('\t', "    ");
            let parts = divide(&line, |_| false).into_iter();
            lines.extend(parts.map(|(part, joint)| (joint, line.get(part).unwrap_or("").to_owned())));
        }
        let first = self.lines.lines.len();
        let longest = lines.iter().enumerate().max_by_key(|(_, (_, line))| line.chars().count());
        self.lines.codes.push(first + longest.map_or(0, |(at, _)| at));
        let last = lines.len().saturating_sub(1);
        for (at, (joint, text)) in lines.into_iter().enumerate() {
            let part = Part::Code { text: text.into(), block, is_first: at == 0, is_last: at == last };
            self.push(part, joint);
        }
    }

    fn table(&mut self, header: Vec<Vec<Inline>>, rows: Vec<Vec<Vec<Inline>>>) {
        /// So many of the longest texts of a column are measured. The one with
        /// the most letters is not always the widest.
        const CANDIDATES: usize = 3;
        let table = self.lines.tables.len();
        let first = self.lines.lines.len();
        self.lines.shortened |= header.len() > MOST_COLUMNS;
        let mut lengths: Vec<Vec<(usize, usize)>> = vec![Vec::new(); header.len().min(MOST_COLUMNS)];
        for (row, cells) in std::iter::once(header).chain(rows).enumerate() {
            let line = first + row;
            let mut made = Vec::with_capacity(cells.len().min(MOST_COLUMNS));
            for (column, (cell, lengths)) in cells.into_iter().zip(&mut lengths).enumerate() {
                let (mut words, links) = words(cell);
                if words.text.len() > LONGEST_CELL {
                    words = part(&words, 0..words.text.floor_char_boundary(LONGEST_CELL));
                    self.lines.shortened = true;
                }
                lengths.push((words.text.chars().count(), line));
                lengths.sort_by_key(|(length, _)| std::cmp::Reverse(*length));
                lengths.truncate(CANDIDATES);
                self.place(&mut words, links, line, column);
                made.push(words);
            }
            self.push(Part::Row { cells: made, table, row }, (row > 0).then_some("\n"));
        }
        let columns = lengths.into_iter().map(|column| column.into_iter().map(|(_, line)| line).collect());
        self.lines.tables.push(columns.collect());
        self.lines.rows.push(self.lines.lines.len() - first);
    }

    fn text(&mut self, inner: Vec<Inline>, heading: bool) {
        let (words, links) = words(inner);
        for (range, joint) in divide(&words.text, |sign| sign.is_whitespace() && sign != ROOM) {
            let mut one = part(&words, range);
            self.place(&mut one, links.clone(), self.lines.lines.len(), 0);
            self.push(if heading { Part::Heading(one) } else { Part::Text(one) }, joint);
        }
    }

    /// The links of a text get their number among all, and what is left of them
    /// in this part of the text.
    fn place(&mut self, words: &mut Words, urls: Vec<WebUrl>, line: usize, cell: usize) {
        let mut now: Option<(usize, usize)> = None;
        for (range, mark) in &mut words.marks {
            let Some(old) = mark.link else { continue };
            // Several marks, such as a bold word, can be in one link.
            let number = match now {
                Some((of, number)) if of == old => {
                    if let Some(link) = self.lines.links.get_mut(number) {
                        link.range.end = range.end;
                    }
                    number
                }
                _ => {
                    let Some(url) = urls.get(old) else { continue };
                    let number = self.lines.links.len();
                    self.lines.links.push(Link {
                        url: url.clone(),
                        line,
                        cell,
                        range: range.clone(),
                        label: SharedString::default(),
                    });
                    number
                }
            };
            now = Some((old, number));
            mark.link = Some(number);
            if let Some(link) = self.lines.links.get_mut(number) {
                let text = words.text.get(link.range.clone()).unwrap_or_default();
                link.label = said(text).replace('\n', " ").into();
            }
        }
    }
}

/// Where a text is cut so that no part is too long: behind a line break, else
/// at a blank, else anywhere. Always gives at least one, each with what is left
/// out before it.
fn divide(text: &str, is_blank: impl Fn(char) -> bool) -> Vec<(Range<usize>, Option<&'static str>)> {
    let mut parts = Vec::new();
    let (mut start, mut joint) = (0, None);
    loop {
        let rest = text.get(start..).unwrap_or_default();
        if rest.len() <= LONGEST {
            parts.push((start..text.len(), joint));
            return parts;
        }
        let room = rest.get(..rest.floor_char_boundary(LONGEST)).unwrap_or_default();
        let at = |sign: &dyn Fn(char) -> bool| room.rfind(sign).filter(|at| *at > 0);
        // The blank or the break is where the line ends anyway.
        let (end, left_out) = match (at(&|sign| sign == '\n'), at(&|sign| is_blank(sign))) {
            (Some(end), _) => (end, "\n"),
            (None, Some(end)) => (end, " "),
            (None, None) => (room.len(), ""),
        };
        parts.push((start..start + end, joint));
        let sign = rest.get(end..).filter(|_| !left_out.is_empty()).and_then(|rest| rest.chars().next());
        start += end + sign.map_or(0, char::len_utf8);
        joint = Some(left_out);
    }
}

fn part(words: &Words, range: Range<usize>) -> Words {
    let text = words.text.get(range.clone()).unwrap_or_default().to_owned().into();
    let first = words.marks.partition_point(|(mark, _)| mark.end <= range.start);
    let marks = words.marks.iter().skip(first).take_while(|(mark, _)| mark.start < range.end);
    let marks = marks.map(|(mark, how)| {
        let (start, end) = (mark.start.max(range.start), mark.end.min(range.end));
        (start - range.start..end - range.start, *how)
    });
    Words { text, marks: marks.collect() }
}

/// The links are still counted from zero.
fn words(inner: Vec<Inline>) -> (Words, Vec<WebUrl>) {
    struct Read {
        text: String,
        marks: Vec<(Range<usize>, Mark)>,
        urls: Vec<WebUrl>,
    }
    impl Read {
        fn add(&mut self, text: &str, mark: Mark) {
            let start = self.text.len();
            // One that somebody wrote is as wide as any other blank.
            self.text.push_str(&visible(text).replace(ROOM, "\u{a0}"));
            let end = self.text.len();
            if end > start && mark != Mark::default() {
                self.marks.push((start..end, mark));
            }
        }

        fn room(&mut self, mark: Mark) {
            let start = self.text.len();
            self.text.extend([ROOM; 2]); // as wide as in the web interface
            self.marks.push((start..self.text.len(), Mark { code: true, room: true, ..mark }));
        }

        fn read(&mut self, inner: Vec<Inline>, mark: Mark) {
            for inline in inner {
                match inline {
                    Inline::Text(text) => {
                        // The boxes of a list of tasks.
                        for part in text.split_inclusive(['☑', '☐']) {
                            let end =
                                part.char_indices().next_back().filter(|(_, last)| matches!(last, '☑' | '☐'));
                            let (before, sign) = part.split_at(end.map_or(part.len(), |(at, _)| at));
                            self.add(before, mark);
                            self.add(sign, Mark { symbol: true, ..mark });
                        }
                    }
                    Inline::Code(text) if text.is_empty() => {}
                    Inline::Code(text) => {
                        self.room(mark);
                        self.add(&text, Mark { code: true, ..mark });
                        self.room(mark);
                    }
                    Inline::Strong(inner) => self.read(inner, Mark { strong: true, ..mark }),
                    Inline::Emphasis(inner) => self.read(inner, Mark { emphasis: true, ..mark }),
                    Inline::Strike(inner) => self.read(inner, Mark { strike: true, ..mark }),
                    Inline::Break => self.add("\n", mark),
                    Inline::Link { url, label } => {
                        let link = Some(self.urls.len());
                        self.urls.push(url);
                        self.read(label, Mark { link, ..mark });
                    }
                }
            }
        }
    }
    let mut read = Read { text: String::new(), marks: Vec::new(), urls: Vec::new() };
    read.read(inner, Mark::default());
    (Words { text: read.text.into(), marks: read.marks }, read.urls)
}

#[cfg(test)]
mod tests {
    use gud_markdown::{parse, Breaks};

    use super::*;

    fn read(text: &str) -> Lines {
        lines(parse(text, Breaks::Kept))
    }

    fn texts(lines: &Lines) -> Vec<String> {
        lines.lines.iter().flat_map(|line| line.texts().into_iter().map(|text| said(text))).collect()
    }

    #[test]
    fn code_in_a_sentence_has_room_that_nobody_reads() {
        let lines = read("a `b c` d`e``f`\u{202f}!");
        let Part::Text(words) = &lines.lines[0].part else { panic!("{lines:?}") };
        assert_eq!(&*words.text, "a __b c__ d__e``f__\u{a0}!".replace('_', "\u{202f}"));
        let code: Vec<_> = words.code().into_iter().map(|range| said(&words.text[range])).collect();
        assert_eq!(code, ["b c", "e``f"]);
        let lines = read("**`a`**`b` [`c`](https://a.test)");
        let Part::Text(words) = &lines.lines[0].part else { panic!("{lines:?}") };
        let code: Vec<_> = words.code().into_iter().map(|range| said(&words.text[range])).collect();
        assert_eq!(code, ["a", "b", "c"]);
        assert_eq!(&*lines.links[0].label, "c");
        // A line that is cut there does not lose or win a blank.
        let long = "`a`".to_owned() + &"b".repeat(LONGEST);
        let cut = texts(&read(&long)).concat();
        assert_eq!(cut, long.replace('`', ""));
    }

    #[test]
    fn margins_that_meet_become_the_larger_one() {
        let lines = read("one\n\n## two\n\n- a\n- b\n  - c\n\n> q\n\nend");
        let above: Vec<_> = lines.lines.iter().map(|line| (line.above, line.inset)).collect();
        assert_eq!(texts(&lines), ["one", "two", "a", "b", "c", "q", "end"]);
        let expected = [(0., 0.), (20., 0.), (6., 22.), (7., 22.), (6., 44.), (10., 15.), (10., 0.)];
        assert_eq!(above, expected);
        let markers: Vec<_> = lines.lines.iter().filter_map(|line| line.marker.clone()).collect();
        assert_eq!(markers, [Marker::Bullet(0), Marker::Bullet(0), Marker::Bullet(1)]);
        let quote = lines.lines.iter().find(|line| line.in_quote()).unwrap();
        assert_eq!(quote.bars, [Bar { at: 0., is_first: true }]);
    }

    #[test]
    fn numbers_begin_where_the_author_does() {
        let lines = read("7. a\n8. b\n\n   more");
        let markers: Vec<_> = lines.lines.iter().map(|line| line.marker.clone()).collect();
        assert_eq!(markers, [Some(Marker::Number("7.".into())), Some(Marker::Number("8.".into())), None]);
    }

    #[test]
    fn a_link_knows_where_it_stands() {
        let lines = read("see [the **bold** one](https://x.test/a) and https://y.test\n\n|a|b|\n|-|-|\n|1|[c](https://z.test)|");
        let links: Vec<_> =
            lines.links.iter().map(|link| (link.url.as_str(), &*link.label, link.line, link.cell)).collect();
        let expected = [
            ("https://x.test/a", "the bold one", 0, 0),
            ("https://y.test", "https://y.test", 0, 0),
            ("https://z.test", "c", 2, 1),
        ];
        assert_eq!(links, expected);
        for link in &lines.links {
            let line = &lines.lines[link.line];
            assert_eq!(&line.texts()[link.cell][link.range.clone()], &*link.label);
        }
    }

    #[test]
    fn only_web_addresses_are_links() {
        let lines = read("[a](javascript:alert(1)) [b](file:///c:/x) [c](https://ok.test) ![d](data:x)");
        assert_eq!(lines.links.len(), 1);
    }

    #[test]
    fn signs_that_turn_a_text_around_are_shown() {
        let lines = read("run \u{202e}gpj.exe\u{2066} `x\u{202d}`\n\n```\na\u{202e}b\tc\n```");
        assert_eq!(texts(&lines), ["run <U+202E>gpj.exe<U+2066> x<U+202D>", "a<U+202E>b    c"]);
        assert_eq!(one_line("a\u{202e}\n\n  b\tc\u{0}"), "a<U+202E> b c");
        assert_eq!(one_line(&"x ".repeat(100_000)).len(), 999);
        assert_eq!(one_line("שלום\u{200f}!"), "שלום\u{200f}!");
    }

    #[test]
    fn long_texts_are_divided_and_lose_nothing() {
        let text = "word ".repeat(5000);
        let lines = read(&text);
        assert!(lines.lines.len() > 5 && lines.lines.iter().all(|line| line.texts()[0].len() <= LONGEST));
        assert_eq!(texts(&lines).join(" "), text.trim());
        assert!(lines.lines.iter().skip(1).all(|line| line.joint == Some(" ") && line.above == 0.));
        // Neither blanks nor letters of one byte.
        let lines = read(&"字".repeat(5000));
        assert_eq!(texts(&lines).concat().chars().count(), 5000);
        // A link over the cut is one on both sides.
        let lines = read(&format!("[{}](https://x.test)", "word ".repeat(1500)));
        assert_eq!(lines.links.len(), lines.lines.len());
        // Code is cut into lines, and one is always there.
        let lines = read(&format!("```\n{}\n```", "x".repeat(10_000)));
        assert_eq!((lines.lines.len(), lines.codes.len()), (4, 1));
        assert_eq!(texts(&lines).concat().len(), 10_000);
        assert_eq!(texts(&read("```\n```")), [""]);
    }

    #[test]
    fn a_table_has_an_end() {
        let row = |cell: &str| format!("|{}", format!("{cell}|").repeat(100));
        let lines = read(&[row("a"), row("-"), row("b")].join("\n"));
        assert!(lines.shortened);
        assert!(lines.lines.iter().all(|line| line.texts().len() == MOST_COLUMNS));
        let lines = read(&format!("|a|b|\n|-|-|\n|1|{}|\n|22|3|", "字".repeat(5000)));
        assert!(lines.shortened && lines.lines[1].texts()[1].len() <= LONGEST_CELL);
        assert_eq!(lines.tables, [vec![vec![2, 0, 1], vec![1, 0, 2]]]);
    }

    #[test]
    fn a_plain_text_stays_as_it_is() {
        let lines = lines(plain("# a\r\n*b* https://x.test\n"));
        assert_eq!(texts(&lines), ["# a\n*b* https://x.test"]);
        assert!(lines.links.is_empty() && !lines.shortened);
        assert!(super::lines(plain(&"字".repeat(100_000))).shortened);
    }

    #[test]
    fn depth_has_an_end() {
        let deep = (0..200).fold(String::new(), |text, depth| format!("{text}{}- a\n", "  ".repeat(depth)));
        let lines = read(&deep);
        assert!(lines.lines.iter().all(|line| line.inset <= DEEPEST));
    }
}
