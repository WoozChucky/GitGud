//! Finds patterns by trying one way after the other, as JavaScript does, but
//! not without limit: what failed at a place is not tried there again, the
//! work is counted, and it can be cancelled.
use crate::pattern::{folded, is_line_end, BadPattern, Node, Pattern, Place, Set, FOREVER};
use std::{
    collections::HashMap,
    ops::Range,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};

/// How much a search may do before it is given up.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// One is about a character looked at.
    pub steps: u64,
    /// Ways not tried yet. Each takes 16 bytes.
    pub waiting: usize,
    /// Bits of memory for what failed.
    pub failed: usize,
    pub instructions: usize,
    /// Steps after which it is worth to note what failed.
    pub patience: u64,
}

impl Limits {
    pub const USUAL: Limits =
        Limits { steps: 300_000_000, waiting: 4 << 20, failed: 1 << 29, instructions: 50_000, patience: 200 };
}

#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    Cancelled,
    TooCostly,
}

/// The work of a whole search.
pub struct Work<'a> {
    pub done: u64,
    pub limits: Limits,
    pub cancel: &'a AtomicBool,
}

impl Work<'_> {
    pub fn add(&mut self, steps: u64) -> Result<(), Stop> {
        let before = self.done >> 16;
        self.done += steps;
        if self.done > self.limits.steps {
            return Err(Stop::TooCostly);
        }
        if self.done >> 16 != before && self.cancel.load(Ordering::Relaxed) {
            return Err(Stop::Cancelled);
        }
        Ok(())
    }
}

#[derive(Debug)]
enum Do {
    /// `back` reads the character before, which look-behind does.
    Char {
        set: Rc<Set>,
        back: bool,
    },
    /// As many characters as there are, or as few as possible.
    Chars {
        set: Rc<Set>,
        back: bool,
        greedy: bool,
        state: State,
    },
    /// Goes on at `first`, and later at `second`.
    Split {
        first: u32,
        second: u32,
        state: State,
    },
    Jump(u32),
    /// Remembers where it is.
    Save(u32),
    /// Fails when it is still where it was saved.
    Moved(u32),
    /// Forgets what groups found.
    Forget(Range<u32>),
    /// The end of a group.
    Found {
        group: u32,
        back: bool,
    },
    Again {
        groups: Rc<[u32]>,
        fold: bool,
        back: bool,
    },
    At(Place),
    Look {
        negative: bool,
        end: u32,
    },
    Fail,
    Done,
}

/// Something that can go on in more than one way.
#[derive(Clone, Copy, Debug)]
struct State {
    /// Its first number. It has one more for each round it is in, see `Search::reached`.
    number: u32,
    /// The innermost round it is in that has to move, by the place that remembers its start.
    round: u32,
}

/// Three places for each group: where it was entered, and what it found.
fn entered(group: u32) -> u32 {
    group * 3
}

pub struct Matcher {
    program: Vec<Do>,
    /// For each place that is remembered the round around it, or `NOWHERE`. Only
    /// the places where rounds start have one.
    places: Vec<u32>,
    /// How many numbers the states have.
    states: usize,
    /// The first bytes a match can start with; `None` when it can be empty.
    first: Option<Box<[bool; 256]>>,
    refers: bool,
}

struct Compiler {
    program: Vec<Do>,
    places: Vec<u32>,
    states: u32,
    /// The innermost round that has to move, and how many there are around it.
    round: (u32, u32),
    limit: usize,
    refers: bool,
    /// Bytes of the longest text to search.
    longest: u32,
}

/// The fewest characters it can match.
fn width(node: &Node) -> u32 {
    match node {
        Node::Char(_) => 1,
        Node::All(nodes) => nodes.iter().map(width).fold(0, u32::saturating_add),
        Node::Any(nodes) => nodes.iter().map(width).min().unwrap_or(0),
        Node::Group(_, node) => width(node),
        Node::Repeat { node, least, .. } => width(node).saturating_mul(*least),
        Node::Empty | Node::Look { .. } | Node::At(_) | Node::Again { .. } => 0,
    }
}

impl Compiler {
    fn at(&self) -> u32 {
        self.program.len() as u32
    }

