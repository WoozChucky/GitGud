//! What a view of code shows, without a window: the lines, which of them stand
//! next to each other, and where a piece of text begins and ends.
//!
//! Everything a view can show has a place in one long list, the lines that are
//! hidden included. A selection lies in that list, so it does not care about
//! what is folded or whether the two files stand side by side.

use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use gud_app::diffs::HunkView;
use gud_diff::{Change, Diff, Layout, Reveal, Row, Rows, Side, Span, Text};
use gud_git::BlameLine;
use gud_ui_core::blocks::Blocks;

use super::line;

/// No line on this side.
pub const NONE: u32 = u32::MAX;

/// One place in the list: a line of the old file, of the new one, or of both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flat {
    pub old: u32,
    pub new: u32,
}

/// Between two characters of a line in the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub flat: u32,
    /// In the line as it is written.
    pub byte: u32,
}

pub enum Kind {
    /// The changes of a file on the disk, as Git gives them.
    Hunks(Hunks),
    /// Two versions of a file.
    Diff,
    File,
    Blame(Blame),
    /// Something said instead of code.
    Message,
}

pub struct Hunks {
    /// As Git gave them, with the carriage returns: only that can be staged.
    pub all: Vec<HunkView>,
    /// The line with the head of each.
    pub heads: Vec<u32>,
    /// The numbers of each line, or `NONE`.
    pub numbers: Vec<(u32, u32)>,
    /// Whether a head has room for a button.
    pub can_stage: bool,
}

pub struct Blame {
    /// The commit that wrote each line, as a place in `commits`.
    pub of: Vec<u32>,
    pub commits: Vec<BlameLine>,
}

impl Blame {
    /// Whether the line above is from another commit.
    pub fn starts(&self, line: u32) -> bool {
        let at = |line: u32| self.of.get(line as usize);
        line.checked_sub(1).is_none_or(|above| at(above) != at(line))
    }

    pub fn commit(&self, line: u32) -> Option<&BlameLine> {
        self.commits.get(*self.of.get(line as usize)? as usize)
    }
}

/// What changed in a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    /// The line has no counterpart, so all of it is new or gone.
    pub whole: bool,
    pub parts: Vec<(usize, Option<usize>)>,
}

pub struct Sheet {
    pub kind: Kind,
    /// Only a diff has two texts; everything else is in `new`.
    pub old: Text,
    pub new: Text,
    pub diff: Diff,
    /// Every line, also the hidden ones. Empty when that is the lines of `new`.
    flat: Vec<Flat>,
    of_old: Vec<u32>,
    of_new: Vec<u32>,
    /// How many columns each line takes.
    old_columns: Vec<u32>,
    new_columns: Vec<u32>,
    pub widest: u32,
    pub tab: u32,
    indent: u32,
    old_blocks: Blocks,
    new_blocks: Blocks,
}

/// A tab in Monaco, and one on a web page.
const TAB: u32 = 4;
const TAB_OF_PAGE: u32 = 8;

/// How far each step of a file is moved in, as its first lines show it.
fn indent_of(text: &Text) -> u32 {
    let mut found = [0u32; 9];
    let mut before = 0;
    for line in (0..text.len().min(1000)).map(|line| text.line(line)) {
        let blanks = line.len() - line.trim_start_matches(' ').len();
        if blanks == line.len() || line.starts_with('\t') {
            continue;
        }
        if let Some(count) = found.get_mut(blanks.abs_diff(before)) {
            *count += 1;
        }
        before = blanks;
    }
    let count = |indent: u32| found.get(indent as usize).copied().unwrap_or(0);
    // Four unless another is more frequent.
    [4, 2, 8, 3, 6].into_iter().rev().max_by_key(|&indent| count(indent)).unwrap_or(TAB)
}

/// Whether the blank lines after a block are not part of it, because nothing
/// closes it: the languages that Monaco has as `offSide`.
fn ends_early(path: &str) -> bool {
    let extension = path.rsplit_once('.').map_or("", |(_, extension)| extension);
    ["py", "pyi", "pyw", "yaml", "yml", "coffee", "pug", "jade", "fs", "fsi", "fsx", "rst"]
        .iter()
        .any(|known| known.eq_ignore_ascii_case(extension))
}

fn widths(text: &Text, tab: u32) -> Vec<u32> {
    (0..text.len()).map(|n| line::columns(text.line(n), tab)).collect()
}

/// What `Rows` needs for lines that did not change.
fn unchanged(lines: u32) -> Diff {
    Diff {
        changes: Vec::new(),
        complete: true,
        only_endings: false,
        is_new: false,
        old_len: lines,
        new_len: lines,
    }
}

/// `@@ -10,2 +12,3 @@` begins at line 10 and at line 12.
fn starts(header: &str) -> Option<(u32, u32)> {
    let mut parts = header.strip_prefix("@@ -")?.splitn(3, ' ');
    let number = |part: &str| {
        let (number, count) = part.split_once(',').map_or((part, None), |(a, b)| (a, Some(b)));
        count.is_none_or(|count| count.parse::<u32>().is_ok()).then_some(())?;
        number.parse::<u32>().ok()
    };
    let old = number(parts.next()?)?;
    let new = number(parts.next()?.strip_prefix('+')?)?;
    parts.next()?.starts_with("@@").then_some((old, new))
}

/// A line that Git gave, without the end of a line that would begin another one.
fn on_one_line(line: &str, to: &mut String) {
    let line = line.strip_suffix('\r').unwrap_or(line);
    if line.contains(['\r', '\n']) {
        to.push_str(&line.replace('\r', "\u{240d}").replace('\n', "\u{240a}"));
    } else {
        to.push_str(line);
    }
}

/// What some editors of Windows write at the start of a file.
pub const MARK: char = '\u{feff}';

