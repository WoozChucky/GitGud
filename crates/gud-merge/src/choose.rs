//! Taking lines, writing in the result, and undoing both in their order.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::{Conflict, Edit, End, Line, Merge, Side, State};

/// Why nothing was changed. The field has to stay as it is, too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The range is not in the result, or cuts a character: whoever shows the
    /// result has another text by now.
    Outside,
    /// Only the empty line of this open conflict would go. That would decide for
    /// nothing of either side, and one key too many is no decision.
    Open(usize),
}

/// What came of something that was typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Typed {
    /// What the field has to do. It is what was typed, sometimes with a line end
    /// behind it: an open conflict keeps its line for itself.
    pub edit: Edit,
    /// The open conflicts that this has solved.
    pub solved: Vec<usize>,
}

#[derive(Debug, Clone, Default)]
struct Piece {
    text: String,
    ends: Vec<End>,
}

impl Piece {
    fn of(text: &str, ends: &[End]) -> Self {
        Piece { text: text.to_owned(), ends: ends.to_vec() }
    }

    fn add(&mut self, text: &str, ends: &[End]) {
        self.text.push_str(text);
        self.ends.extend_from_slice(ends);
    }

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
    change: Change,
    /// More that is typed at the same place can still belong to it.
    is_typing: bool,
}

fn moved(range: &Range<usize>, from: usize, to: usize) -> Range<usize> {
    range.start + to - from..range.end + to - from
}

impl Conflict {
    /// Whether this line has no end when it is the last one of the file: as in the
    /// side it is from, or as in every side that has one there.
    fn has_no_end(&self, line: &str) -> bool {
        let last: Vec<&Line> =
            [&self.ours, &self.theirs].into_iter().filter_map(|side| side.last()).collect();
        let is_unended = |last: &&Line| last.end == End::None;
        let mut of: Vec<&Line> = last.iter().copied().filter(|last| last.text == line).collect();
        if of.is_empty() {
            of = last;
        }
        !of.is_empty() && of.iter().all(is_unended)
    }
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

    /// Agrees to the text that was suggested for a conflict.
    pub fn confirm(&mut self, conflict: usize) {
        let is_new = |of: &Conflict| of.state == State::Suggested { is_confirmed: false };
        if !self.conflicts.get(conflict).is_some_and(is_new) {
            return;
        }
        let (at, place, _) = self.decided(conflict);
        let after = vec![(at, place.clone(), State::Suggested { is_confirmed: true })];
        let before = vec![self.decided(conflict)];
        let (old, new) = Default::default();
        self.make(Change { at: place.start, old, new, before, after, rest: conflict + 1 }, false);
    }

    /// Takes back whatever was decided.
    pub fn reopen(&mut self, conflict: usize) -> Edit {
        self.decide_one(conflict, State::Open)
    }

    /// Takes one side for all conflicts that are open, and leaves the others.
    pub fn take_all(&mut self, side: Side) -> Edit {
        self.decide_open(
            |_| true,
            |merge, new, start, at| {
                let lines: Vec<_> =
                    (0..).zip(merge.conflicts[at].side(side)).map(|(n, _)| (side, n)).collect();
                let state = if lines.is_empty() { State::Neither } else { State::Taken { lines } };
                (merge.write(new, start, at, &state), state)
            },
        )
    }

    /// Puts these lines, without their ends, in the place of conflicts that are
    /// open. The others stay as somebody has decided them. All of it is undone
    /// together.
    pub fn suggest(&mut self, texts: &HashMap<usize, Vec<String>>) -> Edit {
        self.decide_open(
            |at| texts.contains_key(&at),
            |merge, new, start, at| {
                let lines = texts.get(&at).map(Vec::as_slice).unwrap_or_default();
                (merge.write_lines(new, start, at, lines), State::Suggested { is_confirmed: false })
            },
        )
    }

