//! The characters of some lines as one sequence: `linesSliceCharSequence.ts`
//! of Monaco. See LICENSE-monaco.txt.
use crate::align::Run;
use crate::optimize::Sequence;
use crate::text::{Position, Text};

const NEW_LINE: u16 = b'\n' as u16;

pub(crate) struct Chars {
    /// UTF-16 units, with a line break between lines.
    units: Vec<u16>,
    /// Where each line starts in `units`.
    lines: Vec<usize>,
    start: Position,
}

impl Chars {
    /// The text from one position to another.
    pub fn new(text: &Text, start: Position, end: Position) -> Chars {
        let (mut units, mut lines) = (Vec::new(), vec![0]);
        for n in start.line..=end.line {
            let line = text.line(n);
            let from = if n == start.line { text.byte(start) } else { 0 };
            let to = if n == end.line { text.byte(end) } else { line.len() };
            let part = line.get(from..to).unwrap_or("");
            if part.is_ascii() {
                units.extend(part.bytes().map(u16::from));
            } else {
                units.extend(part.encode_utf16());
            }
            if n < end.line {
                units.push(NEW_LINE);
                lines.push(units.len());
            }
        }
        Chars { units, lines, start }
    }

    pub fn units(&self) -> &[u16] {
        &self.units
    }

    pub fn part(&self, run: Run) -> &[u16] {
        self.units.get(run.start..run.end).unwrap_or(&[])
    }

    pub fn rest(&self, from: usize) -> &[u16] {
        self.units.get(from..).unwrap_or(&[])
    }

    fn line_of(&self, at: usize) -> usize {
        self.lines.partition_point(|&start| start <= at).saturating_sub(1)
    }

    pub fn position(&self, at: usize) -> Position {
        let line = self.line_of(at);
        let before = if line == 0 { self.start.column } else { 0 };
        let column = at - self.lines.get(line).copied().unwrap_or(0);
        Position { line: self.start.line + line as u32, column: before + column as u32 }
    }

    /// How many line breaks lie between the ends.
    pub fn lines_in(&self, run: Run) -> usize {
        self.line_of(run.end) - self.line_of(run.start)
    }

    /// From the start of its first line to the first start of a line at or after its end.
    pub fn whole_lines(&self, run: Run) -> Run {
        let start = self.lines.get(self.line_of(run.start)).copied().unwrap_or(0);
        let next = self.lines.partition_point(|&start| start < run.end);
        Run::new(start, self.lines.get(next).copied().unwrap_or(self.units.len()))
    }

    /// The word around a character, if it is part of one.
    pub fn word(&self, at: usize) -> Option<Run> {
        let before = self.units.get(..=at)?;
        let letters = before.iter().rev().take_while(|&&unit| is_word(unit)).count();
        let after = self.rest(at).iter().take_while(|&&unit| is_word(unit)).count();
        (letters > 0).then(|| Run::new(at + 1 - letters, at + after))
    }
}

/// Monaco counts only these as parts of words here.
fn is_word(unit: u16) -> bool {
    u8::try_from(unit).is_ok_and(|byte| byte.is_ascii_alphanumeric())
}

/// What JavaScript's `trim` and `\s` take as blank. All of it is one unit long.
pub(crate) fn is_blank(unit: u16) -> bool {
    matches!(unit, 0x09..=0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Lower,
    Upper,
    Digit,
    End,
    Other,
    Separator,
    Blank,
    Cr,
    Lf,
}

impl Kind {
    fn of(unit: Option<u16>) -> Kind {
        let Some(unit) = unit else { return Kind::End };
        match u8::try_from(unit).unwrap_or(0) {
            b'\n' => Kind::Lf,
            b'\r' => Kind::Cr,
            b' ' | b'\t' => Kind::Blank,
            b'a'..=b'z' => Kind::Lower,
            b'A'..=b'Z' => Kind::Upper,
            b'0'..=b'9' => Kind::Digit,
            b',' | b';' => Kind::Separator,
            _ => Kind::Other,
        }
    }

    fn score(self) -> i32 {
        match self {
            Kind::Lower | Kind::Upper | Kind::Digit => 0,
            Kind::End | Kind::Cr | Kind::Lf => 10,
            Kind::Other => 2,
            Kind::Separator => 30,
            Kind::Blank => 3,
        }
    }
}

impl Sequence for Chars {
    type Element = u16;

    fn len(&self) -> usize {
        self.units.len()
    }

    fn element(&self, at: usize) -> Option<u16> {
        self.units.get(at).copied()
    }

    fn same(&self, one: usize, other: usize) -> bool {
        self.units.get(one) == self.units.get(other)
    }

    fn boundary(&self, at: usize) -> i32 {
        let before = Kind::of(at.checked_sub(1).and_then(|at| self.element(at)));
        let after = Kind::of(self.element(at));
        if before == Kind::Cr && after == Kind::Lf {
            return 0;
        }
        if before == Kind::Lf {
            // The line break belongs to the text before.
            return 150;
        }
        let change = match (before, after) {
            (Kind::Lower, Kind::Upper) => 11,
            _ if before != after => 10,
            _ => 0,
        };
        change + before.score() + after.score()
    }
}