    fn put(&mut self, instruction: Do) -> Result<usize, BadPattern> {
        if self.program.len() >= self.limit {
            return Err(BadPattern::TooCostly);
        }
        self.program.push(instruction);
        Ok(self.program.len() - 1)
    }

    fn state(&mut self) -> State {
        let state = State { number: self.states, round: self.round.0 };
        self.states = self.states.saturating_add(1 + self.round.1);
        state
    }

    /// Goes on with what follows, and later at a place that is set by `patch`, or the other way round.
    fn split(&mut self, greedy: bool) -> Result<(usize, bool), BadPattern> {
        let (next, state) = (self.at() + 1, self.state());
        Ok((self.put(Do::Split { first: next, second: next, state })?, greedy))
    }

    fn patch(&mut self, (split, greedy): (usize, bool)) {
        let to = self.at();
        match self.program.get_mut(split) {
            Some(Do::Split { second, .. }) if greedy => *second = to,
            Some(Do::Split { first, .. }) => *first = to,
            Some(Do::Jump(at)) => *at = to,
            Some(Do::Look { end, .. }) => *end = to,
            _ => {}
        }
    }

    fn add(&mut self, node: &Node, back: bool) -> Result<(), BadPattern> {
        match node {
            Node::Empty => {}
            Node::Char(set) => {
                self.put(Do::Char { set: set.clone(), back })?;
            }
            Node::All(nodes) if back => nodes.iter().rev().try_for_each(|node| self.add(node, back))?,
            Node::All(nodes) => nodes.iter().try_for_each(|node| self.add(node, back))?,
            Node::Any(nodes) => {
                let mut ends = Vec::new();
                for (n, node) in nodes.iter().enumerate() {
                    if n + 1 == nodes.len() {
                        self.add(node, back)?;
                    } else {
                        let split = self.split(true)?;
                        self.add(node, back)?;
                        ends.push((self.put(Do::Jump(0))?, true));
                        self.patch(split);
                    }
                }
                ends.into_iter().for_each(|end| self.patch(end));
            }
            Node::Group(group, node) if self.refers => {
                self.put(Do::Save(entered(*group)))?;
                self.add(node, back)?;
                self.put(Do::Found { group: *group, back })?;
            }
            Node::Group(_, node) => self.add(node, back)?,
            Node::Look { ahead, negative, node } => {
                let look = self.put(Do::Look { negative: *negative, end: 0 })?;
                // What is around it does not matter within: it ends before a round does.
                let around = std::mem::replace(&mut self.round, (NOWHERE, 0));
                self.add(node, !ahead)?;
                self.round = around;
                self.put(Do::Done)?;
                self.patch((look, true));
            }
            Node::At(place) => {
                self.put(Do::At(place.clone()))?;
            }
            Node::Again { groups, fold, .. } => {
                self.put(Do::Again { groups: groups.clone(), fold: *fold, back })?;
            }
            Node::Repeat { node, least, most, greedy, inside } => {
                self.repeat(node, (*least, *most), *greedy, inside, back)?
            }
        }
        Ok(())
    }

    fn repeat(
        &mut self,
        node: &Node,
        (least, most): (u32, u32),
        greedy: bool,
        inside: &Range<u32>,
        back: bool,
    ) -> Result<(), BadPattern> {
        let width = width(node);
        // A text cannot contain it more often than this.
        let fits = self.longest.checked_div(width).unwrap_or(FOREVER);
        if least > fits {
            self.put(Do::Fail)?;
            return Ok(());
        }
        for _ in 0..least {
            let before = self.program.len();
            self.round(node, inside, back)?;
            if self.program.len() == before {
                return Ok(());
            }
        }
        if most >= fits {
            if let Node::Char(set) = node {
                let state = self.state();
                self.put(Do::Chars { set: set.clone(), back, greedy, state })?;
                return Ok(());
            }
            let start = self.at();
            let split = self.split(greedy)?;
            self.moving_round(node, inside, back, width == 0)?;
            self.put(Do::Jump(start))?;
            self.patch(split);
            return Ok(());
        }
        let mut ends = Vec::new();
        for _ in least..most {
            ends.push(self.split(greedy)?);
            self.moving_round(node, inside, back, width == 0)?;
        }
        ends.into_iter().for_each(|end| self.patch(end));
        Ok(())
    }