    /// Decides those of the open conflicts that are `meant`. `decide` adds the text
    /// for one and says where in it that is, as [`write`](Self::write) does.
    fn decide_open(
        &mut self,
        meant: impl Fn(usize) -> bool,
        decide: impl Fn(&Self, &mut Piece, usize, usize) -> (Range<usize>, State),
    ) -> Edit {
        let is_meant = |at: &usize| self.conflicts[*at].state == State::Open && meant(*at);
        let mut all = 0..self.conflicts.len();
        let Some(first) = all.find(is_meant) else { return Edit::default() };
        let last = all.rfind(is_meant).unwrap_or(first);
        // In one pass, with what is between them: one after the other would move
        // the rest of the file each time.
        let start = self.places[first].region.start;
        let first_line = self.line_of(start);
        let (mut from, mut line) = (start, first_line);
        let mut new = Piece::default();
        let mut copy = |new: &mut Piece, range: Range<usize>, copies: bool| {
            let text = &self.text[range];
            let count = text.matches('\n').count();
            if copies {
                new.add(text, &self.ends[line..line + count]);
            }
            line += count;
        };
        let mut after = Vec::new();
        for at in first..=last {
            let region = self.places[at].region.clone();
            copy(&mut new, from..region.start, true);
            let is_meant = is_meant(&at);
            copy(&mut new, region.clone(), !is_meant);
            from = region.end;
            let (own, state) = if is_meant {
                decide(self, &mut new, start, at)
            } else {
                (new.text.len() - region.len()..new.text.len(), self.conflicts[at].state.clone())
            };
            after.push((at, start + own.start..start + own.end, state));
        }
        let old = Piece::of(&self.text[start..from], &self.ends[first_line..line]);
        let before = (first..=last).map(|at| self.decided(at)).collect();
        self.make(Change { at: start, old, new, before, after, rest: last + 1 }, false)
    }

    /// Somebody writes `with` in the place of `range`, in bytes of the result.
    /// What is in the place of a conflict belongs to it, and what is beside it
    /// does not. To write in an open one solves it, unless it is only blanks. To
    /// delete it together with other text does too, and means nothing of either
    /// side.
    pub fn typed(&mut self, range: Range<usize>, with: &str) -> Result<Typed, Refused> {
        let old = self.text.get(range.clone()).ok_or(Refused::Outside)?;
        if old.is_empty() && with.is_empty() {
            return Ok(Typed::default());
        }
        let (range_is_empty, end) = (range.is_empty(), range.end);
        // The line before an open conflict loses its end: it gets it back.
        let is_open = |at: &usize| self.conflicts[*at].state == State::Open;
        let joined = (0..self.places.len())
            .find(|at| self.places[*at].region.start == end && is_open(at))
            .filter(|&at| !range_is_empty && self.is_touched(at, &range, with));
        let with = if joined.is_some() { format!("{with}\n") } else { with.to_owned() };
        if let Some(at) = joined.filter(|_| with == old && old.trim().is_empty()) {
            return Err(Refused::Open(at));
        }
        let first = self.line_of(range.start);
        let old = Piece::of(old, &self.ends[first..first + old.matches('\n').count()]);
        // Somebody may have pasted a `\r` along.
        let ends = with.match_indices('\n').map(|(at, _)| match with[..at].ends_with('\r') {
            true => End::Lf,
            false => self.usual,
        });
        let new = Piece { ends: ends.collect(), text: with };

        let (span, after) = self.after_typing(&range, &new.text);
        let before: Vec<Decided> = span.clone().map(|at| self.decided(at)).collect();
        let is_solved = |((_, _, was), (at, _, is)): (&Decided, &Decided)| {
            (*was == State::Open && *is != State::Open).then_some(*at)
        };
        let solved: Vec<usize> = before.iter().zip(&after).filter_map(is_solved).collect();
        if let Some(at) = solved.first().filter(|_| [&old, &new].iter().all(|of| of.text.trim().is_empty())) {
            return Err(Refused::Open(*at));
        }
        let change = Change { at: range.start, old, new, before, after, rest: span.end };
        Ok(Typed { edit: self.make(change, true), solved })
    }

    /// The conflicts that have to do with something that is typed, and what
    /// becomes of them. All before those stay where they are, and all behind only
    /// move.
    fn after_typing(&self, range: &Range<usize>, with: &str) -> (Range<usize>, Vec<Decided>) {
        let all = 0..self.places.len();
        let region = |at: usize| &self.places[at].region;
        let mut touched = all.clone().filter(|&at| self.is_touched(at, range, with));
        let Some(mut first) = touched.next() else {
            let is_behind = |at: &usize| {
                let start = region(*at).start;
                start > range.end || (start == range.end && !range.is_empty())
            };
            let rest = all.clone().find(is_behind).unwrap_or(all.end);
            return (rest..rest, Vec::new());
        };
        let last = touched.next_back().unwrap_or(first);
        let owner = (first..=last).find(|&at| !region(at).is_empty() && self.is_touched(at, range, with));
        // Decided ones without any text, right before one that starts where the
        // change ends, have to go along: behind it, or before the text that is in
        // the next one now.
        let is_beside = |at: usize| region(at).is_empty() && region(at).start == range.end;
        while !range.is_empty() && first > 0 && region(first).start == range.end && is_beside(first - 1) {
            first -= 1;
        }
        let end = range.start + with.len();
        let mut next = end;
        let mut after: Vec<Decided> = Vec::new();
        for at in (first..=last).rev() {
            let state = &self.conflicts[at].state;
            if !self.is_touched(at, range, with) {
                after.push((at, next..next, state.clone()));
                continue;
            }
            // What is left of it behind the change.
            let tail = region(at).end.max(range.end) - range.end;
            let new = match owner {
                Some(owner) if at == owner => region(at).start.min(range.start)..end + tail,
                Some(owner) if at < owner => range.start..range.start,
                _ => end..end + tail,
            };
            let state = match state {
                State::Neither if region(at).is_empty() && new.is_empty() => State::Neither,
                _ if new.is_empty() && with.trim().is_empty() => State::Neither,
                State::Open if !new.is_empty() && self.is_blank(&new, range, with) => State::Open,
                _ => State::Typed,
            };
            next = new.start;
            after.push((at, new, state));
        }
        after.reverse();
        (first..last + 1, after)
    }

