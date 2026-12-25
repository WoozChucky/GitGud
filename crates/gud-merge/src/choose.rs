//! Taking lines, writing in the result, and undoing both in their order.

use std::collections::HashSet;
use std::ops::Range;

use crate::{Conflict, Edit, End, Merge, Side, State};

/// The range is not in the result, or cuts a character: whoever shows the
/// result has another text by now. Nothing was changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outside;

#[derive(Debug, Clone, Default)]
struct Piece {
    text: String,
    ends: Vec<End>,
}

impl Piece {
    fn add_line(&mut self, text: &str, end: End) {
        self.text.push_str(text);
        if end != End::None {
            self.text.push('\n');
            self.ends.push(end);
        }
    }
}

/// A conflict, where it is and what was decided.
type Decided = (usize, Range<usize>, State);

/// One piece of the result in the place of another.
#[derive(Debug, Clone)]
struct Change {
    at: usize,
    old: Piece,
    new: Piece,
    /// The conflicts it is about.
    before: Vec<Decided>,
    after: Vec<Decided>,
    /// From this conflict on, all only move.
    rest: usize,
}

/// What is undone together.
#[derive(Debug, Clone)]
pub(crate) struct Done {
    changes: Vec<Change>,
    /// More that is typed at the same place can still belong to it.
    is_typing: bool,
}

fn moved(range: &Range<usize>, from: usize, to: usize) -> Range<usize> {
    range.start + to - from..range.end + to - from
}

impl Merge {
    /// Takes these lines of one side, or no longer. They come behind what was
    /// taken before; a whole side keeps the order of its own lines. When nothing
    /// is taken any more, the conflict is open again. Taking a side that is empty
    /// decides for nothing.
    ///
    /// What somebody wrote in the place of the conflict is replaced, and comes
    /// back with [`undo`](Self::undo).
    pub fn tick(&mut self, conflict: usize, side: Side, lines: Range<u32>, on: bool) -> Edit {
        let Some(of) = self.conflicts.get(conflict) else { return Edit::default() };
        let count = u32::try_from(of.side(side).len()).unwrap_or(u32::MAX);
        let lines = lines.start.min(count)..lines.end.min(count);
        if lines.is_empty() && count > 0 {
            return Edit::default();
        }
        let before = match &of.state {
            State::Taken { lines } => lines.clone(),
            _ => Vec::new(),
        };
        let chosen = |(of, line): &(Side, u32)| *of == side && lines.contains(line);
        let mut taken: Vec<_> = before.clone();
        if !on {
            taken.retain(|line| !chosen(line));
        } else if lines == (0..count) {
            let at = taken.iter().take_while(|(of, _)| *of != side).count();
            taken.retain(|line| !chosen(line));
            taken.splice(at..at, lines.map(|line| (side, line)));
        } else {
            let there: HashSet<_> = before.iter().copied().collect();
            taken.extend(lines.map(|line| (side, line)).filter(|line| !there.contains(line)));
        }
        let state = match (taken.is_empty(), on) {
            (false, _) => State::Taken { lines: taken },
            (true, true) => State::Neither,
            // There was nothing to take away, or it was the last one.
            (true, false) if before.is_empty() => return Edit::default(),
            (true, false) => State::Open,
        };
        self.decide_one(conflict, state)
    }

    /// Decides for nothing of either side.
    pub fn take_neither(&mut self, conflict: usize) -> Edit {
        self.decide_one(conflict, State::Neither)
    }

    /// Changes which side comes first, where something of both is taken.
    pub fn swap(&mut self, conflict: usize) -> Option<Edit> {
        let State::Taken { lines } = &self.conflicts.get(conflict)?.state else { return None };
        let first = lines.first()?.0;
        let (first, second): (Vec<_>, Vec<_>) = lines.iter().partition(|(side, _)| *side == first);
        if second.is_empty() {
            return None;
        }
        let lines = second.into_iter().chain(first).collect();
        Some(self.decide_one(conflict, State::Taken { lines }))
    }

    /// Takes back whatever was decided.
    pub fn reopen(&mut self, conflict: usize) -> Edit {
        self.decide_one(conflict, State::Open)
    }

    /// Takes one side for all conflicts that are open, and leaves the others.
    /// The edits follow each other: each one is about the text after the last.
    pub fn take_all(&mut self, side: Side) -> Vec<Edit> {
        let (mut changes, mut edits) = (Vec::new(), Vec::new());
        for at in 0..self.conflicts.len() {
            let Conflict { state, .. } = &self.conflicts[at];
            if *state != State::Open {
                continue;
            }
            let lines: Vec<_> = (0..).zip(self.conflicts[at].side(side)).map(|(n, _)| (side, n)).collect();
            let state = if lines.is_empty() { State::Neither } else { State::Taken { lines } };
            let change = self.decision(at, state);
            edits.push(self.apply(&change, true));
            changes.push(change);
        }
        self.note(changes, false);
        edits
    }