    fn round(&mut self, node: &Node, inside: &Range<u32>, back: bool) -> Result<(), BadPattern> {
        if self.refers && !inside.is_empty() {
            self.put(Do::Forget(inside.clone()))?;
        }
        self.add(node, back)
    }

    /// Rounds that are not required have to find something.
    fn moving_round(
        &mut self,
        node: &Node,
        inside: &Range<u32>,
        back: bool,
        can_be_empty: bool,
    ) -> Result<(), BadPattern> {
        if !can_be_empty {
            return self.round(node, inside, back);
        }
        let around = self.round;
        let place = self.places.len() as u32;
        self.places.push(around.0);
        self.put(Do::Save(place))?;
        self.round = (place, around.1 + 1);
        self.round(node, inside, back)?;
        self.round = around;
        self.put(Do::Moved(place))?;
        Ok(())
    }
}

impl Matcher {
    /// For texts of up to `longest` bytes.
    pub fn new(pattern: &Pattern, longest: usize, limits: &Limits) -> Result<Matcher, BadPattern> {
        let longest = longest.min(u32::MAX as usize - 1) as u32;
        let refers = pattern.refers;
        let places = if refers { entered(pattern.groups + 1) } else { 0 };
        let mut compiler = Compiler {
            program: vec![],
            places: vec![NOWHERE; places as usize],
            states: 0,
            round: (NOWHERE, 0),
            limit: limits.instructions,
            refers,
            longest,
        };
        compiler.add(&pattern.node, false)?;
        compiler.put(Do::Done)?;
        let Compiler { program, places, states, .. } = compiler;
        let first = first_bytes(&program);
        Ok(Matcher { program, places, states: states as usize, first, refers })
    }
}

fn first_bytes(program: &[Do]) -> Option<Box<[bool; 256]>> {
    let mut bytes = Box::new([false; 256]);
    let mut seen = vec![false; program.len()];
    let mut next = vec![0];
    while let Some(at) = next.pop() {
        match seen.get_mut(at as usize) {
            Some(seen) if !*seen => *seen = true,
            _ => continue,
        }
        match program.get(at as usize)? {
            Do::Char { set, .. } | Do::Chars { set, .. } => {
                for (byte, can) in (0..=u8::MAX).zip(bytes.iter_mut()) {
                    *can |= if byte.is_ascii() { set.has_ascii(byte) } else { !set.is_only_ascii() };
                }
                if matches!(program.get(at as usize), Some(Do::Chars { .. })) {
                    next.push(at + 1);
                }
            }
            Do::Split { first, second, .. } => next.extend([*first, *second]),
            Do::Jump(to) | Do::Look { end: to, .. } => next.push(*to),
            Do::Save(_) | Do::Moved(_) | Do::Forget(_) | Do::Found { .. } | Do::At(_) => next.push(at + 1),
            Do::Fail => {}
            Do::Again { .. } | Do::Done => return None,
        }
    }
    Some(bytes)
}

/// What to do when one way fails.
#[derive(Clone, Copy)]
enum Other {
    Way {
        at: u32,
        place: u32,
    },
    /// `Chars` can give back one after the other from `from`, down to `to`.
    Less {
        at: u32,
        from: u32,
        to: u32,
    },
    /// `Chars` can take one more.
    More {
        at: u32,
        place: u32,
    },
    Restore {
        index: u32,
        place: u32,
    },
}

const NOWHERE: u32 = u32::MAX;

/// The search through one text.
pub struct Search<'a, 'w, 'c> {
    matcher: &'a Matcher,
    text: &'a str,
    work: &'w mut Work<'c>,
    places: Vec<u32>,
    others: Vec<Other>,
    /// A bit for each number of a state at each place: whether it was tried and failed.
    /// Kept only after a while, and not when a group is referred to, because then
    /// it matters how a state was reached.
    failed: Vec<u64>,
    /// `Work::done` when `failed` was empty.
    since: u64,
    /// How many look-arounds this is in, and what was noted as failed within.
    looks: u32,
    noted: Vec<usize>,
    cases: HashMap<char, char>,
}

