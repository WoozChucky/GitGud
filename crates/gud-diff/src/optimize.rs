//! Moves and joins edits so that people can read them:
//! `heuristicSequenceOptimizations.ts` of Monaco. See LICENSE-monaco.txt.
use crate::align::{Cancelled, Edit, Run, Watch};
use crate::chars::{is_blank, Chars};

/// What the rules below ask of lines and of characters.
pub(crate) trait Sequence {
    type Element: PartialEq;
    fn len(&self) -> usize;
    /// `None` outside the sequence. Two such places count as equal, as in JavaScript.
    fn element(&self, at: usize) -> Option<Self::Element>;
    /// Lines whose elements are equal can still differ in blanks; then this is false.
    fn same(&self, one: usize, other: usize) -> bool;
    /// How well an edit can start or end before this element.
    fn boundary(&self, at: usize) -> i32;
}

pub(crate) fn optimize<S: Sequence>(
    a: &S,
    b: &S,
    edits: Vec<Edit>,
    watch: &Watch,
) -> Result<Vec<Edit>, Cancelled> {
    let edits = join_by_shifting(a, b, edits, watch)?;
    // Monaco does this twice as well: "Sometimes, calling this function twice improves the result."
    let edits = join_by_shifting(a, b, edits, watch)?;
    shift_to_boundaries(a, b, edits, watch)
}

/// Insertions and deletions can often move without changing what they mean.
/// Those that reach their neighbour become one with it.
fn join_by_shifting<S: Sequence>(
    a: &S,
    b: &S,
    edits: Vec<Edit>,
    watch: &Watch,
) -> Result<Vec<Edit>, Cancelled> {
    // To the left first.
    let mut left: Vec<Edit> = Vec::with_capacity(edits.len());
    for mut edit in edits {
        watch.check()?;
        if let Some(before) = left.last_mut().filter(|_| edit.a.is_empty() || edit.b.is_empty()) {
            let gap = edit.a.start.saturating_sub(before.a.end);
            let fits = |by: &usize| {
                a.element(edit.a.start.wrapping_sub(*by)) == a.element(edit.a.end.wrapping_sub(*by))
                    && b.element(edit.b.start.wrapping_sub(*by)) == b.element(edit.b.end.wrapping_sub(*by))
            };
            let by = (1..=gap).take_while(fits).count();
            if by == gap {
                before.a.end = edit.a.end.saturating_sub(gap);
                before.b.end = edit.b.end.saturating_sub(gap);
                continue;
            }
            edit = edit.moved(-(by as isize));
        }
        left.push(edit);
    }
    // Then to the right.
    let mut right = Vec::with_capacity(left.len());
    let mut rest = left.into_iter();
    let Some(mut edit) = rest.next() else { return Ok(right) };
    for mut next in rest {
        watch.check()?;
        if edit.a.is_empty() || edit.b.is_empty() {
            let gap = next.a.start.saturating_sub(edit.a.end);
            let fits = |by: &usize| {
                a.same(edit.a.start + by, edit.a.end + by) && b.same(edit.b.start + by, edit.b.end + by)
            };
            let by = (0..gap).take_while(fits).count();
            if by == gap {
                next.a.start = edit.a.start + gap;
                next.b.start = edit.b.start + gap;
                edit = next;
                continue;
            }
            edit = edit.moved(by as isize);
        }
        right.push(edit);
        edit = next;
    }
    right.push(edit);
    Ok(right)
}

/// Puts insertions and deletions where a line, a word or an indented block starts.
fn shift_to_boundaries<S: Sequence>(
    a: &S,
    b: &S,
    mut edits: Vec<Edit>,
    watch: &Watch,
) -> Result<Vec<Edit>, Cancelled> {
    let mut before: Option<Edit> = None;
    for n in 0..edits.len() {
        watch.check()?;
        let after = edits.get(n + 1).copied();
        let Some(edit) = edits.get_mut(n) else { break };
        let valid = |last: Option<Run>, next: Option<Run>, len| {
            Run::new(last.map_or(0, |run| run.end + 1), next.map_or(len, |run| run.start.saturating_sub(1)))
        };
        let in_a = valid(before.map(|edit| edit.a), after.map(|edit| edit.a), a.len());
        let in_b = valid(before.map(|edit| edit.b), after.map(|edit| edit.b), b.len());
        if edit.a.is_empty() {
            *edit = shift(*edit, a, b, in_a, in_b);
        } else if edit.b.is_empty() {
            *edit = shift(edit.swap(), b, a, in_b, in_a).swap();
        }
        before = Some(*edit);
    }
    Ok(edits)
}

/// Moves an insertion to the place with the best score within the ranges.
fn shift<S: Sequence>(edit: Edit, a: &S, b: &S, in_a: Run, in_b: Run) -> Edit {
    const FARTHEST: usize = 100;
    let mut left = 1;
    while edit.a.start >= in_a.start + left
        && edit.b.start >= in_b.start + left
        && b.same(edit.b.start - left, edit.b.end - left)
        && left < FARTHEST
    {
        left += 1;
    }
    left -= 1;
    let mut right = 0;
    while edit.a.start + right < in_a.end
        && edit.b.end + right < in_b.end
        && b.same(edit.b.start + right, edit.b.end + right)
        && right < FARTHEST
    {
        right += 1;
    }
    let mut best = (-1, 0);
    for by in -(left as isize)..=right as isize {
        let there = edit.moved(by);
        let score = a.boundary(there.a.start) + b.boundary(there.b.start) + b.boundary(there.b.end);
        if score > best.0 {
            best = (score, by);
        }
    }
    edit.moved(best.1)
}