/// Whether every version of the first line begins with a mark. Then it says
/// nothing, and is left out, as it is in the two sides of a diff.
fn is_marked(all: &[HunkView]) -> bool {
    let Some(hunk) = all.first() else { return false };
    let Some(mut next) = starts(&hunk.header) else { return false };
    let mut is_marked = false;
    for line in &hunk.lines {
        if next.0 > 1 && next.1 > 1 {
            break;
        }
        let (is_old, is_new) = sides_of(line);
        let at = [(is_old, next.0), (is_new, next.1)].map(|(is_in, number)| is_in.then_some(number));
        if at.contains(&Some(1)) {
            // A line that is only the first of one side has its mark in the middle of the other.
            let is_first = at.into_iter().flatten().all(|number| number == 1);
            is_marked = is_first && line.get(1..).is_some_and(|code| code.starts_with(MARK));
            if !is_marked {
                return false;
            }
        }
        next = (next.0 + u32::from(is_old), next.1 + u32::from(is_new));
    }
    is_marked
}

/// Whether a line of a hunk is in the old and in the new file.
fn sides_of(line: &str) -> (bool, bool) {
    match line.as_bytes().first() {
        Some(b'+') => (false, true),
        Some(b'-') => (true, false),
        Some(b' ') => (true, true),
        // "\ No newline at end of file"
        _ => (false, false),
    }
}

impl Sheet {
    fn plain(kind: Kind, new: Text, tab: u32) -> Self {
        let new_columns = widths(&new, tab);
        Self {
            indent: indent_of(&new),
            kind,
            old: Text::new(""),
            diff: unchanged(new.len()),
            new,
            flat: Vec::new(),
            of_old: Vec::new(),
            of_new: Vec::new(),
            old_columns: Vec::new(),
            widest: new_columns.iter().copied().max().unwrap_or(0),
            new_columns,
            tab,
            old_blocks: Blocks::default(),
            new_blocks: Blocks::default(),
        }
    }

    pub fn hunks(all: Vec<HunkView>, can_stage: bool) -> Self {
        let is_marked = is_marked(&all);
        let (mut text, mut heads, mut numbers) = (String::new(), Vec::new(), Vec::new());
        for hunk in &all {
            if !numbers.is_empty() {
                text.push('\n');
            }
            heads.push(numbers.len() as u32);
            on_one_line(&hunk.header, &mut text);
            numbers.push((NONE, NONE));
            let mut next = starts(&hunk.header);
            for line in &hunk.lines {
                text.push('\n');
                let (in_old, in_new) = sides_of(line);
                let is_first = next.is_some_and(|(old, new)| (in_old && old == 1) || (in_new && new == 1));
                match line.split_once(MARK).filter(|(sign, _)| is_marked && is_first && sign.len() == 1) {
                    Some((sign, code)) => {
                        text.push_str(sign);
                        on_one_line(code, &mut text);
                    }
                    None => on_one_line(line, &mut text),
                }
                let mut number = (NONE, NONE);
                if let Some((old, new)) = &mut next {
                    if in_old {
                        number.0 = *old;
                        *old = old.saturating_add(1);
                    }
                    if in_new {
                        number.1 = *new;
                        *new = new.saturating_add(1);
                    }
                }
                numbers.push(number);
            }
        }
        // A mark at the start of the first line would be taken for one of the file.
        let mut sheet =
            Self::plain(Kind::Hunks(Hunks { all, heads, numbers, can_stage }), Text::new(text), TAB_OF_PAGE);
        if let Kind::Hunks(hunks) = &sheet.kind {
            // The sign stands before the code, whose tabs begin after it.
            for (n, columns) in sheet.new_columns.iter_mut().enumerate() {
                let line = sheet.new.line(n as u32);
                if hunks.numbers.get(n).is_some_and(|number| *number != (NONE, NONE)) {
                    *columns = 1 + line::columns_in(line, 1.min(line.len())..line.len(), TAB_OF_PAGE);
                }
            }
        }
        // A head that is too long is cut, so nobody has to scroll for it.
        let is_head = |n: usize| matches!(&sheet.kind, Kind::Hunks(hunks) if hunks.heads.binary_search(&(n as u32)).is_ok());
        let lines = sheet.new_columns.iter().enumerate().filter(|(n, _)| !is_head(*n));
        sheet.widest = lines.map(|(_, columns)| *columns).max().unwrap_or(0);
        sheet
    }

    pub fn diff(path: &str, old: Text, new: Text, diff: Diff) -> Self {
        let rows = Rows::new(&diff, Layout::Inline, &{
            let mut all = Reveal::new(&diff);
            (0..all.regions().len() as u32).for_each(|region| all.show_all(region));
            all
        });
        let mut flat = Vec::with_capacity(rows.len());
        let (mut of_old, mut of_new) = (vec![NONE; old.len() as usize], vec![NONE; new.len() as usize]);
        for row in (0..rows.len()).filter_map(|row| rows.get(row)) {
            let line = match row {
                Row::Context { old, new } => Flat { old, new },
                Row::Removed { old } => Flat { old, new: NONE },
                Row::Added { new } => Flat { old: NONE, new },
                Row::Pair { .. } | Row::Hidden { .. } => continue,
            };
            for (of, line) in [(&mut of_old, line.old), (&mut of_new, line.new)] {
                if let Some(of) = of.get_mut(line as usize) {
                    *of = flat.len() as u32;
                }
            }
            flat.push(line);
        }
        let (old_columns, new_columns) = (widths(&old, TAB), widths(&new, TAB));
        let widest = old_columns.iter().chain(&new_columns).copied().max().unwrap_or(0);
        Self {
            indent: indent_of(&new),
            kind: Kind::Diff,
            old,
            new,
            diff,
            flat,
            of_old,
            of_new,
            old_columns,
            new_columns,
            widest,
            tab: TAB,
            old_blocks: Blocks::default(),
            new_blocks: Blocks::default(),
        }
        .with_blocks(path)
    }