impl<'a, 'w, 'c> Search<'a, 'w, 'c> {
    /// The text can have up to `u32::MAX - 1` bytes.
    pub fn new(matcher: &'a Matcher, text: &'a str, work: &'w mut Work<'c>) -> Self {
        let places = vec![NOWHERE; matcher.places.len()];
        let since = work.done;
        Search {
            matcher,
            text,
            work,
            places,
            others: vec![],
            failed: vec![],
            since,
            looks: 0,
            noted: vec![],
            cases: HashMap::new(),
        }
    }

    /// The first match from there on, in bytes.
    pub fn next(&mut self, from: usize) -> Result<Option<Range<usize>>, Stop> {
        let bytes = self.text.as_bytes();
        let mut start = from;
        loop {
            if let Some(first) = &self.matcher.first {
                let rest = bytes.get(start..).unwrap_or(&[]);
                let skip = rest.iter().position(|&byte| first.get(byte as usize) == Some(&true));
                self.work.add(skip.unwrap_or(rest.len()) as u64 / 8)?;
                let Some(skip) = skip else { return Ok(None) };
                start += skip;
            }
            // The first byte of a character is never one within, but those after 0x7f look alike.
            if self.text.is_char_boundary(start) {
                self.places.fill(NOWHERE);
                self.work.add(self.places.len() as u64 / 8)?;
                if let Some(end) = self.run(0, start as u32)? {
                    self.others.clear();
                    self.failed.clear();
                    self.since = self.work.done;
                    return Ok(Some(start..end as usize));
                }
            }
            start += 1;
            if start > bytes.len() {
                return Ok(None);
            }
        }
    }

    /// The place after a character of the set, or before it.
    fn step(&self, set: &Set, place: u32, back: bool) -> Option<u32> {
        let next = if back { place.checked_sub(1)? } else { place };
        let byte = *self.text.as_bytes().get(next as usize)?;
        if byte.is_ascii() {
            return set.has_ascii(byte).then_some(if back { next } else { next + 1 });
        }
        let (before, after) = self.text.split_at_checked(place as usize)?;
        let char = if back { before.chars().next_back() } else { after.chars().next() }?;
        let len = char.len_utf8() as u32;
        set.has(char).then_some(if back { place - len } else { place + len })
    }

    fn push(&mut self, other: Other) -> Result<(), Stop> {
        if self.others.len() >= self.work.limits.waiting {
            return Err(Stop::TooCostly);
        }
        self.others.push(other);
        Ok(())
    }

    fn set_place(&mut self, index: u32, to: u32) -> Result<(), Stop> {
        let Some(place) = self.places.get_mut(index as usize) else { return Ok(()) };
        let before = std::mem::replace(place, to);
        if before != to {
            self.push(Other::Restore { index, place: before })?;
        }
        Ok(())
    }

    fn place(&self, index: u32) -> u32 {
        self.places.get(index as usize).copied().unwrap_or(NOWHERE)
    }

    /// Notes that a state was reached, and says whether it was before.
    ///
    /// The place alone does not say what happens next. A round that has not moved
    /// since it started may not end yet, and one that has moved may. Rounds start
    /// within others and all move the same way, so when one has moved, those
    /// around it have as well: the number of rounds that have not says it all.
    fn reached(&mut self, state: State, place: u32) -> Result<bool, Stop> {
        let bits = self.matcher.states.saturating_mul(self.text.len() + 1);
        if self.failed.is_empty() {
            // Emptying it must not take longer than what was done meanwhile.
            let worth = (bits as u64 / 64).max(self.work.limits.patience);
            if self.matcher.refers || bits > self.work.limits.failed || self.work.done - self.since < worth {
                return Ok(false);
            }
            self.failed.resize(bits / 64 + 1, 0);
        }
        let (mut number, mut round) = (state.number, state.round);
        while round != NOWHERE && self.place(round) == place {
            self.work.add(1)?;
            number += 1;
            round = self.matcher.places.get(round as usize).copied().unwrap_or(NOWHERE);
        }
        let bit = number as usize * (self.text.len() + 1) + place as usize;
        let Some(word) = self.failed.get_mut(bit / 64) else { return Ok(false) };
        let before = *word >> (bit % 64) & 1 == 1;
        *word |= 1 << (bit % 64);
        if !before && self.looks > 0 {
            if self.noted.len() >= self.work.limits.waiting {
                return Err(Stop::TooCostly);
            }
            self.noted.push(bit);
        }
        Ok(before)
    }

