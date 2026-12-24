//! Compares two texts line by line, then the lines that differ character by
//! character: `defaultLinesDiffComputer.ts`, `lineSequence.ts`,
//! `rangeMapping.ts` and the parts of the diff editor that prepare its result.
//! See LICENSE-monaco.txt.
use crate::align::{best, fewest_edits, Alignment, Cancelled, Edit, Run, Watch};
use crate::chars::{is_blank, Chars};
use crate::logarithm::ln;
use crate::optimize::{
    extend_to_words, join_close, join_over_short_lines, join_over_short_text, optimize, Sequence,
};
use crate::text::{units, Position, Span, Text};
use crate::Change;
use std::collections::HashMap;
use std::ops::Range;

/// Below these lengths, both texts together, the better algorithm is fast enough.
const FEW_LINES: usize = 1700;
const FEW_CHARS: usize = 500;

/// All changes, and whether there was time to find the best ones.
pub(crate) fn changes(old: &Text, new: &Text, watch: &Watch) -> Result<(Vec<Change>, bool), Cancelled> {
    let whole = |text: &Text| Span { start: Position::default(), end: end_of(text, text.len() - 1) };
    match (old.is_empty(), new.is_empty()) {
        (true, true) => return Ok((Vec::new(), true)),
        (false, false) => {}
        _ => {
            let change = Change {
                old: 0..old.len(),
                new: 0..new.len(),
                inner: vec![(whole(old), whole(new))],
                aligned: vec![],
            };
            return Ok((vec![change], true));
        }
    }

    let (mut trimmed, mut exact) = (HashMap::new(), HashMap::new());
    let a = Lines::new(old, &mut trimmed, &mut exact, watch)?;
    let b = Lines::new(new, &mut trimmed, &mut exact, watch)?;
    drop((trimmed, exact));
    let found = if a.len() + b.len() < FEW_LINES {
        let score = |i: usize, j: usize| match a.exact.get(i) == b.exact.get(j) {
            true => b.scores.get(j).copied().unwrap_or(0.0),
            false => 0.99,
        };
        best(&a.trimmed, &b.trimmed, score, watch)?
    } else {
        fewest_edits(&a.trimmed, &b.trimmed, watch)?
    };
    let mut complete = found.complete;
    let edits = optimize(&a, &b, found.edits, watch)?;
    let letters = |run: Run| {
        let mut total = 0;
        for line in a.letters.get(run.start..run.end).unwrap_or(&[]) {
            total += usize::from(*line);
            if total > 4 {
                break;
            }
        }
        total
    };
    let edits = join_over_short_lines(edits, letters, watch)?;

    let mut inner = Vec::new();
    let mut refine = |edit: Edit| -> Result<(), Cancelled> {
        let part = refine(old, new, edit, watch)?;
        complete &= part.complete;
        inner.extend(part.spans);
        Ok(())
    };
    let mut done = (0, 0);
    let end = Edit::new((a.len(), a.len()), (b.len(), b.len()));
    for edit in edits.into_iter().chain([end]) {
        // Lines that are equal but for the blanks around them.
        for (i, j) in (done.0..edit.a.start).zip(done.1..) {
            if a.exact.get(i) != b.exact.get(j) {
                refine(Edit::new((i, i + 1), (j, j + 1)))?;
            }
        }
        done = (edit.a.end, edit.b.end);
        if edit != end {
            refine(edit)?;
        }
    }
    Ok((group(&a, &b, inner, watch)?, complete))
}

struct Lines {
    /// Equal numbers for lines that are equal without the blanks around them.
    trimmed: Vec<u32>,
    exact: Vec<u32>,
    /// In UTF-16 units. Counting them again for each difference of a long line would take forever.
    lengths: Vec<u32>,
    /// How much it is worth to match a line.
    scores: Vec<f64>,
    indents: Vec<u32>,
    /// Characters that are not blank, as far as 5.
    letters: Vec<u8>,
}