    /// Somebody wrote `with` in the place of `range`, in bytes of the result.
    /// What is in the place of a conflict belongs to it, and what is beside it
    /// does not. The answer is the open conflicts that are solved by this. Only
    /// blanks do not solve one; taking away its line does, and means nothing of
    /// either side.
    pub fn typed(&mut self, range: Range<usize>, with: &str) -> Result<Vec<usize>, Outside> {
        let old = self.text.get(range.clone()).ok_or(Outside)?;
        if old.is_empty() && with.is_empty() {
            return Ok(Vec::new());
        }
        let first = self.line_of(range.start);
        let old =
            Piece { ends: self.ends[first..first + old.matches('\n').count()].to_vec(), text: old.into() };
        // Somebody may have pasted a `\r` along.
        let ends = with.match_indices('\n').map(|(at, _)| match with[..at].ends_with('\r') {
            true => End::Lf,
            false => self.usual,
        });
        let new = Piece { ends: ends.collect(), text: with.to_owned() };

        let touched: Vec<usize> =
            (0..self.places.len()).filter(|&at| self.is_touched(at, &range, with)).collect();
        let is_behind = |at: &usize| {
            let start = self.places[*at].region.start;
            start > range.end || (start == range.end && !range.is_empty())
        };
        let rest = match touched.last() {
            Some(last) => last + 1,
            None => (0..self.places.len()).find(is_behind).unwrap_or(self.places.len()),
        };
        let owner = touched.iter().copied().find(|&at| !self.places[at].region.is_empty());
        let end = range.start + with.len();
        let after = |&at: &usize| {
            let (region, state) = (&self.places[at].region, &self.conflicts[at].state);
            // What is left of it behind the change.
            let tail = region.end.max(range.end) - range.end;
            if *state == State::Open && region.start == range.end && !range.is_empty() {
                // Its line went up into the one before, which needs the end.
                return (at, end + tail..end + tail, State::Neither);
            }
            let new = match owner {
                Some(owner) if at == owner => region.start.min(range.start)..end + tail,
                Some(owner) if at < owner => range.start..range.start,
                _ => end..end + tail,
            };
            let state = match state {
                State::Neither if region.is_empty() && new.is_empty() => State::Neither,
                _ if new.is_empty() && with.trim().is_empty() => State::Neither,
                State::Open if !new.is_empty() && self.is_blank(&new, &range, with) => State::Open,
                _ => State::Typed,
            };
            (at, new, state)
        };
        let after: Vec<Decided> = touched.iter().map(after).collect();
        let before: Vec<Decided> = touched.iter().map(|&at| self.decided(at)).collect();
        let is_solved = |((_, _, was), (at, _, is)): (&Decided, &Decided)| {
            (*was == State::Open && *is != State::Open).then_some(*at)
        };
        let solved = before.iter().zip(&after).filter_map(is_solved).collect();
        let change = Change { at: range.start, old, new, before, after, rest };
        self.apply(&change, true);
        self.note(vec![change], true);
        Ok(solved)
    }

    /// Takes back the last thing that was chosen or typed. The edits follow each
    /// other.
    pub fn undo(&mut self) -> Option<Vec<Edit>> {
        let done = self.done.pop()?;
        let edits = done.changes.iter().rev().map(|change| self.apply(change, false)).collect();
        self.undone.push(done);
        Some(edits)
    }

    pub fn redo(&mut self) -> Option<Vec<Edit>> {
        let mut done = self.undone.pop()?;
        done.is_typing = false;
        let edits = done.changes.iter().map(|change| self.apply(change, true)).collect();
        self.done.push(done);
        Some(edits)
    }

    /// Whether the change is about this conflict.
    fn is_touched(&self, at: usize, range: &Range<usize>, with: &str) -> bool {
        let region = &self.places[at].region;
        if range.start < region.end && range.end > region.start {
            return true;
        }
        if region.is_empty() {
            return false;
        }
        if range.is_empty() {
            // In front of its first line, or behind a last one without an end.
            let is_unended = !self.text[..region.end].ends_with('\n');
            return range.start == region.start || (range.start == region.end && is_unended);
        }
        // Its first line went up into the one before, which has lost its end.
        let head = if with.is_empty() { &self.text[..range.start] } else { with };
        range.end == region.start && !head.is_empty() && !head.ends_with('\n')
    }

