//! Reading the markers of Git, and only what is certain.

use std::ops::Range;

use crate::{Conflict, End, Line, Merge, Place, State, MARK};

/// How long the markers of Git are, unless the attribute `conflict-marker-size`
/// says something else.
pub const MARKER: usize = 7;

/// Why a file cannot be divided into its conflicts. Lines count from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreadable {
    /// A marker is missing, or is where it cannot be.
    Broken { line: u32 },
    /// A conflict starts inside another one.
    Nested { line: u32 },
}

/// The lines of a text without their ends, and what those are.
pub(crate) fn lines(text: &str) -> impl Iterator<Item = (&str, End)> {
    text.split_inclusive('\n').map(|line| match line.strip_suffix('\n') {
        Some(line) => match line.strip_suffix('\r') {
            Some(line) => (line, End::CrLf),
            None => (line, End::Lf),
        },
        None => (line, End::None),
    })
}

/// What a line starts with, when that could be a marker, and how often.
fn run(line: &str) -> Option<(u8, usize)> {
    let first = *line.as_bytes().first().filter(|first| b"<|=>".contains(first))?;
    Some((first, line.bytes().take_while(|byte| *byte == first).count()))
}

/// The marker of exactly this size that a line without its end is. Git writes a
/// space and a name behind it, or nothing.
fn marker(line: &str, size: usize) -> Option<u8> {
    let (first, count) = run(line)?;
    (count == size && matches!(line.as_bytes().get(count), None | Some(b' '))).then_some(first)
}

/// How long the longest line of this text is that has the shape of a marker, of
/// one kind or of any.
pub(crate) fn longest_marker(text: &str, of: Option<u8>) -> usize {
    let shape = |line: &str| {
        run(line).filter(|(kind, count)| {
            of.is_none_or(|of| of == *kind) && matches!(line.as_bytes().get(*count), None | Some(b' '))
        })
    };
    lines(text.trim_start_matches(MARK))
        .filter_map(|(line, _)| shape(line))
        .map(|(_, count)| count)
        .max()
        .unwrap_or(0)
}

/// How long the markers in a file that was saved half done are. [`Merge::file`]
/// writes longer ones when somebody has written something beside them that looks
/// like one. `usual` is what they have to be for these versions, which can have
/// long ones as text.
pub fn marker_size_in(file: &str, versions: &[&str], usual: usize) -> usize {
    let longest = longest_marker(file, Some(b'<'));
    let is_text = || versions.iter().any(|text| is_marked(text, longest));
    let is_read = || Merge::read(file, longest).is_ok_and(|merge| !merge.conflicts().is_empty());
    if longest > usual && !is_text() && is_read() {
        longest
    } else {
        usual
    }
}

/// The file with longer markers in the conflicts at these places.
pub(crate) fn with_markers(file: &str, open: &[Range<usize>], from: usize, to: usize) -> String {
    let mut text = String::new();
    let mut at = 0;
    for place in open {
        text.push_str(&file[at..place.start]);
        for line in file[place.clone()].split_inclusive('\n') {
            let bare = lines(line).next().map_or("", |(bare, _)| bare);
            if marker(bare, from).is_some() {
                text.push_str(&line[..1].repeat(to - from));
            }
            text.push_str(line);
        }
        at = place.end;
    }
    text + &file[at..]
}

/// Whether a line of this text could be mistaken for a marker of this size.
pub fn is_marked(text: &str, size: usize) -> bool {
    lines(text.trim_start_matches(MARK)).any(|(line, _)| marker(line, size).is_some())
}

/// The first line that starts or ends a conflict, or could, with markers of this
/// size or longer. A line of `=` alone is a headline in many texts.
pub(crate) fn marker_line(text: &str, size: usize) -> Option<u32> {
    let is_marker = |line: &str| {
        run(line).is_some_and(|(of, count)| {
            of != b'=' && count >= size && matches!(line.as_bytes().get(count), None | Some(b' '))
        })
    };
    lines(text).zip(1..).find(|((line, _), _)| is_marker(line)).map(|(_, count)| count)
}

/// How long markers have to be for a file with these versions, so that no line
/// of its own looks like one: `usual`, or longer than anything in them.
pub fn marker_size(versions: &[&str], usual: usize) -> usize {
    if !versions.iter().any(|text| is_marked(text, usual)) {
        return usual;
    }
    let runs = versions.iter().flat_map(|text| lines(text.trim_start_matches(MARK)));
    runs.filter_map(|(line, _)| run(line)).map(|(_, count)| count).max().unwrap_or(usual) + 1
}

#[derive(Default)]
struct Reading {
    start: usize,
    base: Option<Vec<Line>>,
    ours: Vec<Line>,
    theirs: Vec<Line>,
}

enum Part {
    Common,
    Ours(Reading),
    Base(Reading),
    Theirs(Reading),
}

