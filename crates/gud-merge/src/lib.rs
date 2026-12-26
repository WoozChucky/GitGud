//! A file in conflict: what each side has, what of it is taken, and the text
//! that comes out. Git has divided the file, and only its marks are read here.
//! Nothing is compared or matched, because a file that is joined wrongly
//! without anybody noticing is the worst that can happen.
//!
//! The result always ends its lines with `\n`, as a text field does.
//! [`Merge::file`] puts back what each line of the file really had, and what
//! was not touched stays as it was, byte for byte.

mod choose;
mod read;

use std::collections::HashSet;
use std::ops::Range;

pub use choose::{Refused, Typed};
pub use read::{is_marked, last_without_end, marker_size, marker_size_in, Unreadable, MARKER};

/// To Git, "ours" is the commit that is checked out while it merges. During a
/// rebase that is the one to build on, and "theirs" the own commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Ours,
    Theirs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// Only at the end of a file.
    None,
    Lf,
    CrLf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// Without its end, and without a byte order mark.
    pub text: String,
    pub end: End,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// What both sides started from. Only some styles of markers have it.
    pub base: Option<Vec<Line>>,
    pub ours: Vec<Line>,
    pub theirs: Vec<Line>,
    pub state: State,
}

impl Conflict {
    pub fn side(&self, side: Side) -> &[Line] {
        match side {
            Side::Ours => &self.ours,
            Side::Theirs => &self.theirs,
        }
    }

    /// Both sides read the same and differ only in how lines end, which nobody
    /// can see.
    pub fn looks_the_same(&self) -> bool {
        self.ours.iter().map(|line| &line.text).eq(self.theirs.iter().map(|line| &line.text))
    }
}

/// What was decided about a conflict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Open,
    /// Lines by their number in their side, in the order they are in the result.
    Taken {
        lines: Vec<(Side, u32)>,
    },
    /// There is nothing in the result for it.
    Neither,
    /// Somebody wrote in its place, so it is not known which lines are taken.
    Typed,
    /// Its text was suggested, and nobody has changed it. It counts as decided, but
    /// until it is confirmed somebody should look at it.
    Suggested {
        is_confirmed: bool,
    },
}

impl State {
    /// Whether somebody still has to do with it.
    fn is_unsettled(&self) -> bool {
        matches!(self, State::Open | State::Suggested { is_confirmed: false })
    }
}

/// Something that changed in the result, for the field that shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Edit {
    /// In bytes, before the change.
    pub range: Range<usize>,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
}

/// What stands between the result and a finished file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
    Nothing,
    /// So many conflicts nobody has decided about.
    Open(usize),
    /// All are decided, but this line of the result, from 1, looks like a marker.
    /// It can be text about Git. It can also be a conflict inside a side, which
    /// Git writes when two renamed files come together under one name. So
    /// somebody has to be asked before the file counts as solved.
    Markers {
        line: u32,
    },
}

/// A line of the file as one side has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SideRow<'a> {
    /// Counted from 1, as if every conflict was solved with this side.
    pub line: u32,
    pub text: &'a str,
    /// The conflict it is part of, and its number in there.
    pub conflict: Option<(usize, u32)>,
    pub ticked: bool,
}

/// Where a conflict is.
#[derive(Debug, Clone)]
struct Place {
    /// In the result.
    region: Range<usize>,
    /// In the text that was read, with all of its markers.
    marked: Range<usize>,
}

/// A file while its conflicts are being solved.
///
/// In the result, an open conflict is an empty line of its own: there has to be
/// something to see and to put the caret on. [`file`](Self::file) has Git's
/// markers there instead, so what was saved half done can be opened again.
#[derive(Debug, Clone)]
pub struct Merge {
    /// As it was read.
    marked: String,
    text: String,
    /// How each line of `text` ends in the file.
    ends: Vec<End>,
    /// How long the markers are.
    size: usize,
    /// How a line ends that has no end of its own yet: like most of them.
    usual: End,
    /// Whether the file starts with a byte order mark: as it was read, in ours, in
    /// theirs.
    marks: [bool; 3],
    conflicts: Vec<Conflict>,
    places: Vec<Place>,
    done: Vec<choose::Done>,
    undone: Vec<choose::Done>,
}

const MARK: char = '\u{feff}';

impl Merge {
    pub fn conflicts(&self) -> &[Conflict] {
        &self.conflicts
    }

    /// How many conflicts nobody has decided about yet.
    pub fn open(&self) -> usize {
        self.conflicts.iter().filter(|conflict| conflict.state == State::Open).count()
    }

    /// Only when this is `Nothing` may a file be marked as solved without a
    /// question.
    pub fn left(&self) -> Left {
        match self.open() {
            0 => match read::marker_line(&self.text, self.size.min(MARKER)) {
                Some(line) => Left::Markers { line },
                None => Left::Nothing,
            },
            open => Left::Open(open),
        }
    }

    /// The conflict to go to from another one, round and round. As long as some
    /// are open, or have a text that nobody has confirmed, it is one of those.
    pub fn after(&self, from: Option<usize>, step: Step) -> Option<usize> {
        let count = self.conflicts.len();
        let any = !self.conflicts.iter().any(|conflict| conflict.state.is_unsettled());
        let first = match (from, step) {
            (Some(from), Step::Next) => from + 1,
            (Some(from), Step::Previous) => from + count.saturating_sub(1),
            (None, Step::Next) => 0,
            (None, Step::Previous) => count.saturating_sub(1),
        };
        let nth = |n| match step {
            Step::Next => (first + n) % count,
            Step::Previous => (first + count - n) % count,
        };
        (0..count).map(nth).find(|&at| any || self.conflicts[at].state.is_unsettled())
    }

    /// The text for the field.
    pub fn result(&self) -> &str {
        &self.text
    }