    /// Where it ends when it matches from there. What is left to try stays in `others`.
    fn run(&mut self, mut at: u32, mut place: u32) -> Result<Option<u32>, Stop> {
        let matcher = self.matcher;
        let bottom = self.others.len();
        loop {
            self.work.add(1)?;
            let instruction = matcher.program.get(at as usize).unwrap_or(&Do::Fail);
            let next = match instruction {
                Do::Char { set, back } => self.step(set, place, *back).map(|place| (at + 1, place)),
                Do::Chars { state, .. } if self.reached(*state, place)? => None,
                Do::Chars { set, back, greedy: true, state } => {
                    let mut to = place;
                    while let Some(next) = self.step(set, to, *back) {
                        self.work.add(1)?;
                        if self.reached(*state, next)? {
                            break;
                        }
                        to = next;
                    }
                    if to != place {
                        self.push(Other::Less { at, from: to, to: place })?;
                    }
                    Some((at + 1, to))
                }
                Do::Chars { greedy: false, .. } => {
                    self.push(Other::More { at, place })?;
                    Some((at + 1, place))
                }
                Do::Split { state, .. } if self.reached(*state, place)? => None,
                Do::Split { first, second, .. } => {
                    self.push(Other::Way { at: *second, place })?;
                    Some((*first, place))
                }
                Do::Jump(to) => Some((*to, place)),
                Do::Save(index) => {
                    self.set_place(*index, place)?;
                    Some((at + 1, place))
                }
                Do::Moved(index) => (self.place(*index) != place).then_some((at + 1, place)),
                Do::Forget(groups) => {
                    self.work.add(u64::from(groups.end - groups.start))?;
                    for group in groups.clone() {
                        self.set_place(entered(group) + 1, NOWHERE)?;
                        self.set_place(entered(group) + 2, NOWHERE)?;
                    }
                    Some((at + 1, place))
                }
                Do::Found { group, back } => {
                    let from = self.place(entered(*group));
                    let (start, end) = if *back { (place, from) } else { (from, place) };
                    self.set_place(entered(*group) + 1, start)?;
                    self.set_place(entered(*group) + 2, end)?;
                    Some((at + 1, place))
                }
                Do::Again { groups, fold, back } => {
                    self.again(groups, *fold, *back, place)?.map(|place| (at + 1, place))
                }
                Do::At(condition) => self.is_at(condition, place).then_some((at + 1, place)),
                Do::Look { negative, end } => {
                    let waiting = self.others.len();
                    let noted = self.noted.len();
                    self.looks += 1;
                    let found = self.run(at + 1, place)?.is_some();
                    self.looks -= 1;
                    if found {
                        // What led to the match did not fail.
                        for bit in self.noted.drain(noted..) {
                            if let Some(word) = self.failed.get_mut(bit / 64) {
                                *word &= !(1 << (bit % 64));
                            }
                        }
                        self.settle(waiting, *negative)?;
                    } else if self.looks == 0 {
                        self.noted.clear();
                    }
                    (found != *negative).then_some((*end, place))
                }
                Do::Fail => None,
                Do::Done => return Ok(Some(place)),
            };
            (at, place) = match next {
                Some(next) => next,
                None => match self.other(bottom)? {
                    Some(next) => next,
                    None => return Ok(None),
                },
            };
        }
    }

