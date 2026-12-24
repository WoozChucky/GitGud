//! Finds which elements two sequences share: `myersDiffAlgorithm.ts` and
//! `dynamicProgrammingDiffing.ts` of Monaco. See LICENSE-monaco.txt.
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The work was called off.
#[derive(Debug)]
pub(crate) struct Cancelled;

/// Says when to stop: at once when cancelled, with what there is when time is up.
pub(crate) struct Watch<'a> {
    cancel: &'a AtomicBool,
    until: Option<Instant>,
    late: Cell<bool>,
}

impl Watch<'_> {
    pub fn new(cancel: &AtomicBool, time: Duration) -> Watch<'_> {
        Watch { cancel, until: Instant::now().checked_add(time), late: Cell::new(false) }
    }

    pub fn check(&self) -> Result<(), Cancelled> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Cancelled);
        }
        Ok(())
    }

    /// Whether there is time left. Once there is none, this stays so.
    fn in_time(&self) -> Result<bool, Cancelled> {
        self.check()?;
        if !self.late.get() && self.until.is_some_and(|until| Instant::now() >= until) {
            self.late.set(true);
        }
        Ok(!self.late.get())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    pub start: usize,
    pub end: usize,
}

impl Run {
    pub fn new(start: usize, end: usize) -> Run {
        Run { start, end }
    }

    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }

    pub fn join(&self, other: Run) -> Run {
        Run::new(self.start.min(other.start), self.end.max(other.end))
    }

    /// The length of what both have in common.
    pub fn shared(&self, other: Run) -> usize {
        self.end.min(other.end).saturating_sub(self.start.max(other.start))
    }
}

/// A part of the first sequence that the second one has something else for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Edit {
    pub a: Run,
    pub b: Run,
}

impl Edit {
    pub fn new(a: (usize, usize), b: (usize, usize)) -> Edit {
        Edit { a: Run::new(a.0, a.1), b: Run::new(b.0, b.1) }
    }

    pub fn swap(&self) -> Edit {
        Edit { a: self.b, b: self.a }
    }

    pub fn join(&self, other: Edit) -> Edit {
        Edit { a: self.a.join(other.a), b: self.b.join(other.b) }
    }

    pub fn moved(&self, by: isize) -> Edit {
        let run = |run: Run| Run::new(run.start.saturating_add_signed(by), run.end.saturating_add_signed(by));
        Edit { a: run(self.a), b: run(self.b) }
    }
}

pub(crate) struct Alignment {
    pub edits: Vec<Edit>,
    /// False when the time ran out. Then everything counts as replaced.
    pub complete: bool,
}

fn all_replaced<T>(a: &[T], b: &[T], complete: bool) -> Alignment {
    Alignment { edits: vec![Edit::new((0, a.len()), (0, b.len()))], complete }
}

/// Collects edits from the matches, which are found from the end to the start.
struct Backwards {
    edits: Vec<Edit>,
    a: usize,
    b: usize,
}

impl Backwards {
    fn new(a: usize, b: usize) -> Backwards {
        Backwards { edits: Vec::new(), a, b }
    }

    /// There is a match that ends at `(a, b)` and that started `len` before.
    fn matched(&mut self, a: usize, b: usize, len: usize) {
        if (a, b) != (self.a, self.b) {
            self.edits.push(Edit::new((a, self.a), (b, self.b)));
        }
        (self.a, self.b) = (a.saturating_sub(len), b.saturating_sub(len));
    }

    fn finish(mut self) -> Alignment {
        self.matched(0, 0, 0);
        self.edits.reverse();
        Alignment { edits: self.edits, complete: true }
    }
}

