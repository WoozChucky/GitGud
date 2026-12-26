//! A text that was read, as one list of lines from top to bottom, so that only
//! those in view have to be drawn. Everything here is as large as what a
//! server sent, and is done away from the interface.

use std::ops::Range;

use gpui::SharedString;
use gud_markdown::{Block, Document, Inline, WebUrl};

/// Longer paragraphs are several lines that follow each other without a gap,
/// and so are those that take longer to lay out: see [`cost`].
const LONGEST: usize = 3000;
const DEAREST: u32 = 8_000;
/// The rest of a cell with more than this is left out: it cannot be divided.
const LONGEST_CELL: usize = 2000;
const MOST_COLUMNS: usize = 40;
/// So deep there is no room any more; what is deeper stays there.
const DEEPEST: f32 = 240.;

/// The room on both sides of code in a sentence, which stands on a ground of its
/// own: narrow blanks that no line ends at. They are not part of what was
/// written: see [`Words::said`].
const ROOM: char = '\u{202f}';

/// What laying out takes, in microseconds of an ordinary computer. Measured by
/// `a_line_takes` in `tests/speed.rs`; it need not be exact, but nothing may be
/// far too cheap. A window has 16,000 for a picture.
mod cost {
    /// An element for a line, whatever is in it.
    pub const LINE: u32 = 30;
    /// A text of its own, or a part of one behind a line break.
    pub const TEXT: u32 = 20;
    /// A part that looks different from the one before.
    pub const RUN: u32 = 15;
    pub const LINK: u32 = 15;

    /// Of ten of this sign. Those that the font does not have are looked for in
    /// all others, one by one, unless it is a [`Face`](super::Face).
    pub fn ten(sign: char) -> u32 {
        match u32::from(sign) {
            0..0x530 => 4,
            0x530..0x900 | 0x2000..0x2070 => 10,
            _ if super::Face::of(sign).is_some() => 5,
            0x1f000.. => 50,
            _ => 180,
        }
    }
}

/// The fonts that Windows has for writing that the font of the interface does
/// not have. It would find them by itself, but for each letter anew, which
/// takes a hundred times longer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Face {
    Chinese,
    Japanese,
    Korean,
}

impl Face {
    /// Chinese for the signs that Japanese has too.
    fn of(sign: char) -> Option<Self> {
        match u32::from(sign) {
            0x3040..=0x30ff | 0x31f0..=0x31ff | 0xff65..=0xff9f => Some(Self::Japanese),
            0x1100..=0x11ff | 0x3130..=0x318f | 0xac00..=0xd7ff => Some(Self::Korean),
            0x2e80..=0x2fdf | 0x3000..=0x303f | 0x3400..=0x4dbf | 0x4e00..=0x9fff => Some(Self::Chinese),
            0xf900..=0xfaff | 0xff00..=0xffef | 0x20000..=0x3ffff => Some(Self::Chinese),
            _ => None,
        }
    }

    pub fn font(self) -> &'static str {
        match self {
            Self::Chinese => "Microsoft YaHei UI",
            Self::Japanese => "Yu Gothic UI",
            Self::Korean => "Malgun Gothic",
        }
    }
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
    pub face: Option<Face>,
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
    /// How wide it is, in halves of the size of the font. A guess.
    pub halves: u32,
    /// How many lines it has at least.
    pub breaks: u32,
    pub cost: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Part {
    Text(Words),
    Heading(Words),
    Code {
        words: Words,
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
    pub cost: u32,
}

impl Words {
    fn new(text: String, marks: Vec<(Range<usize>, Mark)>) -> Self {
        let (mut halves, mut breaks) = (0, 1);
        for sign in text.chars() {
            match sign {
                '\n' => breaks += 1,
                '\u{300}'..='\u{36f}' | '\u{200b}'..='\u{200f}' | '\u{fe00}'..='\u{fe0f}' => {}
                _ if Face::of(sign).is_some() || sign >= '\u{1f000}' => halves += 2,
                _ => halves += 1,
            }
        }
        let mut this = Self { text: text.into(), marks, halves, breaks, cost: 0 };
        this.cost = Costs::new(&this, 0).last().map_or(0, |(_, cost)| cost);
        this
    }

    /// The beginning that costs so much at most.
    pub fn beginning(&self, most: u32) -> Self {
        let mut costs = Costs::new(self, 0).skip_while(|(_, cost)| *cost <= most);
        match costs.next() {
            Some((end, _)) => part(self, 0..whole(&self.text, end)),
            None => self.clone(),
        }
    }

    /// What was written there, without the room beside code.
    pub fn said(&self, range: Range<usize>) -> String {
        let mut said = String::new();
        let mut start = range.start;
        for (room, _) in self.marks.iter().filter(|(_, mark)| mark.room) {
            if room.end > start && room.start < range.end {
                said.push_str(self.text.get(start..room.start.max(start)).unwrap_or_default());
                start = room.end;
            }
        }
        said.push_str(self.text.get(start..range.end).unwrap_or_default());
        said
    }

    pub fn all_said(&self) -> String {
        self.said(0..self.text.len())
    }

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
    pub fn texts(&self) -> &[Words] {
        match &self.part {
            Part::Text(words) | Part::Heading(words) | Part::Code { words, .. } => {
                std::slice::from_ref(words)
            }
            Part::Row { cells, .. } => cells,
            Part::Rule => &[],
        }
    }
}

/// What a text costs up to and with each of its signs, from one of them on.
struct Costs<'a> {
    signs: std::str::CharIndices<'a>,
    start: usize,
    marks: std::iter::Peekable<std::slice::Iter<'a, (Range<usize>, Mark)>>,
    /// In tenths.
    cost: u32,
    is_marked: bool,
}