    pub fn file(path: &str, text: Text) -> Self {
        Self::plain(Kind::File, text, TAB).with_blocks(path)
    }

    pub fn blame(lines: Vec<BlameLine>) -> Self {
        let (mut text, mut of) = (String::new(), Vec::with_capacity(lines.len()));
        let mut commits: Vec<BlameLine> = Vec::new();
        let mut known = std::collections::HashMap::<String, u32>::new();
        for (n, mut line) in lines.into_iter().enumerate() {
            if n > 0 {
                text.push('\n');
            }
            on_one_line(&line.content, &mut text);
            line.content = String::new();
            of.push(match known.get(&line.oid) {
                Some(&at) => at,
                None => {
                    let at = commits.len() as u32;
                    known.insert(line.oid.clone(), at);
                    commits.push(line);
                    at
                }
            });
        }
        Self::plain(Kind::Blame(Blame { of, commits }), Text::new(text), TAB_OF_PAGE)
    }

    pub fn message(text: &str) -> Self {
        Self::plain(Kind::Message, Text::new(text), TAB_OF_PAGE)
    }

    /// How many columns the code is moved in by.
    pub fn indent(&self) -> u32 {
        self.indent
    }

    /// Which lines belong together. Only code that has a caret knows.
    pub fn blocks(&self, side: Side) -> &Blocks {
        if side == Side::Old {
            &self.old_blocks
        } else {
            &self.new_blocks
        }
    }

    /// Finds the blocks of both texts. `path` tells whether the language closes
    /// them with brackets.
    fn with_blocks(mut self, path: &str) -> Self {
        let ends_early = ends_early(path);
        let of =
            |text: &Text| Blocks::new(|line| text.line(line), text.len(), self.tab, self.indent, ends_early);
        // There the old text is that of an empty file.
        let old = if self.is_diff() && !self.diff.is_new { of(&self.old) } else { Blocks::default() };
        (self.new_blocks, self.old_blocks) = (of(&self.new), old);
        self
    }

    pub fn is_diff(&self) -> bool {
        matches!(self.kind, Kind::Diff)
    }

    /// Whether lines that are too long go on below.
    pub fn wraps(&self) -> bool {
        matches!(self.kind, Kind::Diff | Kind::Message)
    }

    /// How many lines there are, the hidden ones included.
    pub fn len(&self) -> u32 {
        if self.is_diff() {
            self.flat.len() as u32
        } else {
            self.new.len()
        }
    }

    pub fn flat(&self, flat: u32) -> Flat {
        if !self.is_diff() {
            return Flat { old: NONE, new: flat };
        }
        self.flat.get(flat as usize).copied().unwrap_or(Flat { old: NONE, new: NONE })
    }

    /// The line at a place in the list, as one side shows it. `None` for a gap.
    /// Without a side it is the new line, or the removed one.
    pub fn line(&self, flat: u32, side: Option<Side>) -> Option<(Side, u32)> {
        let Flat { old, new } = self.flat(flat);
        let old = (old != NONE).then_some((Side::Old, old));
        let new = (new != NONE).then_some((Side::New, new));
        match side {
            None => new.or(old),
            Some(Side::Old) => old,
            Some(Side::New) => new,
        }
    }

    pub fn flat_of(&self, side: Side, line: u32) -> Option<u32> {
        if !self.is_diff() {
            return (side == Side::New && line < self.new.len()).then_some(line);
        }
        let of = if side == Side::Old { &self.of_old } else { &self.of_new };
        of.get(line as usize).copied().filter(|&flat| flat != NONE)
    }

    pub fn text(&self, side: Side) -> &Text {
        if side == Side::Old {
            &self.old
        } else {
            &self.new
        }
    }

    /// The text at a place in the list; empty for a gap.
    pub fn at(&self, flat: u32, side: Option<Side>) -> &str {
        self.line(flat, side).map_or("", |(side, line)| self.text(side).line(line))
    }

    pub fn columns(&self, side: Side, line: u32) -> u32 {
        let all = if side == Side::Old { &self.old_columns } else { &self.new_columns };
        all.get(line as usize).copied().unwrap_or(0)
    }

    /// The next place in the list that this side has, in one of the directions.
    pub fn beside(&self, flat: u32, side: Option<Side>, down: bool) -> Option<u32> {
        let has = |&flat: &u32| self.line(flat, side).is_some();
        if down {
            (flat.saturating_add(1)..self.len()).find(has)
        } else {
            (0..flat.min(self.len())).rev().find(has)
        }
    }

    pub fn first(&self, side: Option<Side>) -> Place {
        let has = |&flat: &u32| self.line(flat, side).is_some();
        Place { flat: (0..self.len()).find(has).unwrap_or(0), byte: 0 }
    }

    pub fn last(&self, side: Option<Side>) -> Place {
        let has = |&flat: &u32| self.line(flat, side).is_some();
        let flat = (0..self.len()).rev().find(has).unwrap_or(0);
        Place { flat, byte: self.at(flat, side).len() as u32 }
    }

    /// What a selection puts on the clipboard, with the line ends of Windows.
    ///
    /// Removed lines between others stay out: whoever copies code wants the code
    /// as it is now. When there is nothing else in it they are what is wanted;
    /// `removed` asks for them, and for nothing else.
    pub fn copied(&self, range: Range<Place>, side: Option<Side>, removed: bool) -> String {
        let (parts, has_end) = self.parts(range, side, removed);
        let mut text = String::new();
        let mut is_first = true;
        for part in parts {
            if !std::mem::take(&mut is_first) {
                text.push_str("\r\n");
            }
            text.push_str(part);
        }
        if has_end && !is_first {
            text.push_str("\r\n");
        }
        text
    }