/// Joins edits with at most two characters between them.
pub(crate) fn join_close(edits: Vec<Edit>) -> Vec<Edit> {
    let mut joined: Vec<Edit> = Vec::with_capacity(edits.len());
    for edit in edits {
        match joined.last_mut() {
            Some(last) if edit.a.start <= last.a.end + 2 || edit.b.start <= last.b.end + 2 => {
                *last = last.join(edit)
            }
            _ => joined.push(edit),
        }
    }
    joined
}

/// Extends edits to whole words when most of the word differs.
pub(crate) fn extend_to_words(
    a: &Chars,
    b: &Chars,
    edits: Vec<Edit>,
    watch: &Watch,
) -> Result<Vec<Edit>, Cancelled> {
    // What is equal, between the edits.
    let mut equal = Vec::with_capacity(edits.len() + 1);
    let mut from = (0, 0);
    for edit in &edits {
        equal.push(Edit::new((from.0, edit.a.start), (from.1, edit.b.start)));
        from = (edit.a.end, edit.b.end);
    }
    equal.push(Edit::new((from.0, a.len()), (from.1, (a.len() + from.1).saturating_sub(from.0))));

    let mut words: Vec<Edit> = Vec::new();
    let mut done = (0, 0);
    let (mut words_a, mut words_b) = (Words::of(a), Words::of(b));
    let mut next = 0;
    while let Some(&part) = equal.get(next) {
        next += 1;
        watch.check()?;
        if part.a.is_empty() {
            continue;
        }
        // The words at its start and at its end, which edits may have cut.
        for (at_a, at_b) in [(part.a.start, part.b.start), (part.a.end - 1, part.b.end.saturating_sub(1))] {
            if at_a < done.0 || at_b < done.1 {
                continue;
            }
            let (Some(word_a), Some(word_b)) = (words_a.at(at_a), words_b.at(at_b)) else { continue };
            let mut word = Edit { a: word_a, b: word_b };
            let mut unchanged = word.a.shared(part.a) + word.b.shared(part.b);
            while let Some(&following) = equal.get(next) {
                watch.check()?;
                if following.a.shared(word.a) == 0 && following.b.shared(word.b) == 0 {
                    break;
                }
                // They overlap, so there is a word at the start of the next equal part.
                let (Some(more_a), Some(more_b)) =
                    (words_a.at(following.a.start), words_b.at(following.b.start))
                else {
                    break;
                };
                unchanged += more_a.shared(following.a) + more_b.shared(following.b);
                word = word.join(Edit { a: more_a, b: more_b });
                if word.a.end < following.a.end {
                    break;
                }
                next += 1;
            }
            if unchanged * 3 < (word.a.len() + word.b.len()) * 2 {
                words.push(word);
            }
            done = (word.a.end, word.b.end);
        }
    }
    Ok(merge(edits, words))
}

/// Finds words, and remembers the last one: one word can be the whole file.
struct Words<'a> {
    chars: &'a Chars,
    last: Run,
}

impl Words<'_> {
    fn of(chars: &Chars) -> Words<'_> {
        Words { chars, last: Run::new(0, 0) }
    }

    fn at(&mut self, at: usize) -> Option<Run> {
        if !(self.last.start..self.last.end).contains(&at) {
            self.last = self.chars.word(at)?;
        }
        Some(self.last)
    }
}

fn merge(one: Vec<Edit>, other: Vec<Edit>) -> Vec<Edit> {
    let mut merged: Vec<Edit> = Vec::with_capacity(one.len());
    let (mut one, mut other) = (one.into_iter().peekable(), other.into_iter().peekable());
    loop {
        let first = match (one.peek(), other.peek()) {
            (Some(x), Some(y)) if x.a.start < y.a.start => one.next(),
            (Some(_), None) => one.next(),
            _ => other.next(),
        };
        let Some(edit) = first else { return merged };
        match merged.last_mut() {
            Some(last) if last.a.end >= edit.a.start => *last = last.join(edit),
            _ => merged.push(edit),
        }
    }
}

/// Joins neighbours for as long as `join` finds some, but not for ever.
fn join_repeatedly(
    mut edits: Vec<Edit>,
    watch: &Watch,
    join: impl Fn(&Edit, &Edit) -> bool,
) -> Result<Vec<Edit>, Cancelled> {
    for _ in 0..=10 {
        let before = edits.len();
        let mut joined: Vec<Edit> = Vec::with_capacity(before);
        for edit in edits {
            watch.check()?;
            match joined.last_mut() {
                Some(last) if join(last, &edit) => *last = last.join(edit),
                _ => joined.push(edit),
            }
        }
        edits = joined;
        if edits.len() == before {
            break;
        }
    }
    Ok(edits)
}