impl<'a> Costs<'a> {
    fn new(words: &'a Words, start: usize) -> Self {
        let first = words.marks.partition_point(|(mark, _)| mark.end <= start);
        Self {
            signs: words.text.get(start..).unwrap_or_default().char_indices(),
            start,
            marks: words.marks.get(first..).unwrap_or_default().iter().peekable(),
            cost: cost::TEXT * 10,
            is_marked: false,
        }
    }
}

impl Iterator for Costs<'_> {
    /// Where the sign begins, and the cost.
    type Item = (usize, u32);

    fn next(&mut self) -> Option<Self::Item> {
        let (at, sign) = self.signs.next()?;
        let at = self.start + at;
        while let Some((mark, how)) = self.marks.peek() {
            if mark.end <= at {
                self.marks.next();
                self.is_marked = false;
                // What comes behind it looks different again.
                self.cost += cost::RUN * 10;
            } else {
                if mark.start <= at && !self.is_marked {
                    self.is_marked = true;
                    self.cost += (cost::RUN + if how.link.is_some() { cost::LINK } else { 0 }) * 10;
                }
                break;
            }
        }
        self.cost += if sign == '\n' { cost::TEXT * 10 } else { cost::ten(sign) };
        Some((at, self.cost / 10))
    }
}

/// Not between two signs that make one together.
fn whole(text: &str, end: usize) -> usize {
    let is_part = |at: usize| {
        let after = text.get(at..).and_then(|rest| rest.chars().next());
        let before = text.get(..at).and_then(|rest| rest.chars().next_back());
        let joins = |sign: char| {
            matches!(sign, '\u{300}'..='\u{36f}' | '\u{200c}'..='\u{200d}' | '\u{fe00}'..='\u{fe0f}')
                || matches!(sign, '\u{1f3fb}'..='\u{1f3ff}' | '\u{e0020}'..='\u{e007f}')
        };
        after.is_some_and(joins) || before == Some('\u{200d}')
    };
    let begin = text.get(..end).unwrap_or_default().char_indices().rev().map(|(at, _)| at).take(40);
    let mut ends = std::iter::once(end).chain(begin).filter(|at| *at > 0);
    ends.find(|at| !is_part(*at)).unwrap_or(end)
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
    pub cost: u32,
}

/// What to do with a sign that nobody sees.
#[derive(Clone, Copy, PartialEq)]
enum Unseen {
    Shown,
    LeftOut,
}

fn shown(text: &str, unseen: Unseen) -> String {
    let mut shown = String::with_capacity(text.len());
    // They belong to writing from the right to the left.
    let has_marks = |text: &str| {
        text.chars().any(
            |sign| matches!(sign, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}'),
        )
    };
    let mut has_marks_here = None;
    for char in text.chars() {
        let is_unseen = match char {
            '\u{200b}' | '\u{2060}' | '\u{feff}' | '\u{ad}' | '\u{180e}' => true,
            '\u{200e}' | '\u{200f}' | '\u{61c}' => !*has_marks_here.get_or_insert_with(|| has_marks(text)),
            _ => false,
        };
        match char {
            _ if is_unseen && unseen == Unseen::LeftOut => {}
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}' => {
                shown.push_str(&format!("<U+{:04X}>", u32::from(char)));
            }
            _ if is_unseen => shown.push_str(&format!("<U+{:04X}>", u32::from(char))),
            '\n' | '\t' => shown.push(char),
            _ if char.is_control() => {}
            _ => shown.push(char),
        }
    }
    shown
}