    /// Whether `copied` has anything, without putting it together: it can be a
    /// whole file.
    pub fn has_text(&self, range: Range<Place>, side: Option<Side>) -> bool {
        let (mut parts, has_end) = self.parts(range, side, false);
        parts.next().is_some_and(|first| has_end || !first.is_empty() || parts.next().is_some())
    }

    /// What is copied of each line, and whether the end of the last one is too.
    fn parts(
        &self,
        range: Range<Place>,
        side: Option<Side>,
        removed: bool,
    ) -> (impl Iterator<Item = &str>, bool) {
        // A selection that ends before the first character of a line has nothing of it.
        let last = if range.end.byte == 0 && range.end.flat > range.start.flat {
            range.end.flat - 1
        } else {
            range.end.flat
        };
        let has_end = last < range.end.flat;
        let lines = (range.start.flat..=last).filter(move |&flat| self.line(flat, side).is_some());
        let is_removed = move |flat: u32| self.is_diff() && self.flat(flat).new == NONE;
        let removed = removed || (side.is_none() && lines.clone().all(is_removed));
        let parts =
            lines.filter(move |&flat| side.is_some() || is_removed(flat) == removed).map(move |flat| {
                let line = self.at(flat, side);
                let start = if flat == range.start.flat { range.start.byte as usize } else { 0 };
                let end = if flat == range.end.flat { range.end.byte as usize } else { line.len() };
                line.get(start.min(end)..end).unwrap_or("")
            });
        (parts, has_end)
    }

    /// How a line and the change it is in are marked. The parts are bytes of it;
    /// one that goes on to the next line has no end.
    pub fn mark(&self, side: Side, line: u32) -> Option<Mark> {
        let lines = |change: &Change| if side == Side::Old { change.old.clone() } else { change.new.clone() };
        let after = self.diff.changes.partition_point(|change| lines(change).end <= line);
        let change = self.diff.changes.get(after).filter(|change| lines(change).contains(&line))?;
        if change.old.is_empty() || change.new.is_empty() || self.diff.is_new {
            return Some(Mark { whole: true, parts: Vec::new() });
        }
        let span = |inner: &(Span, Span)| if side == Side::Old { inner.0 } else { inner.1 };
        let from = change.inner.partition_point(|inner| span(inner).end.line < line);
        let text = self.text(side);
        let parts = change.inner.iter().skip(from).map(span).take_while(|span| span.start.line <= line);
        let part = |span: Span| {
            let start = if span.start.line == line { text.byte(span.start) } else { 0 };
            let end = (span.end.line == line).then(|| text.byte(span.end));
            // It ends before the first character: only the line above has it.
            let is_above = span.start.line < line && end == Some(0);
            (!is_above).then_some((start, end))
        };
        Some(Mark { whole: false, parts: parts.filter_map(part).collect() })
    }

    /// Whether a selection has removed lines beside others.
    pub fn mixes_removed(&self, range: Range<Place>) -> bool {
        let removed = |flat: u32| self.is_diff() && self.flat(flat).new == NONE;
        let mut lines = (range.start.flat..=range.end.flat).map(removed);
        let first = lines.next();
        lines.any(|removed| Some(removed) != first)
    }
}

// ---- what is on the screen ----

/// Which rows there are, how high they are, and what is in them.
pub struct Arranged {
    pub sheet: Arc<Sheet>,
    pub layout: Layout,
    pub reveal: Reveal,
    rows: Rows,
    /// How many columns fit next to each other in the old and the new text.
    /// `u32::MAX` where lines do not continue below.
    room: [u32; 2],
    scale: f32,
    id: u64,
    /// The blocks of a whole file that are folded, and the lines that are not
    /// seen because of it.
    pub(super) folded: BTreeSet<u32>,
    pub(super) hidden: Vec<Range<u32>>,
}

/// No two arrangements have the same number.
static ARRANGED: AtomicU64 = AtomicU64::new(0);

/// The heights of rows, in pixels.
pub const ROW: f32 = 16.;
/// The head of a hunk: as high as its button, with 2 pixels around it.
const HUNK_HEAD: f32 = 30.;
pub const HUNK_GAP: f32 = 10.;
pub const BLAME_ROW: f32 = 18.;

/// So many bytes of lines that do not fit are measured at once. How often the
/// others continue is guessed until they are seen.
const MEASURED: usize = 200_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content {
    /// In place of the hidden lines of a region.
    Bar(u32),
    /// A place in the list for each side; without sides the first is the one.
    Line(Option<u32>, Option<u32>),
}

impl Arranged {
    pub fn new(sheet: Arc<Sheet>, layout: Layout, room: [u32; 2]) -> Self {
        let layout = if sheet.is_diff() { layout } else { Layout::Inline };
        let reveal = Reveal::new(&sheet.diff);
        let rows = Rows::new(&sheet.diff, layout, &reveal);
        let mut this = Self {
            sheet,
            layout,
            reveal,
            rows,
            room,
            scale: 1.,
            id: 0,
            folded: BTreeSet::new(),
            hidden: Vec::new(),
        };
        this.measure();
        this
    }

    /// After `reveal` or what is folded changed.
    pub fn arrange(&mut self) {
        self.hide();
        self.rows = if self.hidden.is_empty() {
            Rows::new(&self.sheet.diff, self.layout, &self.reveal)
        } else {
            let mut hidden = self.hidden.iter().peekable();
            Rows::of_lines((0..self.sheet.len()).filter(|line| {
                while hidden.next_if(|range| range.end <= *line).is_some() {}
                hidden.peek().is_none_or(|range| *line < range.start)
            }))
        };
        self.measure();
    }

    pub fn set_layout(&mut self, layout: Layout, room: [u32; 2]) {
        (self.layout, self.room) = (layout, room);
        self.arrange();
    }