impl Merge {
    /// Reads a file with markers of this size, in any of Git's styles. A file
    /// without any has no conflicts.
    ///
    /// Only the caller knows whether lines that look like markers are Git's:
    /// see [`marker_size`].
    pub fn read(marked: &str, marker_size: usize) -> Result<Merge, Unreadable> {
        let all = marked.matches('\n').count();
        let usual = if marked.matches("\r\n").count() * 2 > all { End::CrLf } else { End::Lf };
        let body = marked.strip_prefix(MARK).unwrap_or(marked);
        let mut merge = Merge {
            marked: marked.to_owned(),
            text: String::new(),
            ends: Vec::new(),
            size: marker_size,
            usual,
            marks: [body.len() < marked.len(); 3],
            conflicts: Vec::new(),
            places: Vec::new(),
            done: Vec::new(),
            undone: Vec::new(),
        };
        let mut at = marked.len() - body.len();
        let mut part = Part::Common;
        let mut count = 0;
        for (line, end) in lines(body) {
            count += 1;
            let start = at;
            at += line.len()
                + match end {
                    End::None => 0,
                    End::Lf => 1,
                    End::CrLf => 2,
                };
            let owned = || Line { text: line.to_owned(), end };
            part = match (marker(line, marker_size), part) {
                (None, Part::Common) => {
                    merge.text.push_str(line);
                    if end != End::None {
                        merge.text.push('\n');
                        merge.ends.push(end);
                    }
                    Part::Common
                }
                (None, Part::Ours(mut reading)) => {
                    reading.ours.push(owned());
                    Part::Ours(reading)
                }
                (None, Part::Base(mut reading)) => {
                    reading.base.get_or_insert_default().push(owned());
                    Part::Base(reading)
                }
                (None, Part::Theirs(mut reading)) => {
                    reading.theirs.push(owned());
                    Part::Theirs(reading)
                }
                (Some(b'<'), Part::Common) => Part::Ours(Reading { start, ..Reading::default() }),
                (Some(b'<'), _) => return Err(Unreadable::Nested { line: count }),
                (Some(b'|'), Part::Ours(reading)) => {
                    Part::Base(Reading { base: Some(Vec::new()), ..reading })
                }
                (Some(b'='), Part::Ours(reading) | Part::Base(reading)) => Part::Theirs(reading),
                (Some(b'>'), Part::Theirs(reading)) => {
                    merge.add(reading, at);
                    Part::Common
                }
                (Some(_), _) => return Err(Unreadable::Broken { line: count }),
            };
        }
        match part {
            Part::Common => Ok(merge),
            _ => Err(Unreadable::Broken { line: count }),
        }
    }

    fn add(&mut self, mut read: Reading, end: usize) {
        if self.conflicts.is_empty() && self.text.is_empty() {
            // Where the first line of the file is in conflict, each side has its own
            // mark. Further down it is only a letter that nobody sees.
            let bare = |lines: &mut Vec<Line>| {
                let first = lines.first_mut()?;
                first.text = first.text.strip_prefix(MARK)?.to_owned();
                Some(())
            };
            let [front, ..] = self.marks;
            let (ours, theirs) = (bare(&mut read.ours).is_some(), bare(&mut read.theirs).is_some());
            self.marks = [front, front || ours, front || theirs];
            read.base.as_mut().map(bare);
        }
        let start = self.text.len();
        self.text.push('\n');
        self.ends.push(self.usual);
        self.places.push(Place { region: start..start + 1, marked: read.start..end });
        let Reading { base, ours, theirs, .. } = read;
        self.conflicts.push(Conflict { base, ours, theirs, state: State::Open });
    }

    /// The last line of ours and of theirs, where it has no end (see
    /// [`last_without_end`]). Git writes one between its markers in any case.
    /// Only before anything is chosen.
    pub fn with_last(mut self, ours: Option<&str>, theirs: Option<&str>) -> Self {
        let last = self.conflicts.last_mut().zip(self.places.last());
        if let Some((conflict, _)) = last.filter(|(_, place)| place.marked.end == self.marked.len()) {
            for (last, lines) in [(ours, &mut conflict.ours), (theirs, &mut conflict.theirs)] {
                let Some((last, line)) = last.zip(lines.last_mut()) else { continue };
                // With Git's end behind it, a `\r` was read as a part of that.
                for last in [last, last.trim_start_matches(MARK)] {
                    if [last, last.strip_suffix('\r').unwrap_or(last)].contains(&&*line.text) {
                        *line = Line { text: last.to_owned(), end: End::None };
                        break;
                    }
                }
            }
        }
        self
    }
}

/// The last line of a version when nothing ends it, for [`Merge::with_last`].
pub fn last_without_end(version: &str) -> Option<&str> {
    version.rsplit('\n').next().filter(|last| !last.is_empty())
}