/// Signs that change the order of what follows are shown by their number: they
/// could make a text look like another one. So are those that would end a line,
/// and those that nobody sees. In flowing text the last ones are left out, for
/// many programs put them there to keep a name from being a link.
pub fn visible(text: &str) -> String {
    shown(text, Unseen::Shown)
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
    make.lines.cost = make.lines.lines.iter().map(|line| line.cost).fold(0, u32::saturating_add);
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
        let mut line = Line { above, inset: self.inset, bars, marker, part, joint, cost: 0 };
        line.cost = line.texts().iter().fold(cost::LINE, |sum, words| sum + words.cost);
        self.lines.lines.push(line);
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
            let marks = faces(&line, Mark::default());
            let line = Words::new(line, marks);
            let parts = divide(&line, |_| false).into_iter();
            lines.extend(parts.map(|(range, joint)| (joint, part(&line, range))));
        }
        let first = self.lines.lines.len();
        let longest = lines.iter().enumerate().max_by_key(|(_, (_, line))| line.halves);
        self.lines.codes.push(first + longest.map_or(0, |(at, _)| at));
        let last = lines.len().saturating_sub(1);
        for (at, (joint, words)) in lines.into_iter().enumerate() {
            let part = Part::Code { words, block, is_first: at == 0, is_last: at == last };
            self.push(part, joint);
        }
    }

    fn table(&mut self, header: Vec<Vec<Inline>>, rows: Vec<Vec<Vec<Inline>>>) {
        /// So many of the longest texts of a column are measured. The one with
        /// the most letters is not always the widest.
        const CANDIDATES: usize = 3;
        let candidates = if header.len() > 10 { 1 } else { CANDIDATES };
        let table = self.lines.tables.len();
        let first = self.lines.lines.len();
        self.lines.shortened |= header.len() > MOST_COLUMNS;
        let mut lengths: Vec<Vec<(u32, usize)>> = vec![Vec::new(); header.len().min(MOST_COLUMNS)];
        for (row, cells) in std::iter::once(header).chain(rows).enumerate() {
            let line = first + row;
            let cells: Vec<_> = cells.into_iter().take(MOST_COLUMNS).map(words).collect();
            // All of a row is laid out at once.
            let most = level(cells.iter().map(|(words, _)| words.cost).collect(), DEAREST);
            let mut made = Vec::with_capacity(cells.len());
            for (column, ((mut words, links), lengths)) in cells.into_iter().zip(&mut lengths).enumerate() {
                if words.text.len() > LONGEST_CELL {
                    words = part(&words, 0..words.text.floor_char_boundary(LONGEST_CELL));
                    self.lines.shortened = true;
                }
                if words.cost > most {
                    words = words.beginning(most);
                    self.lines.shortened = true;
                }
                lengths.push((words.halves, line));
                lengths.sort_by_key(|(length, _)| std::cmp::Reverse(*length));
                lengths.truncate(candidates);
                self.place(&mut words, links, line, column);
                made.push(words);
            }
            self.push(Part::Row { cells: made, table, row }, (row > 0).then_some("\n"));
        }
        // Whoever draws the first row measures the columns.
        let measured = lengths.iter().map(Vec::len).sum::<usize>();
        if let Some(line) = self.lines.lines.get_mut(first) {
            line.cost +=
                u32::try_from(measured).unwrap_or(u32::MAX).saturating_mul(cost::TEXT * 2).min(DEAREST / 2);
        }
        let columns = lengths.into_iter().map(|column| column.into_iter().map(|(_, line)| line).collect());
        self.lines.tables.push(columns.collect());
        self.lines.rows.push(self.lines.lines.len() - first);
    }

    fn text(&mut self, inner: Vec<Inline>, heading: bool) {
        let (words, links) = words(inner);
        for (range, joint) in divide(&words, |sign| sign.is_whitespace() && sign != ROOM) {
            let mut one = part(&words, range);
            self.place(&mut one, links.clone(), self.lines.lines.len(), 0);
            self.push(if heading { Part::Heading(one) } else { Part::Text(one) }, joint);
        }
    }

    /// The links of a text get their number among all, and what is left of them
    /// in this part of the text.
    fn place(&mut self, words: &mut Words, urls: Vec<WebUrl>, line: usize, cell: usize) {
        let mut now: Option<(usize, usize)> = None;
        let mut ends = Vec::new();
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
                ends.push((number, link.range.clone()));
            }
        }
        for (number, range) in ends {
            if let Some(link) = self.lines.links.get_mut(number) {
                link.label = words.said(range).replace('\n', " ").into();
            }
        }
    }
}