    /// `scale` is how many dots of the screen a pixel has. Answers whether
    /// anything moved.
    pub fn set_room(&mut self, room: [u32; 2], scale: f32) -> bool {
        if self.room == room && self.scale == scale {
            return false;
        }
        (self.room, self.scale) = (room, scale);
        self.measure();
        true
    }

    pub fn room(&self, side: Side) -> u32 {
        let [old, new] = self.room;
        match side {
            Side::Old if self.layout == Layout::SideBySide => old,
            _ => new,
        }
    }

    pub fn is_split(&self) -> bool {
        self.layout == Layout::SideBySide
    }

    /// As high as a browser makes a line of Consolas: the parts above and below
    /// the base line are each a whole number of dots.
    fn hunk_row(&self) -> f32 {
        let dots = 12. * self.scale;
        ((dots * 0.92).round() + (dots * 0.251).round()) / self.scale
    }

    /// Where the first line of a row begins, and how high its lines are.
    pub fn lines_of(&self, row: usize) -> (f32, f32) {
        match &self.sheet.kind {
            Kind::Hunks(hunks) => {
                let head = if hunks.can_stage { HUNK_HEAD } else { self.hunk_row() + 4. };
                let head = (head * self.scale).ceil() / self.scale;
                match hunks.heads.binary_search(&(row as u32)) {
                    Ok(0) => (0., head),
                    Ok(_) => (HUNK_GAP, head),
                    Err(_) => (0., self.hunk_row()),
                }
            }
            Kind::Blame(blame) => (if blame.starts(row as u32) { 1. } else { 0. }, BLAME_ROW),
            Kind::Message => (0., self.hunk_row()),
            Kind::Diff | Kind::File => (0., ROW),
        }
    }

    /// Another number whenever the rows or the room for them are others. Not
    /// when a line turns out to be higher than was guessed.
    pub fn id(&self) -> u64 {
        self.id
    }

    fn measure(&mut self) {
        self.id = ARRANGED.fetch_add(1, Ordering::Relaxed);
        let heights: Vec<f32> = match &self.sheet.kind {
            Kind::Hunks(hunks) => {
                let mut heights = vec![self.hunk_row(); self.rows.len()];
                for &head in &hunks.heads {
                    if let Some(height) = heights.get_mut(head as usize) {
                        let (before, own) = self.lines_of(head as usize);
                        *height = before + own;
                    }
                }
                heights
            }
            Kind::Blame(_) => (0..self.rows.len())
                .map(|row| {
                    let (before, own) = self.lines_of(row);
                    before + own
                })
                .collect(),
            Kind::File => return,
            Kind::Diff | Kind::Message => {
                let mut left = MEASURED;
                let own = self.lines_of(0).1;
                (0..self.rows.len())
                    .map(|row| match self.rows.get(row) {
                        Some(Row::Hidden { .. }) | None => gud_diff::BAR_HEIGHT,
                        _ => self.lines_in(row, &mut left) as f32 * own,
                    })
                    .collect()
            }
        };
        self.rows.set_heights(0, &heights);
    }

    /// How many lines of text a row is high. Guessed once `left` is used up.
    fn lines_in(&self, row: usize, left: &mut usize) -> u32 {
        let Content::Line(old, new) = self.get(row) else { return 1 };
        let mut most = 1;
        for (flat, side) in [(old, Side::Old), (new, Side::New)] {
            let Some(flat) = flat else { continue };
            let Some((side, line)) = self.sheet.line(flat, self.is_split().then_some(side)) else { continue };
            let (columns, room) = (self.sheet.columns(side, line), self.room(side));
            if columns <= room {
                continue;
            }
            let text = self.sheet.text(side).line(line);
            let lines = if *left == 0 && text.len() < line::LONG {
                columns.div_ceil(room.max(1))
            } else {
                *left = left.saturating_sub(text.len());
                line::Pieces::new(text, columns, room, self.sheet.tab).len()
            };
            most = most.max(lines);
        }
        most
    }

    /// Measures a row that is about to be seen. Answers by how much it grew.
    pub fn look_at(&mut self, row: usize) -> f64 {
        if !self.sheet.wraps() || self.sheet.widest <= self.room.into_iter().min().unwrap_or(0) {
            return 0.;
        }
        if matches!(self.get(row), Content::Bar(_)) {
            return 0.;
        }
        let mut all = usize::MAX;
        let height = self.lines_in(row, &mut all) as f32 * self.lines_of(row).1;
        let grown = f64::from(height) - (self.top(row + 1) - self.top(row));
        if grown != 0. {
            self.rows.set_heights(row, &[height]);
        }
        grown
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn get(&self, row: usize) -> Content {
        let of = |side, line| self.sheet.flat_of(side, line);
        match self.rows.get(row) {
            Some(Row::Hidden { region }) => Content::Bar(region),
            Some(Row::Context { new, .. } | Row::Added { new }) => {
                let flat = of(Side::New, new);
                // An added line without a partner, which is rare, has a gap beside it.
                let has_old = flat.is_some_and(|flat| self.sheet.flat(flat).old != NONE);
                Content::Line(flat.filter(|_| self.is_split() && has_old), flat)
            }
            Some(Row::Removed { old }) => {
                let flat = of(Side::Old, old);
                if self.is_split() {
                    Content::Line(flat, None)
                } else {
                    Content::Line(None, flat)
                }
            }
            Some(Row::Pair { old, new }) => {
                Content::Line(old.and_then(|old| of(Side::Old, old)), new.and_then(|new| of(Side::New, new)))
            }
            None => Content::Line(None, None),
        }
    }

    /// All rows from the top, with their heights.
    pub fn all(&self) -> impl Iterator<Item = (Row, f32)> + '_ {
        self.rows.iter()
    }