/// Finds the matches with the best score, and prefers those in a row. Takes
/// time and memory for every pair of elements, so it is for short sequences.
pub(crate) fn best<T: Copy + PartialEq>(
    a: &[T],
    b: &[T],
    score: impl Fn(usize, usize) -> f64,
    watch: &Watch,
) -> Result<Alignment, Cancelled> {
    const LEFT: u8 = 1;
    const UP: u8 = 2;
    const MATCH: u8 = 3;
    #[derive(Clone, Copy, Default)]
    struct Cell {
        score: f64,
        /// Matches in a row that end here.
        row: f64,
        from: u8,
    }
    if a.is_empty() || b.is_empty() {
        return Ok(all_replaced(a, b, true));
    }
    let mut from = vec![0u8; a.len() * b.len()];
    let mut above = vec![Cell::default(); b.len()];
    for ((i, x), from) in a.iter().enumerate().zip(from.chunks_exact_mut(b.len())) {
        if !watch.in_time()? {
            return Ok(all_replaced(a, b, false));
        }
        let (mut before, mut diagonal) = (Cell::default(), Cell::default());
        for (((j, y), above), from) in b.iter().enumerate().zip(&mut above).zip(from) {
            // What is above and beside the first row and column counts as nothing.
            let matched = if x == y {
                let in_row = if diagonal.from == MATCH { diagonal.row } else { 0.0 };
                diagonal.score + in_row + score(i, j)
            } else {
                -1.0
            };
            let best = above.score.max(before.score).max(matched);
            let (from_here, row) = if best == matched {
                (MATCH, diagonal.row + 1.0)
            } else if best == above.score {
                (LEFT, 0.0)
            } else {
                (UP, 0.0)
            };
            diagonal = *above;
            before = Cell { score: best, row, from: from_here };
            *above = before;
            *from = from_here;
        }
    }
    let mut found = Backwards::new(a.len(), b.len());
    let (mut i, mut j) = (a.len(), b.len());
    while i > 0 && j > 0 {
        match from.get((i - 1) * b.len() + j - 1) {
            Some(&MATCH) => {
                found.matched(i, j, 1);
                (i, j) = (i - 1, j - 1);
            }
            Some(&LEFT) => i -= 1,
            _ => j -= 1,
        }
    }
    Ok(found.finish())
}

/// How a path came to a diagonal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// It did not get there, and what was there before stays.
    None,
    /// From the diagonal above, past an element that only the second sequence has.
    Down,
    /// From the diagonal below, past an element that only the first one has.
    Right,
    /// From the diagonal below, but back at the start of the first sequence. See `NOT_A_NUMBER`.
    Back,
}

/// The steps to every other diagonal, for one number of edits.
#[derive(Default)]
struct Row {
    /// The first diagonal that a path got to.
    first: i32,
    len: usize,
    /// A bit for each step, set for `Right` and `Back`.
    right: Vec<u64>,
    /// Set for `None` and `Back`, and empty when there are none of them.
    other: Vec<u64>,
}

impl Row {
    /// `diagonal` is two after the one before, and `last` is where the row will end.
    fn push(&mut self, diagonal: i32, last: i32, step: Step) {
        if self.len == 0 {
            // Paths that left the second sequence are at the start of a row.
            if step == Step::None {
                return;
            }
            self.first = diagonal;
            self.right = Vec::with_capacity((last - diagonal) as usize / 128 + 1);
        }
        let bit = 1 << (self.len % 64);
        if self.len.is_multiple_of(64) {
            self.right.push(0);
        }
        self.len += 1;
        if let Some(word) = self.right.last_mut().filter(|_| matches!(step, Step::Right | Step::Back)) {
            *word |= bit;
        }
        if matches!(step, Step::None | Step::Back) {
            self.other.reserve_exact(self.right.capacity() - self.other.len());
            self.other.resize(self.right.len(), 0);
            if let Some(word) = self.other.last_mut() {
                *word |= bit;
            }
        }
    }

    fn get(&self, diagonal: i32) -> Step {
        let Ok(n) = usize::try_from(diagonal - self.first) else { return Step::None };
        if n % 2 == 1 || n / 2 >= self.len {
            return Step::None;
        }
        let n = n / 2;
        let bit = |bits: &[u64]| bits.get(n / 64).is_some_and(|word| word >> (n % 64) & 1 == 1);
        match (bit(&self.right), bit(&self.other)) {
            (false, false) => Step::Down,
            (true, false) => Step::Right,
            (false, true) => Step::None,
            (true, true) => Step::Back,
        }
    }

    fn words(&self) -> usize {
        self.right.len() + self.other.len()
    }
}