    /// Takes back the last thing that was chosen or typed.
    pub fn undo(&mut self) -> Option<Edit> {
        let done = self.done.pop()?;
        let edit = self.apply(&done.change, false);
        self.undone.push(done);
        Some(edit)
    }

    pub fn redo(&mut self) -> Option<Edit> {
        let mut done = self.undone.pop()?;
        done.is_typing = false;
        let edit = self.apply(&done.change, true);
        self.done.push(done);
        Some(edit)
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
        let region = self.places[conflict].region.clone();
        let first = self.line_of(region.start);
        let text = &self.text[region.clone()];
        let old = Piece::of(text, &self.ends[first..first + text.matches('\n').count()]);
        let mut new = Piece::default();
        let own = self.write(&mut new, region.start, conflict, &state);
        let after = vec![(conflict, region.start + own.start..region.start + own.end, state)];
        let before = vec![self.decided(conflict)];
        self.make(Change { at: region.start, old, new, before, after, rest: conflict + 1 }, false)
    }

    /// Adds the text of a decision, and says where in `new` it is. `new` starts at
    /// `start` in the result.
    fn write(&self, new: &mut Piece, start: usize, conflict: usize, state: &State) -> Range<usize> {
        let from = self.start_line(new, start);
        match state {
            State::Open => new.add_line("", self.usual),
            State::Taken { lines } => {
                let is_at_the_end = self.places[conflict].region.end == self.text.len();
                for (n, (side, line)) in lines.iter().enumerate() {
                    let line = &self.conflicts[conflict].side(*side)[*line as usize];
                    let is_last = n + 1 == lines.len() && is_at_the_end;
                    let end = if line.end == End::None && !is_last { self.usual } else { line.end };
                    new.add_line(&line.text, end);
                }
            }
            State::Neither | State::Typed | State::Suggested { .. } => {}
        }
        from..new.text.len()
    }

    /// The same for lines that are of neither side, or not known to be. One that a
    /// side has too ends as it does there.
    fn write_lines(&self, new: &mut Piece, start: usize, conflict: usize, lines: &[String]) -> Range<usize> {
        let from = self.start_line(new, start);
        let of = &self.conflicts[conflict];
        let mut ends = HashMap::new();
        for line in of.ours.iter().chain(&of.theirs).filter(|line| line.end != End::None) {
            ends.entry(line.text.as_str()).or_insert(line.end);
        }
        let first = of.ours.iter().chain(&of.theirs).map(|line| line.end).find(|end| *end != End::None);
        let usual = first.unwrap_or(self.usual);
        let is_at_the_end = self.places[conflict].region.end == self.text.len();
        for (n, line) in lines.iter().enumerate() {
            let is_last = n + 1 == lines.len() && is_at_the_end;
            let end = match is_last && of.has_no_end(line) {
                true => End::None,
                false => ends.get(line.as_str()).copied().unwrap_or(usual),
            };
            new.add_line(line, end);
        }
        from..new.text.len()
    }

    /// Where the next line begins, which somebody may have joined with the one
    /// before.
    fn start_line(&self, new: &mut Piece, start: usize) -> usize {
        let head = if new.text.is_empty() { &self.text[..start] } else { &new.text };
        if !head.is_empty() && !head.ends_with('\n') {
            new.add_line("", self.usual);
        }
        new.text.len()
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

    fn make(&mut self, change: Change, is_typing: bool) -> Edit {
        let edit = self.apply(&change, true);
        self.undone.clear();
        let last = self.done.last_mut().filter(|last| last.is_typing && is_typing);
        if !last.is_some_and(|last| last.change.goes_on_with(&change)) {
            self.done.push(Done { change, is_typing });
        }
        edit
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