    /// Whether only blanks would be in this place, `with` being where `range` was.
    fn is_blank(&self, region: &Range<usize>, range: &Range<usize>, with: &str) -> bool {
        let head = self.text.get(region.start..range.start).unwrap_or_default();
        let tail = region.end.saturating_sub(range.start + with.len());
        let tail = self.text.get(range.end..range.end + tail).unwrap_or_default();
        [head, with, tail].iter().all(|text| text.trim().is_empty())
    }

    fn decided(&self, at: usize) -> Decided {
        (at, self.places[at].region.clone(), self.conflicts[at].state.clone())
    }

    fn decide_one(&mut self, conflict: usize, state: State) -> Edit {
        if self.conflicts.get(conflict).is_none_or(|conflict| conflict.state == state) {
            return Edit::default();
        }
        let change = self.decision(conflict, state);
        let edit = self.apply(&change, true);
        self.note(vec![change], false);
        edit
    }

    fn decision(&self, conflict: usize, state: State) -> Change {
        let region = self.places[conflict].region.clone();
        let mut new = Piece::default();
        let head = &self.text[..region.start];
        if !head.is_empty() && !head.ends_with('\n') {
            new.add_line("", self.usual); // somebody has joined it with the line before
        }
        let start = region.start + new.text.len();
        match &state {
            State::Open => new.add_line("", self.usual),
            State::Taken { lines } => {
                for (n, (side, line)) in lines.iter().enumerate() {
                    let line = &self.conflicts[conflict].side(*side)[*line as usize];
                    let is_last = n + 1 == lines.len() && region.end == self.text.len();
                    let end = if line.end == End::None && !is_last { self.usual } else { line.end };
                    new.add_line(&line.text, end);
                }
            }
            State::Neither | State::Typed => {}
        }
        let first = self.line_of(region.start);
        let text = self.text[region.clone()].to_owned();
        let ends = self.ends[first..first + text.matches('\n').count()].to_vec();
        let after = (conflict, start..region.start + new.text.len(), state);
        Change {
            at: region.start,
            old: Piece { text, ends },
            new,
            before: vec![self.decided(conflict)],
            after: vec![after],
            rest: conflict + 1,
        }
    }

    /// The number of the line that `at` is in, from 0.
    fn line_of(&self, at: usize) -> usize {
        // Counted in bytes, so that many are compared at once: this runs for
        // every key, and the file may be long.
        let count = |part: &[u8]| part.iter().map(|byte| u8::from(*byte == b'\n')).sum::<u8>();
        self.text.as_bytes()[..at].chunks(255).map(|part| usize::from(count(part))).sum()
    }

    fn apply(&mut self, change: &Change, forward: bool) -> Edit {
        let (old, new, decided) = match forward {
            true => (&change.old, &change.new, &change.after),
            false => (&change.new, &change.old, &change.before),
        };
        let first = self.line_of(change.at);
        self.ends.splice(first..first + old.ends.len(), new.ends.iter().copied());
        let range = change.at..change.at + old.text.len();
        self.text.replace_range(range.clone(), &new.text);
        for place in &mut self.places[change.rest..] {
            place.region = moved(&place.region, old.text.len(), new.text.len());
        }
        for (at, region, state) in decided {
            self.places[*at].region = region.clone();
            self.conflicts[*at].state = state.clone();
        }
        Edit { range, text: new.text.clone() }
    }

    fn note(&mut self, changes: Vec<Change>, is_typing: bool) {
        if changes.is_empty() {
            return;
        }
        self.undone.clear();
        if let Some(last) = self.done.last_mut().filter(|last| last.is_typing && is_typing) {
            if let ([last], [change]) = (&mut last.changes[..], &changes[..]) {
                if last.goes_on_with(change) {
                    return;
                }
            }
        }
        self.done.push(Done { changes, is_typing });
    }
}

impl Change {
    /// Takes the next letter along that was typed or deleted in a word.
    fn goes_on_with(&mut self, next: &Change) -> bool {
        let same = |of: &Self| (of.rest, of.after.iter().map(|decided| decided.0).collect::<Vec<_>>());
        let is_line = |piece: &Piece| !piece.ends.is_empty();
        if same(self) != same(next) || [&self.old, &self.new, &next.old, &next.new].into_iter().any(is_line) {
            return false;
        }
        let is_typed = next.old.text.is_empty() && next.at == self.at + self.new.text.len();
        let is_next_word =
            self.new.text.ends_with(char::is_whitespace) && !next.new.text.starts_with(char::is_whitespace);
        if is_typed && !self.new.text.is_empty() && !is_next_word {
            self.new.text.push_str(&next.new.text);
        } else if next.new.text.is_empty()
            && self.new.text.is_empty()
            && next.at + next.old.text.len() == self.at
        {
            self.at = next.at;
            self.old.text.insert_str(0, &next.old.text);
        } else {
            return false;
        }
        self.after = next.after.clone();
        true
    }
}