/// Memory for all steps, in words of 64: 128 MiB. Monaco remembers its paths in
/// another way and has no limit. This one is reached after half a billion steps
/// or more, for which JavaScript needs longer than the usual 5 seconds.
const MOST_WORDS: usize = 16 << 20;

/// JavaScript's `NaN`, which Monaco gets when it reads past the end of `Reach`.
const NOT_A_NUMBER: i32 = i32::MIN;

/// How far the paths on each diagonal got. Monaco reads diagonals here that no
/// path has reached, and what it gets decides between equal results. So this
/// has the size and the zeros of its arrays.
struct Reach {
    right: Vec<i32>,
    left: Vec<i32>,
}

impl Reach {
    fn get(&self, diagonal: i32) -> i32 {
        let side = if diagonal < 0 { &self.left } else { &self.right };
        side.get(slot(diagonal)).copied().unwrap_or(NOT_A_NUMBER)
    }

    fn set(&mut self, diagonal: i32, x: i32) {
        let side = if diagonal < 0 { &mut self.left } else { &mut self.right };
        if slot(diagonal) >= side.len() {
            side.resize(side.len() * 2, 0);
        }
        if let Some(place) = side.get_mut(slot(diagonal)) {
            *place = x;
        }
    }
}

fn slot(diagonal: i32) -> usize {
    if diagonal < 0 {
        !diagonal as usize
    } else {
        diagonal as usize
    }
}

/// Finds the fewest edits. The time grows with their number, not with the
/// length of the sequences.
pub(crate) fn fewest_edits<T: Copy + PartialEq>(
    a: &[T],
    b: &[T],
    watch: &Watch,
) -> Result<Alignment, Cancelled> {
    fewest_edits_within(a, b, watch, MOST_WORDS)
}

/// Between two looks at the clock there are at most this many elements compared.
const STEPS: usize = 1 << 16;