    /// Where a conflict is in the result, in bytes. Empty when nothing is taken.
    pub fn region(&self, conflict: usize) -> Range<usize> {
        self.places.get(conflict).map_or(0..0, |place| place.region.clone())
    }

    /// So many lines of the result right before a conflict, and right behind it, up
    /// to the next one that is open.
    pub fn around(&self, conflict: usize, lines: usize) -> (Vec<&str>, Vec<&str>) {
        let Some(place) = self.places.get(conflict) else { return Default::default() };
        let is_open = |at: &usize| self.conflicts[*at].state == State::Open;
        let before = (0..conflict).rev().find(is_open).map_or(0, |at| self.places[at].region.end);
        let after = (conflict + 1..self.places.len()).find(is_open);
        let after = after.map_or(self.text.len(), |at| self.places[at].region.start);
        let mut above: Vec<&str> =
            self.text[before..place.region.start].split_terminator('\n').rev().take(lines).collect();
        above.reverse();
        let below = self.text[place.region.end..after].split_terminator('\n').take(lines).collect();
        (above, below)
    }

    /// The whole file as one side has it, for showing beside the result. What
    /// Git could join by itself is the same on both sides.
    pub fn side(&self, side: Side) -> Vec<SideRow<'_>> {
        let mut rows = Vec::new();
        let mut line = 0;
        let mut add = |text, conflict, ticked| {
            line += 1;
            rows.push(SideRow { line, text, conflict, ticked });
        };
        let mut from = if self.marked.starts_with(MARK) { MARK.len_utf8() } else { 0 };
        for (at, (conflict, place)) in self.conflicts.iter().zip(&self.places).enumerate() {
            read::lines(&self.marked[from..place.marked.start]).for_each(|line| add(line.0, None, false));
            let taken: HashSet<u32> = match &conflict.state {
                State::Taken { lines } => {
                    lines.iter().filter(|(of, _)| *of == side).map(|(_, n)| *n).collect()
                }
                _ => HashSet::new(),
            };
            for (line, n) in conflict.side(side).iter().zip(0..) {
                add(&line.text, Some((at, n)), taken.contains(&n));
            }
            from = place.marked.end;
        }
        read::lines(&self.marked[from..]).for_each(|line| add(line.0, None, false));
        rows
    }

    /// What to write into the file. Open conflicts are there as Git wrote them,
    /// but with longer markers when something else in the file looks like one:
    /// otherwise nobody could read it again. See [`marker_size_in`].
    pub fn file(&self) -> String {
        let mut file = Writer { out: String::new(), ends: self.ends.iter() };
        if self.has_mark() {
            file.out.push(MARK);
        }
        let mut from = 0;
        let mut open = Vec::new();
        for (conflict, place) in self.conflicts.iter().zip(&self.places) {
            if conflict.state != State::Open {
                continue;
            }
            file.write(&self.text[from..place.region.start]);
            file.start_line(self.usual);
            let start = file.out.len();
            file.out.push_str(&self.marked[place.marked.clone()]);
            open.push(start..file.out.len());
            file.skip(&self.text[place.region.clone()]);
            from = place.region.end;
        }
        if from > 0 && from < self.text.len() {
            file.start_line(self.usual);
        }
        file.write(&self.text[from..]);
        match self.size_beside(&file.out, &open) {
            size if size == self.size => file.out,
            size => read::with_markers(&file.out, &open, self.size, size),
        }
    }

    /// How long markers have to be when the open conflicts are at these places in
    /// the file.
    fn size_beside(&self, file: &str, open: &[Range<usize>]) -> usize {
        let starts = std::iter::once(0).chain(open.iter().map(|place| place.end));
        let ends = open.iter().map(|place| place.start).chain([file.len()]);
        let others: Vec<&str> = starts.zip(ends).map(|(start, end)| &file[start..end]).collect();
        let is_confusing = |text: &&str| {
            // Longer ones were there before, or could be taken for Git's.
            let longest = read::longest_marker(text, Some(b'<'));
            is_marked(text, self.size) || (longest > self.size && !is_marked(&self.marked, longest))
        };
        if open.is_empty() || !others.iter().any(is_confusing) {
            return self.size;
        }
        let all = others.into_iter().chain([&*self.marked]);
        1 + all.map(|text| read::longest_marker(text, None)).max().unwrap_or(self.size)
    }

    fn has_mark(&self) -> bool {
        let [front, ours, theirs] = self.marks;
        match self.conflicts.first().map(|conflict| &conflict.state) {
            // Where the file starts with a conflict, the marks are in there.
            None | Some(State::Open) => front,
            _ if ours == theirs => ours,
            Some(State::Taken { lines }) => match lines.first() {
                Some((Side::Theirs, _)) => theirs,
                _ => ours,
            },
            Some(State::Neither) => false,
            _ => ours,
        }
    }
}

/// Puts the ends of the file back.
struct Writer<'a> {
    out: String,
    ends: std::slice::Iter<'a, End>,
}

impl Writer<'_> {
    fn write(&mut self, text: &str) {
        for line in text.split_inclusive('\n') {
            match line.strip_suffix('\n') {
                Some(line) => {
                    self.out.push_str(line);
                    self.out.push_str(match self.ends.next() {
                        Some(End::CrLf) => "\r\n",
                        _ => "\n",
                    });
                }
                None => self.out.push_str(line),
            }
        }
    }

    fn skip(&mut self, text: &str) {
        for _ in text.matches('\n') {
            self.ends.next();
        }
    }

    fn start_line(&mut self, usual: End) {
        let is_new = self.out.is_empty() || self.out.ends_with(['\n', MARK]);
        if !is_new {
            self.out.push_str(if usual == End::CrLf { "\r\n" } else { "\n" });
        }
    }
}