/// Joins edits of lines when hardly anything stands between them, like a bracket.
/// `letters` counts what is not blank in a range of lines of the first text; more than 4 is enough.
pub(crate) fn join_over_short_lines(
    edits: Vec<Edit>,
    letters: impl Fn(Run) -> usize,
    watch: &Watch,
) -> Result<Vec<Edit>, Cancelled> {
    let large = |edit: &Edit| edit.a.len() + edit.b.len() > 5;
    join_repeatedly(edits, watch, |last, edit| {
        (large(last) || large(edit)) && letters(Run::new(last.a.end, edit.a.start)) <= 4
    })
}

/// Joins edits of characters when both are large and little stands between
/// them, and takes in up to three characters that remain of a line.
pub(crate) fn join_over_short_text(
    a: &Chars,
    b: &Chars,
    edits: Vec<Edit>,
    watch: &Watch,
) -> Result<Vec<Edit>, Cancelled> {
    let edits = join_repeatedly(edits, watch, |last, edit| {
        let between = Run::new(last.a.end, edit.a.start);
        if between.len() > 500 || a.lines_in(between) > 5 {
            return false;
        }
        let text = trim(a.part(between));
        if text.len() > 20 || text.contains(&u16::from(b'\n')) || text.contains(&u16::from(b'\r')) {
            return false;
        }
        weight(a, b, last) + weight(a, b, edit) > LARGE.powf(1.5).powf(1.5) * 1.3
    })?;

    let mut whole: Vec<Edit> = Vec::with_capacity(edits.len());
    let (mut starts, mut ends) = (Remains::default(), Remains::default());
    for (n, &edit) in edits.iter().enumerate() {
        watch.check()?;
        let before =
            n.checked_sub(1).and_then(|n| edits.get(n)).map_or((0, 0), |edit| (edit.a.end, edit.b.end));
        let after = edits.get(n + 1).map_or((usize::MAX, usize::MAX), |edit| (edit.a.start, edit.b.start));
        let mut grown = edit;
        if edit.a.len() + edit.b.len() > 100 {
            let line = a.whole_lines(edit.a);
            if edit.a.start > line.start && starts.few_before(a, line.start, edit.a.start) {
                let by = edit.a.start - line.start;
                grown.a.start = line.start;
                grown.b.start = edit.b.start.saturating_sub(by);
            }
            if edit.a.end < line.end && ends.few_after(a, edit.a.end, line.end) {
                grown.a.end = line.end;
                grown.b.end = edit.b.end + (line.end - edit.a.end);
            }
        }
        // Not into the neighbours.
        grown.a = Run::new(grown.a.start.max(before.0), grown.a.end.min(after.0));
        grown.b = Run::new(grown.b.start.max(before.1), grown.b.end.min(after.1));
        match whole.last_mut() {
            Some(last) if (last.a.end, last.b.end) == (grown.a.start, grown.b.start) => {
                *last = last.join(grown)
            }
            _ => whole.push(grown),
        }
    }
    Ok(whole)
}

/// An edit does not count as larger than this in one text: two lines and 50 characters.
const LARGE: f64 = 130.0;

fn weight(a: &Chars, b: &Chars, edit: &Edit) -> f64 {
    let size = |chars: &Chars, run: Run| ((chars.lines_in(run) * 40 + run.len()) as f64).min(LARGE);
    (size(a, edit.a).powf(1.5) + size(b, edit.b).powf(1.5)).powf(1.5)
}

fn trim(text: &[u16]) -> &[u16] {
    let start = text.iter().position(|&unit| !is_blank(unit)).unwrap_or(text.len());
    let end = text.iter().rposition(|&unit| !is_blank(unit)).map_or(start, |last| last + 1);
    text.get(start..end).unwrap_or(&[])
}

/// Whether at most three characters, apart from blanks around them, stand
/// beside an edit on its line. Remembers the answer for the line, because all
/// edits may be on the same one.
#[derive(Default)]
struct Remains {
    /// The line's start or end, and the fourth place counted from its first or last character.
    line: Option<(usize, Option<usize>)>,
}

impl Remains {
    fn few_before(&mut self, chars: &Chars, start: usize, edit: usize) -> bool {
        let more = match self.line {
            Some((line, more)) if line == start => more,
            _ => {
                let letter = |from: usize| {
                    chars.rest(from).iter().position(|&unit| !is_blank(unit)).map(|at| from + at)
                };
                letter(start).and_then(|first| letter(first + 3))
            }
        };
        self.line = Some((start, more));
        more.is_none_or(|more| more >= edit)
    }

    fn few_after(&mut self, chars: &Chars, edit: usize, end: usize) -> bool {
        let more = match self.line {
            Some((line, more)) if line == end => more,
            _ => {
                let letter =
                    |to: usize| chars.part(Run::new(0, to)).iter().rposition(|&unit| !is_blank(unit));
                letter(end).and_then(|last| letter((last + 1).saturating_sub(3)))
            }
        };
        self.line = Some((end, more));
        more.is_none_or(|more| more < edit)
    }
}