impl Lines {
    fn new<'a>(
        text: &'a Text,
        trimmed: &mut HashMap<&'a str, u32>,
        exact: &mut HashMap<&'a str, u32>,
        watch: &Watch,
    ) -> Result<Lines, Cancelled> {
        let mut lines = Lines {
            trimmed: vec![],
            exact: vec![],
            lengths: vec![],
            scores: vec![],
            indents: vec![],
            letters: vec![],
        };
        for n in 0..text.len() {
            watch.check()?;
            let line = text.line(n);
            let number = |numbers: &mut HashMap<&'a str, u32>, line| {
                let next = numbers.len() as u32;
                *numbers.entry(line).or_insert(next)
            };
            let bare = line.trim_matches(is_blank_char);
            lines.trimmed.push(number(trimmed, bare));
            lines.exact.push(number(exact, line));
            let length = units(line);
            lines.lengths.push(length as u32);
            lines.scores.push(if line.is_empty() { 0.1 } else { 1.0 + ln(1 + length) });
            lines.indents.push(line.bytes().take_while(|byte| matches!(byte, b' ' | b'\t')).count() as u32);
            lines.letters.push(
                bare.chars()
                    .filter(|&char| !is_blank_char(char))
                    .take(5)
                    .map(char::len_utf16)
                    .sum::<usize>()
                    .min(5) as u8,
            );
        }
        Ok(lines)
    }

    fn end_of(&self, line: u32) -> Position {
        Position { line, column: self.lengths.get(line as usize).copied().unwrap_or(0) }
    }
}

fn is_blank_char(char: char) -> bool {
    u16::try_from(u32::from(char)).is_ok_and(is_blank)
}

impl Sequence for Lines {
    type Element = u32;

    fn len(&self) -> usize {
        self.trimmed.len()
    }

    fn element(&self, at: usize) -> Option<u32> {
        self.trimmed.get(at).copied()
    }

    fn same(&self, one: usize, other: usize) -> bool {
        self.exact.get(one) == self.exact.get(other)
    }

    fn boundary(&self, at: usize) -> i32 {
        let indent = |at: Option<usize>| {
            at.and_then(|at| self.indents.get(at)).map_or(0, |&indent| indent.min(1 << 28) as i32)
        };
        1000 - (indent(at.checked_sub(1)) + indent(Some(at)))
    }
}

/// Reads the whole line. `Lines::end_of` does not.
fn end_of(text: &Text, line: u32) -> Position {
    Position { line, column: units(text.line(line)) as u32 }
}

struct Refined {
    spans: Vec<(Span, Span)>,
    complete: bool,
}

/// Finds what differs within the lines of an edit.
fn refine(old: &Text, new: &Text, edit: Edit, watch: &Watch) -> Result<Refined, Cancelled> {
    let line = |n: usize| n as u32;
    let start = |n: usize| Position { line: line(n), column: 0 };
    let (Run { start: a0, end: a1 }, Run { start: b0, end: b1 }) = (edit.a, edit.b);
    let ((from_a, to_a), (from_b, to_b)) = if line(a1) < old.len() && line(b1) < new.len() {
        ((start(a0), start(a1)), (start(b0), start(b1)))
    } else if (a0 < a1 && b0 < b1) || a0 == 0 || b0 == 0 {
        // The end of the texts, where no line follows.
        (
            (start(a0), end_of(old, line(a1).saturating_sub(1))),
            (start(b0), end_of(new, line(b1).saturating_sub(1))),
        )
    } else {
        // Added or removed at the end: with the line break before.
        (
            (end_of(old, line(a0) - 1), end_of(old, line(a1) - 1)),
            (end_of(new, line(b0) - 1), end_of(new, line(b1) - 1)),
        )
    };
    let (a, b) = (Chars::new(old, from_a, to_a), Chars::new(new, from_b, to_b));
    let Alignment { edits, complete } = if a.len() + b.len() < FEW_CHARS {
        best(a.units(), b.units(), |_, _| 1.0, watch)?
    } else {
        fewest_edits(a.units(), b.units(), watch)?
    };
    let edits = optimize(&a, &b, edits, watch)?;
    let edits = extend_to_words(&a, &b, edits, watch)?;
    let edits = join_close(edits);
    let edits = join_over_short_text(&a, &b, edits, watch)?;
    let span =
        |chars: &Chars, run: Run| Span { start: chars.position(run.start), end: chars.position(run.end) };
    Ok(Refined { spans: edits.iter().map(|edit| (span(&a, edit.a), span(&b, edit.b))).collect(), complete })
}

