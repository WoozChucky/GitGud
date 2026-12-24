//! What a diff view shows, computed without a window: changed lines and words,
//! hidden unchanged lines, rows with their heights, and search.
//!
//! Monaco computes the same for the web interface. Users switch between both,
//! so results have to be equal, and `tests/monaco.rs` compares them with
//! Monaco's own. That is why the port keeps details that look odd on their own.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::indexing_slicing))]

mod align;
mod chars;
mod lines;
mod logarithm;
mod matcher;
mod optimize;
mod pattern;
mod properties;
mod rows;
mod search;
mod text;

pub use rows::{Edge, Layout, Region, Reveal, Row, Rows, Side, BAR_HEIGHT, LINE_HEIGHT};
pub use search::{find, BadPattern, Query, MOST_MATCHES};
pub use text::{Ending, Position, Span, Text};

use align::Watch;
use std::ops::Range;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

pub struct Options {
    /// After this time the result is what is known by then.
    pub time: Duration,
}

impl Default for Options {
    fn default() -> Options {
        Options { time: Duration::from_secs(5) }
    }
}

/// Lines that were replaced. Lines count from 0; one of the ranges can be empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub old: Range<u32>,
    pub new: Range<u32>,
    /// The parts that differ within these lines.
    pub inner: Vec<(Span, Span)>,
    /// Lines within that stand side by side, an old and a new one each. The
    /// shorter side has a gap before them.
    pub aligned: Vec<(u32, u32)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diff {
    pub changes: Vec<Change>,
    /// False when the time ran out, or in rare cases the memory for it: the changes
    /// are right, but coarser than they could be.
    pub complete: bool,
    /// There are no changes to show, yet the files end their lines differently.
    /// For a byte order mark that only one of them has, see `Text::has_mark`.
    pub only_endings: bool,
    /// The old text is empty. Its one line, which has no text, is no line to show as removed.
    pub is_new: bool,
    /// Number of lines of both texts, which the rows need.
    pub old_len: u32,
    pub new_len: u32,
}