/// The most that each may have so that all together have no more than `most`.
fn level(mut needs: Vec<u32>, most: u32) -> u32 {
    needs.sort_unstable();
    let (mut rest, mut open) = (most, u32::try_from(needs.len()).unwrap_or(u32::MAX));
    for need in needs {
        let share = rest / open.max(1);
        if need > share {
            return share;
        }
        (rest, open) = (rest - need, open - 1);
    }
    u32::MAX
}

/// Where a text is cut so that no part is too long: behind a line break, else
/// at a blank, else anywhere. Always gives at least one, each with what is left
/// out before it.
fn divide(words: &Words, is_blank: impl Fn(char) -> bool) -> Vec<(Range<usize>, Option<&'static str>)> {
    let text = &words.text;
    let mut parts = Vec::new();
    let (mut start, mut joint) = (0, None);
    loop {
        let rest = text.get(start..).unwrap_or_default();
        let is_too_much = |(at, cost): &(usize, u32)| at - start >= LONGEST || *cost > DEAREST;
        let Some((limit, _)) = Costs::new(words, start).find(is_too_much) else {
            parts.push((start..text.len(), joint));
            return parts;
        };
        let room = rest.get(..(limit - start).max(1)).unwrap_or_default();
        let at = |sign: &dyn Fn(char) -> bool| room.rfind(sign).filter(|at| *at > 0);
        // The blank or the break is where the line ends anyway.
        let (end, left_out) = match (at(&|sign| sign == '\n'), at(&|sign| is_blank(sign))) {
            (Some(end), _) => (end, "\n"),
            (None, Some(end)) => (end, " "),
            (None, None) => (whole(rest, limit - start), ""),
        };
        parts.push((start..start + end, joint));
        let sign = rest.get(end..).filter(|_| !left_out.is_empty()).and_then(|rest| rest.chars().next());
        start += end + sign.map_or(0, char::len_utf8);
        joint = Some(left_out);
    }
}

/// The parts that need a font of their own. The rest looks like `mark`.
fn faces(text: &str, mark: Mark) -> Vec<(Range<usize>, Mark)> {
    let mut found: Vec<(Range<usize>, Mark)> = Vec::new();
    for (at, sign) in text.char_indices() {
        let (end, face) = (at + sign.len_utf8(), Face::of(sign));
        match found.last_mut().filter(|(last, how)| how.face == face && last.end == at) {
            Some((last, _)) => last.end = end,
            None if face.is_some() || mark != Mark::default() => found.push((at..end, Mark { face, ..mark })),
            None => {}
        }
    }
    // The signs of both look a little different in Japanese.
    if found.iter().any(|(_, how)| how.face == Some(Face::Japanese)) {
        found
            .iter_mut()
            .filter(|(_, how)| how.face.is_some())
            .for_each(|(_, how)| how.face = Some(Face::Japanese));
    }
    found
}

fn part(words: &Words, range: Range<usize>) -> Words {
    let text = words.text.get(range.clone()).unwrap_or_default().to_owned();
    let first = words.marks.partition_point(|(mark, _)| mark.end <= range.start);
    let marks = words.marks.iter().skip(first).take_while(|(mark, _)| mark.start < range.end);
    let marks = marks.map(|(mark, how)| {
        let (start, end) = (mark.start.max(range.start), mark.end.min(range.end));
        (start - range.start..end - range.start, *how)
    });
    Words::new(text, marks.collect())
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
            let shown = shown(text, if mark.code { Unseen::Shown } else { Unseen::LeftOut });
            self.marks.extend(
                faces(&shown, mark)
                    .into_iter()
                    .map(|(range, mark)| (start + range.start..start + range.end, mark)),
            );
            self.text.push_str(&shown);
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
    (Words::new(read.text, read.marks), read.urls)
}

#[cfg(test)]
mod tests {
    use gud_markdown::{parse, Breaks};

    use super::*;

    fn read(text: &str) -> Lines {
        lines(parse(text, Breaks::Kept))
    }

    fn texts(lines: &Lines) -> Vec<String> {
        lines.lines.iter().flat_map(|line| line.texts().iter().map(Words::all_said)).collect()
    }