    /// The next way to try.
    fn other(&mut self, bottom: usize) -> Result<Option<(u32, u32)>, Stop> {
        while self.others.len() > bottom {
            self.work.add(1)?;
            match self.others.pop() {
                Some(Other::Way { at, place }) => return Ok(Some((at, place))),
                Some(Other::Restore { index, place }) => {
                    if let Some(at) = self.places.get_mut(index as usize) {
                        *at = place;
                    }
                }
                Some(Other::Less { at, from, to }) => {
                    let Some((before, after)) = self.text.split_at_checked(from as usize) else { continue };
                    // It was read forward when it can be given back backward.
                    let place = if from > to {
                        from - before.chars().next_back().map_or(1, char::len_utf8) as u32
                    } else {
                        from + after.chars().next().map_or(1, char::len_utf8) as u32
                    };
                    if place != to {
                        self.push(Other::Less { at, from: place, to })?;
                    }
                    return Ok(Some((at + 1, place)));
                }
                Some(Other::More { at, place }) => {
                    let Some(Do::Chars { set, back, state, .. }) = self.matcher.program.get(at as usize)
                    else {
                        continue;
                    };
                    let Some(place) = self.step(set, place, *back) else { continue };
                    if !self.reached(*state, place)? {
                        self.push(Other::More { at, place })?;
                        return Ok(Some((at + 1, place)));
                    }
                }
                None => break,
            }
        }
        Ok(None)
    }

    /// After a look-around that matched, no other way through it is tried. What
    /// its groups found is kept, unless it must not match.
    fn settle(&mut self, waiting: usize, undo: bool) -> Result<(), Stop> {
        self.work.add((self.others.len() - waiting) as u64)?;
        if undo {
            while self.others.len() > waiting {
                if let Some(Other::Restore { index, place }) = self.others.pop() {
                    if let Some(at) = self.places.get_mut(index as usize) {
                        *at = place;
                    }
                }
            }
            return Ok(());
        }
        let mut kept = waiting;
        for n in waiting..self.others.len() {
            if matches!(self.others.get(n), Some(Other::Restore { .. })) {
                self.others.swap(kept, n);
                kept += 1;
            }
        }
        self.others.truncate(kept);
        Ok(())
    }

    fn again(&mut self, groups: &[u32], fold: bool, back: bool, place: u32) -> Result<Option<u32>, Stop> {
        let found = groups
            .iter()
            .map(|&group| (self.place(entered(group) + 1), self.place(entered(group) + 2)))
            .find(|found| found.1 != NOWHERE);
        // A group that took no part is as good as empty.
        let Some((start, end)) = found else { return Ok(Some(place)) };
        let text = self.text;
        let Some(found) = text.get(start as usize..end as usize) else { return Ok(None) };
        let Some((before, after)) = text.split_at_checked(place as usize) else { return Ok(None) };
        if !fold {
            self.work.add(found.len() as u64 / 16)?;
            let matches = if back { before.ends_with(found) } else { after.starts_with(found) };
            return Ok(matches.then_some(if back {
                place.wrapping_sub(end - start)
            } else {
                place + (end - start)
            }));
        }
        let mut len = 0;
        let mut same = |ours: Option<char>, char: char| {
            len += ours.map_or(0, char::len_utf8) as u32;
            ours.is_some_and(|ours| ours == char || self.folded(ours) == self.folded(char))
        };
        let matches = if back {
            let mut before = before.chars().rev();
            found.chars().rev().all(|char| same(before.next(), char))
        } else {
            let mut after = after.chars();
            found.chars().all(|char| same(after.next(), char))
        };
        self.work.add(len.into())?;
        Ok(matches.then_some(if back { place - len } else { place + len }))
    }

    fn folded(&mut self, char: char) -> char {
        if char.is_ascii() {
            folded(char)
        } else {
            *self.cases.entry(char).or_insert_with(|| folded(char))
        }
    }

    fn is_at(&self, condition: &Place, place: u32) -> bool {
        let Some((before, after)) = self.text.split_at_checked(place as usize) else { return false };
        let (before, after) = (before.chars().next_back(), after.chars().next());
        match condition {
            Place::Start { of_line } => before.is_none_or(|char| *of_line && is_line_end(char)),
            Place::End { of_line } => after.is_none_or(|char| *of_line && is_line_end(char)),
            Place::Edge { word, negative } => {
                let is_word = |char: Option<char>| char.is_some_and(|char| word.has(char));
                (is_word(before) != is_word(after)) != *negative
            }
        }
    }
}