/// Compares two texts. `None` when `cancel` was set meanwhile.
pub fn diff(old: &Text, new: &Text, options: &Options, cancel: &AtomicBool) -> Option<Diff> {
    let watch = Watch::new(cancel, options.time);
    let (changes, complete) = lines::changes(old, new, &watch).ok()?;
    // What is beyond the cut may differ.
    let complete = complete && !old.is_cut() && !new.is_cut();
    let only_endings = changes.is_empty() && old.raw() != new.raw();
    watch.check().ok()?;
    Some(Diff {
        changes,
        complete,
        only_endings,
        is_new: old.is_empty(),
        old_len: old.len(),
        new_len: new.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{atomic::Ordering, Arc};
    use std::time::Instant;

    fn compare(old: &str, new: &str) -> Diff {
        within(old, new, Duration::from_secs(60))
    }

    fn within(old: &str, new: &str, time: Duration) -> Diff {
        diff(&Text::new(old), &Text::new(new), &Options { time }, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn says_when_only_line_ends_differ() {
        for (old, new) in [("a\nb\n", "a\r\nb\r\n"), ("a\r\nb\n", "a\nb\n"), ("a\nb", "a\rb")] {
            let diff = compare(old, new);
            assert!(diff.changes.is_empty() && diff.only_endings && diff.complete, "{old:?} {new:?}");
        }
        assert!(!compare("a\nb\n", "a\nb\n").only_endings);
        assert!(!compare("a\nb\n", "a\r\nc\r\n").only_endings);
        // A missing one at the end is a change.
        let diff = compare("a\n", "a");
        assert!(!diff.changes.is_empty() && !diff.only_endings);
    }

    #[test]
    fn a_byte_order_mark_is_no_change_but_known() {
        let diff = compare("a\n", "\u{feff}a\n");
        assert!(diff.changes.is_empty() && !diff.only_endings);
        assert!(Text::new("\u{feff}a").has_mark() && !Text::new("a").has_mark());
    }

    #[test]
    fn shows_changes_that_are_only_blanks() {
        for (old, new) in [
            ("a b\n", "a  b\n"),
            ("a\n", "a \n"),
            ("\ta\n", "    a\n"),
            ("a\nb\n", "a\n\nb\n"),
            ("a\n", "a\u{a0}\n"),
        ] {
            let diff = compare(old, new);
            assert_eq!(diff.changes.len(), 1, "{old:?} {new:?}");
            assert!(!diff.only_endings && !diff.changes[0].inner.is_empty());
        }
    }

    /// Lines without an order that repeat often, for which there are very many ways to compare them.
    fn noise(count: usize, kinds: u32, mut seed: u32, end: &str) -> String {
        let mut text = String::new();
        for _ in 0..count {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            text += &char::from_u32('a' as u32 + (seed >> 16) % kinds).unwrap().to_string();
            text += end;
        }
        text
    }

    /// All lines are in one of the changes, or the same on both sides.
    fn check(old: &Text, new: &Text, diff: &Diff) {
        let mut above = (0, 0);
        let last = (diff.old_len..diff.old_len, diff.new_len..diff.new_len);
        for (a, b) in diff.changes.iter().map(|change| (change.old.clone(), change.new.clone())).chain([last])
        {
            assert!(above.0 <= a.start && above.1 <= b.start);
            assert_eq!(a.start - above.0, b.start - above.1);
            assert!((0..a.start - above.0).all(|n| old.line(above.0 + n) == new.line(above.1 + n)));
            above = (a.end, b.end);
        }
    }

    #[test]
    fn hostile_texts_end_in_time() {
        let (few, many) = (noise(200_000, 2, 1, ""), noise(50_000, 4, 2, "\n"));
        let cases = [
            ("a long line", few.clone(), noise(200_000, 2, 3, "")),
            ("other lines", many.clone(), noise(50_000, 4, 5, "\n")),
            ("the same line", "x\n".repeat(50_000), "x\n".repeat(40_000)),
            ("blanks", " ".repeat(200_000), " ".repeat(150_000)),
            ("blank lines", "\n".repeat(50_000), " \n".repeat(50_000)),
            ("short words", "a ".repeat(100_000), "b ".repeat(100_000)),
            ("everything and nothing", many, String::new()),
            ("a line and lines", few, noise(50_000, 2, 1, "\n")),
        ];
        for (name, old, new) in cases {
            let start = Instant::now();
            let (old, new) = (Text::new(old), Text::new(new));
            let time = Duration::from_millis(300);
            let diff = diff(&old, &new, &Options { time }, &AtomicBool::new(false)).unwrap();
            let took = start.elapsed();
            assert!(took < Duration::from_secs(3), "{name}: {took:?}");
            check(&old, &new, &diff);
            for layout in [Layout::Inline, Layout::SideBySide] {
                let rows = Rows::new(&diff, layout, &Reveal::new(&diff));
                assert!(rows.len() <= (old.len() + new.len()) as usize, "{name}");
            }
        }
    }

    /// One line of words outside ASCII, of which every tenth has another letter in the new text.
    fn words(count: usize) -> (Text, Text) {
        let word = |new: bool| {
            move |n| if new && n % 10 == 9 { "äbcdéfgh ijkXmnöp " } else { "äbcdéfgh ijklmnöp " }
        };
        let line = |new| Text::new((0..count).map(word(new)).collect::<String>());
        (line(false), line(true))
    }

    /// What follows after the last look at the clock must not take long either.
    #[test]
    fn a_long_line_outside_ascii_with_many_changes_ends_in_time() {
        let (old, new) = words(20_000);
        let start = Instant::now();
        let diff =
            diff(&old, &new, &Options { time: Duration::from_secs(60) }, &AtomicBool::new(false)).unwrap();
        let took = start.elapsed();
        assert!(diff.complete);
        assert_eq!((diff.changes.len(), diff.changes[0].inner.len()), (1, 2_000));
        assert!(took < Duration::from_secs(8), "{took:?}");
    }

    #[test]
    fn says_when_the_time_was_too_short() {
        let (old, new) = (noise(30_000, 4, 1, "\n"), noise(30_000, 4, 2, "\n"));
        let diff = within(&old, &new, Duration::ZERO);
        assert!(!diff.complete && !diff.changes.is_empty());
        check(&Text::new(old), &Text::new(new), &diff);
        assert!(compare("a\nb", "a\nc").complete);
    }

    #[test]
    fn can_be_cancelled() {
        let (old, new) = (Text::new(noise(50_000, 4, 1, "\n")), Text::new(noise(50_000, 4, 2, "\n")));
        assert_eq!(diff(&old, &new, &Options::default(), &AtomicBool::new(true)), None);
        let cancel = Arc::new(AtomicBool::new(false));
        let worker = std::thread::spawn({
            let cancel = cancel.clone();
            move || {
                std::thread::sleep(Duration::from_millis(100));
                cancel.store(true, Ordering::Relaxed);
                Instant::now()
            }
        });
        let found = diff(&old, &new, &Options { time: Duration::from_secs(60) }, &cancel);
        let end = Instant::now();
        assert_eq!(found, None);
        let took = end.saturating_duration_since(worker.join().unwrap());
        // Without optimization, and on a busy computer. A release build takes a few milliseconds.
        assert!(took < Duration::from_millis(500), "{took:?}");
    }

    #[test]
    fn can_be_cancelled_in_every_phase() {
        let (old, new) = words(10_000);
        let time = Duration::from_secs(60);
        let start = Instant::now();
        assert!(diff(&old, &new, &Options { time }, &AtomicBool::new(false)).is_some());
        let whole = start.elapsed();
        for part in 1..10 {
            let cancel = Arc::new(AtomicBool::new(false));
            let worker = std::thread::spawn({
                let cancel = cancel.clone();
                move || {
                    std::thread::sleep(whole * part / 10);
                    cancel.store(true, Ordering::SeqCst);
                    Instant::now()
                }
            });
            let found = diff(&old, &new, &Options { time }, &cancel);
            let end = Instant::now();
            let took = end.saturating_duration_since(worker.join().unwrap());
            // It may have been done just before, or while the flag was set.
            assert!(found.is_none() || took < Duration::from_millis(100), "at {part} tenths: {took:?}");
            assert!(took < Duration::from_millis(500), "at {part} tenths: {took:?}");
        }
    }

    /// Paths that never meet, of which each has thousands of matches that have to be remembered.
    #[test]
    fn many_ways_to_match_are_not_too_many() {
        let diff = compare(&"😀".repeat(6_000), &"😀😁".repeat(3_000));
        assert!(diff.complete);
        assert_eq!(diff.changes.len(), 1);
        // As Monaco: the second half of every other emoji.
        let place = |column| Position { line: 0, column };
        let span = |n: u32| Span { start: place(4 * n + 3), end: place(4 * n + 4) };
        let expected: Vec<_> = (0..3_000).map(|n| (span(n), span(n))).collect();
        assert_eq!(diff.changes[0].inner, expected);
    }
}