    #[test]
    fn code_in_a_sentence_has_room_that_nobody_reads() {
        let lines = read("a `b c` d`e``f`\u{202f}!");
        let Part::Text(words) = &lines.lines[0].part else { panic!("{lines:?}") };
        assert_eq!(&*words.text, "a __b c__ d__e``f___!".replace('_', "\u{202f}"));
        let code: Vec<_> = words.code().into_iter().map(|range| words.said(range)).collect();
        assert_eq!(code, ["b c", "e``f"]);
        // One that somebody wrote stays, also in the clipboard.
        assert_eq!(texts(&lines), ["a b c de``f\u{202f}!"]);
        let lines = read("**`a`**`b` [`c`](https://a.test)");
        let Part::Text(words) = &lines.lines[0].part else { panic!("{lines:?}") };
        let code: Vec<_> = words.code().into_iter().map(|range| words.said(range)).collect();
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
            assert_eq!(&line.texts()[link.cell].text[link.range.clone()], &*link.label);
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
    }

    #[test]
    fn signs_that_nobody_sees_do_not_make_two_names_look_the_same() {
        assert_eq!(one_line("ma\u{200b}in"), "ma<U+200B>in");
        assert_eq!(one_line("\u{feff}a\u{ad}b\u{2060}\u{200e}"), "<U+FEFF>a<U+00AD>b<U+2060><U+200E>");
        // They belong there, and so does what joins two signs.
        assert_eq!(one_line("שלום\u{200f}!"), "שלום\u{200f}!");
        assert_eq!(one_line("👩\u{200d}👧 می\u{200c}خواهم"), "👩\u{200d}👧 می\u{200c}خواهم");
        let lines = read("for @\u{200b}ada, but `git\u{200b} push`\n\n    a\u{200b}b");
        assert_eq!(texts(&lines), ["for @ada, but git<U+200B> push", "a<U+200B>b"]);
    }

    #[test]
    fn writing_that_the_font_does_not_have_gets_its_own() {
        let lines = read("Fix 修复问题 **重要** x");
        let marks: Vec<_> =
            lines.lines[0].texts()[0].marks.iter().map(|(_, how)| (how.face, how.strong)).collect();
        assert_eq!(marks, [(Some(Face::Chinese), false), (Some(Face::Chinese), true)]);
        let face = |text: &str| read(text).lines[0].texts()[0].marks.iter().find_map(|(_, how)| how.face);
        assert_eq!(face("修正する"), Some(Face::Japanese));
        assert_eq!(face("고치다"), Some(Face::Korean));
        assert_eq!(face("Änderung ✓ 👍"), None);
        assert_eq!(read("字".repeat(300).as_str()).lines.len(), 1);
    }

    #[test]
    fn a_line_does_not_cost_too_much() {
        let texts = [
            (0..5_000).map(|at| format!("[a{at}](https://a.test) ")).collect(),
            "*a* **b** `c` ~~d~~ ".repeat(2_000),
            "👩‍👩‍👧‍👦🏳️‍🌈".repeat(2_000),
            "a\n".repeat(9_000),
            format!(
                "|{}\n|{}\n|{}",
                "h|".repeat(40),
                "-|".repeat(40),
                format!("{}|", "word ".repeat(300)).repeat(40)
            ),
        ];
        for text in &texts {
            let lines = read(text);
            let dearest = lines.lines.iter().map(|line| line.cost).max().unwrap();
            assert!((2_000..=DEAREST * 3 / 2).contains(&dearest), "{dearest}: {}", &text[..20]);
        }
        // Families stay together.
        let cut = read(&texts[2]);
        assert!(cut.lines.len() > 1);
        assert!(super::tests::texts(&cut)
            .iter()
            .all(|text| !text.starts_with('\u{200d}') && !text.ends_with('\u{200d}')));
    }

    #[test]
    fn many_cells_share_what_a_row_may_cost() {
        assert_eq!(level(vec![10, 20, 30], 100), u32::MAX);
        assert_eq!(level(vec![10, 90, 80], 100), 45);
        assert_eq!(level(vec![], 100), u32::MAX);
    }

    #[test]
    fn long_texts_are_divided_and_lose_nothing() {
        let text = "word ".repeat(5000);
        let lines = read(&text);
        assert!(
            lines.lines.len() > 5 && lines.lines.iter().all(|line| line.texts()[0].text.len() <= LONGEST)
        );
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
        assert!(lines.shortened && lines.lines[1].texts()[1].text.len() <= LONGEST_CELL);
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