fn fewest_edits_within<T: Copy + PartialEq>(
    a: &[T],
    b: &[T],
    watch: &Watch,
    most_words: usize,
) -> Result<Alignment, Cancelled> {
    if a.is_empty() || b.is_empty() {
        return Ok(all_replaced(a, b, true));
    }
    let (Ok(width), Ok(height)) = (i32::try_from(a.len()), i32::try_from(b.len())) else {
        return Ok(all_replaced(a, b, false));
    };
    let mut steps = 0;
    // How many elements are equal from here on, or `None` when it was told not to go on.
    let mut same = |x: i32, y: i32, go_on: &dyn Fn() -> Result<bool, Cancelled>| {
        let mut total = 0;
        loop {
            let from = |list, start: i32| <[T]>::get(list, start as usize + total..).unwrap_or(&[]);
            let (rest_a, rest_b) = (from(a, x), from(b, y));
            let equal = rest_a.iter().zip(rest_b).take(STEPS).take_while(|(x, y)| x == y).count();
            total += equal;
            steps += equal + 1;
            if steps >= STEPS {
                steps = 0;
                if !go_on()? {
                    return Ok(None);
                }
            }
            if equal < STEPS {
                return Ok(Some(total as i32));
            }
        }
    };
    let in_time = || watch.in_time();

    let mut reach = Reach { right: vec![0; 10], left: vec![0; 10] };
    let Some(start) = same(0, 0, &in_time)? else { return Ok(all_replaced(a, b, false)) };
    reach.set(0, start);
    // Instead of the paths this remembers how each diagonal was reached. That is
    // a bit or two for each, where the matches themselves would take 100 times as much.
    let mut rows: Vec<Row> = Vec::new();
    let mut words = 0;
    let goal = 'found: loop {
        // Monaco searches on here as well when both are equal, and finds the same.
        let edits = rows.len() as i32 + 1;
        if !watch.in_time()? || words > most_words {
            return Ok(all_replaced(a, b, false));
        }
        let lowest = -edits.min(height + edits % 2);
        let highest = edits.min(width + edits % 2);
        let mut row = Row::default();
        let mut diagonal = lowest;
        while diagonal <= highest {
            let down = if diagonal == highest { -1 } else { reach.get(diagonal + 1) };
            let right = if diagonal == lowest { -1 } else { reach.get(diagonal - 1) };
            if down == NOT_A_NUMBER || right == NOT_A_NUMBER {
                // All of this is NaN in Monaco, which Int32Array stores as 0.
                reach.set(diagonal, 0);
                row.push(diagonal, highest, Step::Back);
                diagonal += 2;
                continue;
            }
            let right = if diagonal == lowest { -1 } else { right + 1 };
            let x = down.max(right).min(width);
            let y = x - diagonal;
            if y > height {
                row.push(diagonal, highest, Step::None);
                diagonal += 2;
                continue;
            }
            // Diagonals that were never reached count as 0, which can lead above the first row.
            let Some(len) = (if y < 0 { Some(0) } else { same(x, y, &in_time)? }) else {
                return Ok(all_replaced(a, b, false));
            };
            reach.set(diagonal, x + len);
            row.push(diagonal, highest, if x == down { Step::Down } else { Step::Right });
            if x + len == width && y + len == height {
                rows.push(row);
                break 'found diagonal;
            }
            diagonal += 2;
        }
        words += row.words();
        rows.push(row);
    };

    // Back to the start, to find the diagonals of the path.
    let mut path = Vec::with_capacity(rows.len());
    let (mut diagonal, mut edits) = (goal, rows.len());
    let mut x = loop {
        // Where nothing got to, what was there before stays. That can be any row:
        // usually they take turns, but not where they reach the end of the second sequence.
        let step = loop {
            let Some(row) = edits.checked_sub(1).and_then(|n| rows.get(n)) else { break Step::None };
            match row.get(diagonal) {
                Step::None => edits -= 1,
                step => break step,
            }
        };
        if step == Step::None {
            // Nothing ever got to the others, and they count as the start of the first sequence.
            break if diagonal == 0 { start } else { 0 };
        }
        path.push((diagonal, step));
        diagonal += if step == Step::Down { 1 } else { -1 };
        edits -= 1;
    };
    drop(rows);
    // And from there on again, to find what matches on it. The time may be over by now.
    let mut matches = vec![(x, x, x)];
    for &(diagonal, step) in path.iter().rev() {
        x = match step {
            Step::Down | Step::None => x,
            Step::Right => (x + 1).min(width),
            Step::Back => {
                x = 0;
                continue;
            }
        };
        let y = x - diagonal;
        if y >= 0 {
            let len = same(x, y, &|| watch.check().map(|()| true))?.unwrap_or(0);
            x += len;
            matches.push((x, y + len, len));
        }
    }
    let mut found = Backwards::new(a.len(), b.len());
    for (x, y, len) in matches.into_iter().rev().filter(|part| part.2 > 0) {
        found.matched(x as usize, y as usize, len as usize);
    }
    Ok(found.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_give_back_what_they_got() {
        let kinds = [Step::Down, Step::Right, Step::None, Step::Back];
        for most in [2, 4] {
            let steps: Vec<Step> = (0..300usize).map(|n| kinds[n * n / 7 % most]).collect();
            for missing in [0, 5] {
                let mut row = Row::default();
                for n in 0..missing + steps.len() {
                    let step = n.checked_sub(missing).map_or(Step::None, |n| steps[n]);
                    row.push(2 * n as i32 - 301, 2 * 304 - 301, step);
                }
                for n in 0..missing + steps.len() {
                    let step = n.checked_sub(missing).map_or(Step::None, |n| steps[n]);
                    assert_eq!(row.get(2 * n as i32 - 301), step, "{n}");
                }
                assert_eq!([-303, 311].map(|diagonal| row.get(diagonal)), [Step::None; 2]);
                assert_eq!(row.words(), if most == 2 { 5 } else { 10 });
            }
        }
    }

    #[test]
    fn memory_for_paths_is_limited() {
        let (a, b) = ([1u8; 3_000], [2u8; 3_000]);
        let cancel = AtomicBool::new(false);
        let watch = Watch::new(&cancel, Duration::from_secs(60));
        let within = |words| fewest_edits_within(&a, &b, &watch, words).unwrap();
        // With 6,000 edits there are some 14 million steps, of which 64 fit in a word.
        assert!(within(300_000).complete);
        let given_up = within(100_000);
        assert!(!given_up.complete);
        assert_eq!(given_up.edits, [Edit::new((0, 3_000), (0, 3_000))]);
    }
}