    /// The first place of the list that a row stands for on one side.
    pub fn first_in(&self, row: Row, side: Option<Side>) -> Option<u32> {
        let (old, new) = match row {
            Row::Context { old, new } => (Some(old), Some(new)),
            Row::Removed { old } => (Some(old), None),
            Row::Added { new } => (None, Some(new)),
            Row::Pair { old, new } => (old, new),
            Row::Hidden { region } => {
                (None, self.reveal.regions().get(region as usize).map(|region| region.hidden_new().start))
            }
        };
        self.place_of(row, old, new, side)
    }

    /// The last one, which for a bar is that of its last hidden line.
    pub fn last_in(&self, row: Row, side: Option<Side>) -> Option<u32> {
        let Row::Hidden { region } = row else {
            let first = self.first_in(row, side)?;
            return Some(self.hidden_below(first).map_or(first, |hidden| hidden.end - 1));
        };
        let last = self.reveal.regions().get(region as usize)?.hidden_new().end.checked_sub(1)?;
        self.sheet.flat_of(Side::New, last)
    }

    fn place_of(&self, row: Row, old: Option<u32>, new: Option<u32>, side: Option<Side>) -> Option<u32> {
        let new_place = || self.sheet.flat_of(Side::New, new?);
        let old_place = || self.sheet.flat_of(Side::Old, old?);
        match side {
            // What is hidden did not change, so both sides have it.
            _ if matches!(row, Row::Hidden { .. }) => new_place(),
            Some(Side::Old) => old_place(),
            Some(Side::New) => new_place(),
            None => new_place().or_else(old_place),
        }
    }

    pub fn top(&self, row: usize) -> f64 {
        self.rows.top(row)
    }

    pub fn height(&self) -> f64 {
        self.rows.height()
    }

    pub fn at(&self, y: f64) -> usize {
        self.rows.at(y.max(0.))
    }

    /// The row that shows a place of the list; for a hidden one that of the bar.
    pub fn row_of(&self, flat: u32) -> usize {
        if !self.hidden.is_empty() {
            let row = |mut from: usize| {
                let mut to = self.len();
                while from < to {
                    let middle = from.midpoint(to);
                    if self.line_of(middle) <= flat {
                        from = middle + 1;
                    } else {
                        to = middle;
                    }
                }
                from
            };
            return row(0).saturating_sub(1);
        }
        if !self.sheet.is_diff() {
            return (flat as usize).min(self.len().saturating_sub(1));
        }
        let Flat { old, new } = self.sheet.flat(flat);
        let (side, line) = if new != NONE { (Side::New, new) } else { (Side::Old, old) };
        self.rows.row_of(side, line).unwrap_or_else(|| {
            let regions = self.reveal.regions();
            let region = regions.partition_point(|region| match side {
                Side::Old => region.hidden_old().end <= line,
                Side::New => region.hidden_new().end <= line,
            });
            let is_it = |&row: &usize| self.rows.get(row) == Some(Row::Hidden { region: region as u32 });
            (0..self.len()).find(is_it).unwrap_or(0)
        })
    }

    /// The line of a row, in a text that is compared with nothing.
    pub fn line_of(&self, row: usize) -> u32 {
        match self.rows.get(row) {
            Some(Row::Context { new, .. }) => new,
            _ => 0,
        }
    }