/// Makes changes of whole lines from the differences within them.
fn group(
    old: &Lines,
    new: &Lines,
    inner: Vec<(Span, Span)>,
    watch: &Watch,
) -> Result<Vec<Change>, Cancelled> {
    let mut changes: Vec<Change> = Vec::new();
    // The lines of the first and of the last difference of a change, which decide
    // what belongs to it and where it ends. Those between do not.
    let mut first = (0..0, 0..0);
    let mut last = (0..0, 0..0);
    for (a, b) in inner {
        watch.check()?;
        let lines = whole_lines(old, new, &a, &b);
        let touch = |one: &Range<u32>, other: &Range<u32>| one.start <= other.end && other.start <= one.end;
        let join = |one: &Range<u32>, other: &Range<u32>| one.start.min(other.start)..one.end.max(other.end);
        let spans = to_line_ends(old, new, a, b);
        match changes.last_mut() {
            Some(change) if touch(&last.0, &lines.0) || touch(&last.1, &lines.1) => {
                (change.old, change.new) = (join(&first.0, &lines.0), join(&first.1, &lines.1));
                change.inner.push(spans);
            }
            _ => {
                changes.push(Change {
                    old: lines.0.clone(),
                    new: lines.1.clone(),
                    inner: vec![spans],
                    aligned: vec![],
                });
                first = lines.clone();
            }
        }
        last = lines;
    }
    for change in &mut changes {
        change.aligned = aligned(old, change, watch)?;
    }
    Ok(changes)
}

/// The lines of a change that stand side by side because they have text in common.
fn aligned(old: &Lines, change: &Change, watch: &Watch) -> Result<Vec<(u32, u32)>, Cancelled> {
    let mut last = (change.old.start, change.new.start);
    let end = (change.old.end, change.new.end);
    let mut found = Vec::new();
    // The first pair may leave one side without lines, all others would do so for nothing.
    let mut first = true;
    let mut align = |line: (u32, u32)| {
        if line.0 < last.0 || line.1 < last.1 || !first && (line.0 == last.0 || line.1 == last.1) {
            return;
        }
        first = false;
        if line != last {
            last = line;
            found.push(line);
        }
    };
    for (a, b) in &change.inner {
        watch.check()?;
        if a.start.column > 0 && b.start.column > 0 {
            align((a.start.line, b.start.line));
        }
        if a.end.column < old.end_of(a.end.line).column {
            align((a.end.line, b.end.line));
        }
    }
    found.retain(|line| line.0 <= end.0 && line.1 <= end.1);
    Ok(found)
}

/// The lines that a difference changes, without those it only touches with an end.
fn whole_lines(old: &Lines, new: &Lines, a: &Span, b: &Span) -> (Range<u32>, Range<u32>) {
    let ends_before =
        a.end.column == 0 && b.end.column == 0 && a.start.line <= a.end.line && b.start.line <= b.end.line;
    let end = |span: &Span| span.end.line + u32::from(!ends_before);
    let at_end = |lines: &Lines, at: Position| at.column >= lines.end_of(at.line).column;
    let starts_after =
        at_end(new, b.start) && at_end(old, a.start) && a.start.line < end(a) && b.start.line < end(b);
    let start = |span: &Span| span.start.line + u32::from(starts_after);
    (start(a)..end(a), start(b)..end(b))
}

/// The diff editor lets differences of whole lines include their line break.
fn to_line_ends(old: &Lines, new: &Lines, mut a: Span, mut b: Span) -> (Span, Span) {
    let whole = |lines: &Lines, span: &Span| {
        span.start.column == 0
            && span.end == lines.end_of(span.end.line)
            && span.end.line + 1 < lines.lengths.len() as u32
    };
    if (a.end.column != 0 || b.end.column != 0) && whole(old, &a) && whole(new, &b) {
        a.end = Position { line: a.end.line + 1, column: 0 };
        b.end = Position { line: b.end.line + 1, column: 0 };
    }
    (a, b)
}