    pub fn is_hidden(&self, flat: u32) -> bool {
        self.hidden_around(flat).is_some()
            || self.sheet.is_diff() && matches!(self.get(self.row_of(flat)), Content::Bar(_))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;

    fn compare(old: &str, new: &str) -> Arc<Sheet> {
        let (old, new) = (Text::new(old), Text::new(new));
        let diff = gud_diff::diff(&old, &new, &Default::default(), &AtomicBool::new(false)).unwrap();
        Arc::new(Sheet::diff("a.ts", old, new, diff))
    }

    fn lines(count: usize, changed: &[usize]) -> String {
        let line = |n: usize| if changed.contains(&n) { format!("new {n}\n") } else { format!("line {n}\n") };
        (1..=count).map(line).collect()
    }

    fn hunk(header: &str, lines: &[&str]) -> HunkView {
        HunkView { header: header.into(), lines: lines.iter().map(|line| line.to_string()).collect() }
    }

    fn all(sheet: &Sheet, side: Option<Side>) -> Range<Place> {
        sheet.first(side)..sheet.last(side)
    }

    #[test]
    fn the_head_of_a_hunk_does_not_make_the_text_wider() {
        let head = format!("@@ -1 +1 @@ {}", "x".repeat(200));
        assert_eq!(Sheet::hunks(vec![hunk(&head, &["-one", "+three"])], true).widest, 6);
    }

    #[test]
    fn hunks_have_the_numbers_of_their_heads() {
        let hunks = vec![
            hunk("@@ -1,2 +1,3 @@ fn a()", &[" one\r", "-two\r", "+2\r", "+3\r"]),
            hunk("@@ -20 +21 @@", &["-x", "\\ No newline at end of file", "+\ty"]),
        ];
        let sheet = Sheet::hunks(hunks, true);
        let Kind::Hunks(hunks) = &sheet.kind else { panic!() };
        assert_eq!(hunks.heads, [0, 5]);
        let none = (NONE, NONE);
        let first = [none, (1, 1), (2, NONE), (NONE, 2), (NONE, 3)];
        assert_eq!(hunks.numbers, [&first[..], &[none, (20, NONE), none, (NONE, 21)]].concat());
        assert_eq!(sheet.new.line(2), "-two", "without the carriage return");
        assert_eq!(hunks.all[0].lines[1], "-two\r", "but kept for staging");
        // The tab begins after the sign.
        assert_eq!(sheet.columns(Side::New, 8), 1 + 8 + 1);
    }

    #[test]
    fn heads_that_are_no_heads_give_no_numbers() {
        assert_eq!(starts("@@ -10,2 +12,3 @@ fn"), Some((10, 12)));
        assert_eq!(starts("@@ -10 +12 @@"), Some((10, 12)));
        for header in ["@@@ -1,2 -1,2 +1,3 @@@", "@@ -a +1 @@", "@@ -1,x +1 @@", "@@ -1 +1", "", "@@ -1"] {
            assert_eq!(starts(header), None, "{header}");
        }
    }

    #[test]
    fn a_line_end_within_a_line_does_not_move_the_others() {
        let sheet = Sheet::hunks(vec![hunk("@@ -1 +1 @@", &["-a\rb\r", "+c"])], true);
        assert_eq!((sheet.new.len(), sheet.new.line(1), sheet.new.line(2)), (3, "-a\u{240d}b", "+c"));
    }

    #[test]
    fn a_mark_at_the_start_of_a_file_is_only_shown_when_it_changed() {
        let shown = |header: &str, lines: &[&str]| {
            let sheet = Sheet::hunks(vec![hunk(header, lines)], true);
            (1..sheet.new.len()).map(|n| sheet.new.line(n).to_owned()).collect::<Vec<_>>()
        };
        assert_eq!(shown("@@ -0,0 +1,2 @@", &["+\u{feff}a", "+b"]), ["+a", "+b"]);
        assert_eq!(shown("@@ -1 +1 @@", &["-\u{feff}a", "+\u{feff}b"]), ["-a", "+b"]);
        assert_eq!(shown("@@ -1,2 +1,2 @@", &[" \u{feff}a", "-b", "+c"]), [" a", "-b", "+c"]);
        assert_eq!(shown("@@ -1 +1 @@", &["-a", "+\u{feff}a"]), ["-a", "+\u{feff}a"]);
        // Not at the start any more.
        let lines = ["+\u{feff}new", " \u{feff}a"];
        assert_eq!(shown("@@ -1 +1,2 @@", &lines), lines);
        assert_eq!(shown("@@ -5 +5 @@", &["+\u{feff}a"]), ["+\u{feff}a"]);
    }

    #[test]
    fn a_message_goes_on_below() {
        let sheet = Arc::new(Sheet::message("fatal: one two three\nend"));
        let rows = Arranged::new(sheet, Layout::Inline, [12, 12]);
        assert_eq!((rows.len(), rows.height()), (2, 3. * 14.));
    }

    #[test]
    fn a_diff_lists_every_line_once() {
        let sheet = compare(&lines(30, &[]), &lines(30, &[15]));
        // 30 lines and the empty one after the last, of which one is there twice.
        assert_eq!(sheet.len(), 32);
        assert_eq!(sheet.flat(14), Flat { old: 14, new: NONE });
        assert_eq!(sheet.flat(15), Flat { old: NONE, new: 14 });
        assert_eq!((sheet.at(14, None), sheet.at(15, None)), ("line 15", "new 15"));
        assert_eq!((sheet.at(14, Some(Side::New)), sheet.at(16, Some(Side::Old))), ("", "line 16"));
        for flat in 0..sheet.len() {
            let (side, line) = sheet.line(flat, None).unwrap();
            assert_eq!(sheet.flat_of(side, line), Some(flat));
        }
        assert_eq!(sheet.beside(14, Some(Side::Old), true), Some(16));
        assert_eq!(sheet.beside(16, Some(Side::New), false), Some(15));
        assert_eq!(sheet.beside(0, None, false), None);
    }

    #[test]
    fn removed_lines_are_copied_only_alone() {
        let sheet = compare("a\nold 1\nold 2\nb\n", "a\nnew\nb\n");
        let place = |flat, byte| Place { flat, byte };
        let texts: Vec<_> = (0..sheet.len()).map(|flat| sheet.at(flat, None)).collect();
        assert_eq!(texts, ["a", "old 1", "old 2", "new", "b", ""]);
        // Across them: the code as it is now.
        assert_eq!(sheet.copied(place(0, 0)..place(4, 1), None, false), "a\r\nnew\r\nb");
        assert_eq!(sheet.copied(place(1, 2)..place(3, 2), None, false), "ne");
        // Nothing but removed ones.
        assert_eq!(sheet.copied(place(1, 1)..place(2, 3), None, false), "ld 1\r\nold");
        assert_eq!(sheet.copied(place(1, 0)..place(3, 0), None, false), "old 1\r\nold 2\r\n");
        // Asked for.
        assert_eq!(sheet.copied(place(0, 0)..place(4, 1), None, true), "old 1\r\nold 2");
        assert!(
            sheet.mixes_removed(place(0, 0)..place(2, 0)) && !sheet.mixes_removed(place(1, 0)..place(2, 1))
        );
        // Whether there is anything is known without putting it together.
        let places = || (0..sheet.len()).flat_map(|flat| [0, 1].map(|byte| place(flat, byte)));
        for side in [None, Some(Side::Old), Some(Side::New)] {
            for (from, to) in places().flat_map(|from| places().map(move |to| (from, to))) {
                if from <= to {
                    let is_there = !sheet.copied(from..to, side, false).is_empty();
                    assert_eq!(sheet.has_text(from..to, side), is_there, "{from:?} {to:?} {side:?}");
                }
            }
        }
        assert!(!sheet.has_text(place(0, 1)..place(1, 3), None), "only the end of a line and removed ones");
        // Side by side each side has its own.
        assert_eq!(
            sheet.copied(all(&sheet, Some(Side::Old)), Some(Side::Old), false),
            "a\r\nold 1\r\nold 2\r\nb\r\n"
        );
        assert_eq!(sheet.copied(all(&sheet, Some(Side::New)), Some(Side::New), false), "a\r\nnew\r\nb\r\n");
    }

    #[test]
    fn a_change_is_marked_where_it_is() {
        let sheet = compare("a\nlet x = 1;\nb\n", "a\nlet y = 1;\nb\nc\n");
        assert_eq!(sheet.mark(Side::New, 0), None);
        let changed = Mark { whole: false, parts: vec![(4, Some(5))] };
        assert_eq!(sheet.mark(Side::Old, 1), Some(changed.clone()));
        assert_eq!(sheet.mark(Side::New, 1), Some(changed));
        assert_eq!(sheet.mark(Side::New, 3), Some(Mark { whole: true, parts: Vec::new() }));
        // Words that are more on one side go to the end of the line.
        let sheet = compare("one two\n", "one\nthree two\n");
        let parts = |line| sheet.mark(Side::New, line).unwrap().parts;
        assert_eq!((parts(0), parts(1)), (vec![(3, None)], vec![(0, Some(5))]));
    }

    #[test]
    fn hidden_lines_are_copied_too() {
        let new = lines(100, &[50]);
        let sheet = compare(&lines(100, &[]), &new);
        assert_eq!(sheet.copied(all(&sheet, None), None, false), new.replace('\n', "\r\n"));
    }

    #[test]
    fn guides_follow_the_steps_of_the_file() {
        let sheet = Sheet::file("a.ts", Text::new("a {\n  b {\n    c\n\n    d\n  }\n\n}\n"));
        assert_eq!(sheet.indent(), 2);
        assert_eq!(
            [0, 1, 2, 3, 4, 5, 6, 7].map(|line| sheet.blocks(Side::New).level(line)),
            [0, 1, 2, 2, 2, 1, 1, 0]
        );
        assert_eq!(Sheet::file("a.ts", Text::new("a\n\tb\n")).indent(), 4);
        assert_eq!(Sheet::file("a.ts", Text::new("a\n\tb\n")).blocks(Side::New).level(1), 1);
    }

    #[test]
    fn a_new_file_shows_nothing_as_removed() {
        let sheet = compare("", "a\nb");
        assert_eq!(sheet.len(), 2);
        assert_eq!(sheet.flat(0), Flat { old: NONE, new: 0 });
    }

    #[test]
    fn rows_know_what_they_show() {
        let sheet = compare(&lines(40, &[]), &lines(40, &[20]));
        let inline = Arranged::new(sheet.clone(), Layout::Inline, [100, 100]);
        // A bar, three lines, both versions, three lines, a bar.
        assert_eq!(inline.len(), 10);
        assert_eq!(inline.get(0), Content::Bar(0));
        assert_eq!(inline.get(4), Content::Line(None, Some(19)));
        assert_eq!(inline.get(5), Content::Line(None, Some(20)));
        assert_eq!((inline.row_of(19), inline.row_of(20)), (4, 5));
        assert_eq!((inline.row_of(2), inline.row_of(35)), (0, 9), "hidden ones are at their bar");
        assert!(inline.is_hidden(2) && !inline.is_hidden(20));
        assert_eq!(inline.height(), 2. * 24. + 8. * 16.);

        let split = Arranged::new(sheet, Layout::SideBySide, [100, 100]);
        assert_eq!(split.len(), 9);
        assert_eq!(split.get(4), Content::Line(Some(19), Some(20)));
        assert_eq!(split.get(1), Content::Line(Some(16), Some(16)));
    }

    #[test]
    fn a_row_is_as_high_as_its_longer_side() {
        let sheet = compare(&"word ".repeat(10), &"word ".repeat(30));
        let mut split = Arranged::new(sheet.clone(), Layout::SideBySide, [25, 25]);
        assert_eq!((split.len(), split.height()), (1, 6. * 16.));
        assert!(split.set_room([200, 50], 1.) && !split.set_room([200, 50], 1.));
        assert_eq!(split.height(), 3. * 16.);
        split.set_layout(Layout::Inline, [25, 25]);
        assert_eq!((split.len(), split.height()), (2, 8. * 16.));
    }

    /// Nothing may wait for the lines of a large file to be measured.
    #[test]
    fn many_long_lines_are_measured_when_they_are_seen() {
        let line = "word ".repeat(100);
        let new: String = (0..20_000).map(|n| format!("{n} {line}\n")).collect();
        let sheet = compare("", &new);
        let start = std::time::Instant::now();
        let mut all = Arranged::new(sheet, Layout::Inline, [77, 77]);
        assert!(start.elapsed().as_millis() < 400, "{:?}", start.elapsed());
        let (before, row) = (all.height(), 15_000);
        let grown = all.look_at(row);
        assert_eq!(all.height(), before + grown);
        assert_eq!(all.look_at(row), 0.);
        let text = all.sheet.at(row as u32, None);
        assert_eq!(
            all.top(row + 1) - all.top(row),
            f64::from(line::Pieces::new(text, 505, 77, 4).len()) * 16.
        );
    }

    #[test]
    fn blame_has_a_line_above_each_commit() {
        let line = |oid: &str, content: &str| BlameLine {
            oid: oid.into(),
            src_line: 1,
            line: 1,
            author: "A".into(),
            author_mail: "a@b".into(),
            author_time: 0,
            summary: "s".into(),
            content: content.into(),
            boundary: false,
        };
        let sheet = Sheet::blame(vec![line("a", "x\r"), line("a", "y\r"), line("b", "z"), line("a", "")]);
        let Kind::Blame(blame) = &sheet.kind else { panic!() };
        assert_eq!([0, 1, 2, 3].map(|line| blame.starts(line)), [true, false, true, true]);
        assert_eq!((blame.commits.len(), sheet.new.len(), sheet.new.line(0)), (2, 4, "x"));
        let rows = Arranged::new(Arc::new(sheet), Layout::Inline, [u32::MAX; 2]);
        assert_eq!(rows.height(), 4. * 18. + 3.);
    }
}
