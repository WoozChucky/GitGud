//! Search as in Monaco's find box: `textModelSearch.ts` and `findModel.ts`.
//! See LICENSE-monaco.txt.
use crate::{
    matcher::{Limits, Matcher, Search, Stop, Work},
    pattern::{self, folded},
    text::{units, Position, Span, Text},
};
use std::{
    collections::HashMap,
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};

pub use crate::pattern::BadPattern;

/// After this many matches the search ends.
pub const MOST_MATCHES: usize = 19_999;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    /// Upper and lower case are different.
    pub case: bool,
    /// Whole words only.
    pub word: bool,
    /// The text is a regular expression of JavaScript.
    pub regex: bool,
    /// Search in this selection only. When it has more than one line, these lines are meant as a whole.
    pub within: Option<Span>,
}

/// All matches in order. When cancelled there are none, which only the one who
/// cancels can tell from a text without any.
pub fn find(text: &Text, query: &Query, cancel: &AtomicBool) -> Result<Vec<Span>, BadPattern> {
    find_with(text, query, cancel, Limits::USUAL)
}

fn find_with(
    text: &Text,
    query: &Query,
    cancel: &AtomicBool,
    limits: Limits,
) -> Result<Vec<Span>, BadPattern> {
    let cancelled = || cancel.load(Ordering::Relaxed);
    if query.text.is_empty() || cancelled() {
        return Ok(Vec::new());
    }
    let scope = scope(text, query.within);
    let whole = if query.regex { can_match_lines(&query.text) } else { query.text.contains('\n') };
    let mut finder = Finder { found: Vec::new(), word: query.word };
    let work = &mut Work { done: 0, limits, cancel };
    // The parts are searched one by one. The first starts within a line.
    let joined;
    let parts: Vec<(u32, &str)> = if whole {
        joined = lines(text, scope).map(|line| line.1).collect::<Vec<_>>().join("\n");
        vec![(scope.start.line, &joined)]
    } else {
        lines(text, scope).collect()
    };
    let result = if query.regex {
        let pattern = pattern::read(&query.text, !query.case, whole, cancel);
        if cancelled() {
            return Ok(Vec::new());
        }
        let pattern = pattern?;
        let longest = parts.iter().map(|part| part.1.len()).max().unwrap_or(0);
        let matcher = Matcher::new(&pattern, longest, &limits)?;
        parts.iter().try_for_each(|&(line, part)| {
            finder.pattern(work, &matcher, part, Places::new(scope.start, line))
        })
    } else {
        let needle = Needle::new(&query.text, query.case);
        parts
            .iter()
            .try_for_each(|&(line, part)| finder.plain(work, &needle, part, Places::new(scope.start, line)))
    };
    match result {
        Err(Stop::TooCostly) => Err(BadPattern::TooCostly),
        Err(Stop::Cancelled) => Ok(Vec::new()),
        Ok(()) if cancelled() => Ok(Vec::new()),
        Ok(()) => Ok(finder.found),
    }
}

/// What to search. Both ends exist and are not within a character.
fn scope(text: &Text, within: Option<Span>) -> Span {
    let last = text.len() - 1;
    let end_of = |line: u32| Position { line, column: units(text.line(line)) as u32 };
    let all = Span { start: Position::default(), end: end_of(last) };
    let Some(within) = within else { return all };
    let inside = |at: Position| if at.line > last { all.end } else { at.min(end_of(at.line)) };
    let (start, mut end) = (inside(within.start.min(within.end)), inside(within.start.max(within.end)));
    if start.line != end.line {
        if end.column == 0 {
            end.line -= 1;
        }
        return Span { start: Position { line: start.line, column: 0 }, end: end_of(end.line) };
    }
    let line = text.line(start.line);
    let before = |at: Position| Position {
        line: at.line,
        column: units(line.get(..text.byte(at)).unwrap_or("")) as u32,
    };
    let (first, mut last) = (before(start), before(end));
    if last != end && start != end {
        last.column += 2;
    }
    Span { start: first, end: last }
}

/// The lines of a scope, cut at its ends.
fn lines(text: &Text, scope: Span) -> impl Iterator<Item = (u32, &str)> {
    (scope.start.line..=scope.end.line).map(move |n| {
        let line = text.line(n);
        let start = if n == scope.start.line { text.byte(scope.start) } else { 0 };
        let end = if n == scope.end.line { text.byte(scope.end) } else { line.len() };
        (n, line.get(start..end).unwrap_or(""))
    })
}

/// Whether a pattern is written as if it could match the end of a line. Only
/// then is the text searched as a whole. The rule is Monaco's.
fn can_match_lines(pattern: &str) -> bool {
    let mut bytes = pattern.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'\n' || byte == b'\\' && matches!(bytes.next(), Some(b'n' | b'r' | b'W')) {
            return true;
        }
    }
    false
}

/// Turns bytes of a part into positions, from its start to its end.
struct Places {
    byte: usize,
    at: Position,
}

impl Places {
    fn new(scope: Position, line: u32) -> Places {
        Places { byte: 0, at: if line == scope.line { scope } else { Position { line, column: 0 } } }
    }

    fn at(&mut self, part: &str, byte: usize) -> Position {
        let passed = part.get(self.byte..byte).unwrap_or("");
        self.byte = byte;
        if let Some(last) = passed.rfind('\n') {
            self.at.line += passed.bytes().filter(|&byte| byte == b'\n').count() as u32;
            self.at.column = units(passed.get(last + 1..).unwrap_or("")) as u32;
        } else {
            self.at.column += units(passed) as u32;
        }
        self.at
    }
}

/// A plain text to search for.
struct Needle {
    text: String,
    /// Case does not matter, and the text is folded.
    fold: bool,
}

impl Needle {
    fn new(text: &str, case: bool) -> Needle {
        Needle { text: if case { text.to_string() } else { Folding::default().text(text) }, fold: !case }
    }
}

#[derive(Default)]
struct Folding {
    known: HashMap<char, char>,
}

impl Folding {
    fn char(&mut self, char: char) -> char {
        if char.is_ascii() {
            folded(char)
        } else {
            *self.known.entry(char).or_insert_with(|| folded(char))
        }
    }

    fn text(&mut self, text: &str) -> String {
        if text.is_ascii() {
            text.to_ascii_lowercase()
        } else {
            text.chars().map(|char| self.char(char)).collect()
        }
    }
}

struct Finder {
    found: Vec<Span>,
    word: bool,
}

impl Finder {
    /// Adds a match unless it is not a whole word. Says whether there is room for more.
    fn add(&mut self, part: &str, range: Range<usize>, places: &mut Places) -> bool {
        if !self.word || is_word(part, &range) {
            let (start, end) = (places.at(part, range.start), places.at(part, range.end));
            self.found.push(Span { start, end });
        }
        self.found.len() < MOST_MATCHES
    }

    fn plain(
        &mut self,
        work: &mut Work,
        needle: &Needle,
        part: &str,
        mut places: Places,
    ) -> Result<(), Stop> {
        if self.found.len() >= MOST_MATCHES {
            return Ok(());
        }
        work.add(part.len() as u64 / 16 + 1)?;
        if !needle.fold {
            for (at, found) in part.match_indices(needle.text.as_str()) {
                work.add(1)?;
                if !self.add(part, at..at + found.len(), &mut places) {
                    break;
                }
            }
            return Ok(());
        }
        let mut folding = Folding::default();
        let folded = folding.text(part);
        // A character and its folded one can have different lengths.
        let is_ascii = part.is_ascii();
        let mut chars = part.char_indices();
        let mut at = 0;
        let mut original = |to: usize| {
            if is_ascii {
                return to;
            }
            while at < to {
                at += chars.next().map_or(usize::MAX - at, |(_, char)| folding.char(char).len_utf8());
            }
            chars.offset()
        };
        for (at, found) in folded.match_indices(needle.text.as_str()) {
            work.add(1)?;
            let range = original(at)..original(at + found.len());
            if !self.add(part, range, &mut places) {
                break;
            }
        }
        Ok(())
    }

    fn pattern(
        &mut self,
        work: &mut Work,
        matcher: &Matcher,
        part: &str,
        mut places: Places,
    ) -> Result<(), Stop> {
        if self.found.len() >= MOST_MATCHES {
            return Ok(());
        }
        let mut search = Search::new(matcher, part, work);
        let mut last: Option<Range<usize>> = None;
        let mut from = 0;
        loop {
            // A match at the end is the last one.
            if last.as_ref().is_some_and(|last| last.end == part.len()) {
                return Ok(());
            }
            let Some(range) = search.next(from)? else { return Ok(()) };
            from = range.end;
            if last.as_ref() == Some(&range) {
                // An empty match is found again and again, so go on after the next character.
                from += part.get(from..).and_then(|rest| rest.chars().next()).map_or(1, char::len_utf8);
                continue;
            }
            last = Some(range.clone());
            if !self.add(part, range, &mut places) {
                return Ok(());
            }
        }
    }
}

/// Whether a match does not start or end within a word.
fn is_word(part: &str, range: &Range<usize>) -> bool {
    let separates = |char: char| "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/? \t\r\n".contains(char);
    let (before, after) = (part.get(..range.start).unwrap_or(""), part.get(range.end..).unwrap_or(""));
    let found = part.get(range.clone()).unwrap_or("");
    let edge = |outside: Option<char>, inside: Option<char>| {
        outside.is_none_or(separates)
            || inside.is_some_and(|char| separates(char) && !matches!(char, '\r' | '\n'))
    };
    edge(before.chars().next_back(), found.chars().next())
        && edge(after.chars().next(), found.chars().next_back())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };

    fn regex(text: &str) -> Query {
        Query { text: text.into(), regex: true, ..Query::default() }
    }

    fn plain(text: &str) -> Query {
        Query { text: text.into(), ..Query::default() }
    }

    fn at(spans: &[Span]) -> Vec<[u32; 4]> {
        spans
            .iter()
            .map(|span| [span.start.line, span.start.column, span.end.line, span.end.column])
            .collect()
    }

    fn found(text: &str, query: &Query) -> Result<Vec<[u32; 4]>, BadPattern> {
        find(&Text::new(text), query, &AtomicBool::new(false)).map(|found| at(&found))
    }

    #[test]
    fn stops_after_as_many_matches_as_monaco() {
        let text = Text::new("a a\n".repeat(20_000));
        for query in [plain("a"), Query { case: true, ..plain("a") }, regex("a"), regex("a|\\n"), regex("$")]
        {
            assert_eq!(
                find(&text, &query, &AtomicBool::new(false)).unwrap().len(),
                MOST_MATCHES,
                "{query:?}"
            );
        }
    }

    #[test]
    fn selections_may_be_outside_the_text_or_backwards() {
        let text = "one two\none two\none";
        let within = |start: (u32, u32), end: (u32, u32)| {
            let position = |(line, column)| Position { line, column };
            let within = Some(Span { start: position(start), end: position(end) });
            found(text, &Query { within, ..plain("one") }).unwrap()
        };
        assert_eq!(within((0, 0), (0, 3)), [[0, 0, 0, 3]]);
        assert_eq!(within((0, 3), (0, 0)), [[0, 0, 0, 3]]);
        assert_eq!(within((0, 1), (0, 7)), [[0; 4]; 0]);
        assert_eq!(within((0, 5), (1, 0)), [[0, 0, 0, 3]]);
        assert_eq!(within((1, 5), (9, 9)), [[1, 0, 1, 3], [2, 0, 2, 3]]);
        assert_eq!(within((9, 9), (u32::MAX, u32::MAX)), [[0; 4]; 0]);
    }

    #[test]
    fn folded_characters_of_other_lengths_do_not_move_matches() {
        // The Kelvin sign has three bytes, and its small letter has one.
        assert_eq!(found("\u{212a}\u{212a}xK ẞßx", &plain("X")).unwrap(), [[0, 2, 0, 3], [0, 7, 0, 8]]);
        assert_eq!(found("ẞa\u{212a}", &plain("ßAk")).unwrap(), [[0, 0, 0, 3]]);
    }

    /// Whether a round of a repeat may end depends on where it started, not only on where it is.
    #[test]
    fn a_round_that_has_not_moved_yet_says_nothing_about_one_that_has() {
        let text = "a".repeat(300);
        for pattern in ["(?:\\w*?)+", "(?:\\s|\\w*?)+", "(?:a*?)*", "(?:(?:a??)*?)+$", "(?:b|\\w??){2,}"] {
            assert_eq!(found(&text, &regex(pattern)), Ok(vec![[0, 0, 0, 300]]), "{pattern}");
        }
        let with = |pattern: &str, text: &str| {
            let limits = Limits { patience: 0, ..Limits::USUAL };
            find_with(&Text::new(text), &regex(pattern), &AtomicBool::new(false), limits)
                .map(|found| at(&found))
        };
        assert_eq!(with("(é*?){2,}", "ééé"), Ok(vec![[0, 0, 0, 3]]));
        assert_eq!(with("(\\w*?)+(?:A?.)", "aab"), Ok(vec![[0, 0, 0, 3]]));
        assert_eq!(with("(?:bb|A*?)*", "aabba"), Ok(vec![[0, 0, 0, 5]]));
        assert_eq!(with("(?<=^(?:a*?)+)b", "aab"), Ok(vec![[0, 2, 0, 3]]));
    }

    /// Noting what failed must not change what is found.
    #[test]
    fn memory_changes_nothing() {
        struct Random(u32);
        impl Random {
            fn below(&mut self, limit: usize) -> usize {
                self.0 ^= self.0 << 13;
                self.0 ^= self.0 >> 17;
                self.0 ^= self.0 << 5;
                self.0 as usize % limit
            }

            fn of(&mut self, list: &[&'static str]) -> &'static str {
                list[self.below(list.len())]
            }

            /// Groups within groups, most of which are repeated and can be empty.
            fn pattern(&mut self, depth: usize) -> String {
                let mut all = String::new();
                for n in 0..1 + self.below(3) {
                    if n > 0 && self.below(3) == 0 {
                        all += "|";
                    }
                    let open = ["(?:", "(?:", "(", "(?=", "(?!", "(?<=", "(?<!"];
                    let kind = self.below(open.len() + 3);
                    if depth > 0 && kind < open.len() {
                        all += &format!("{}{})", open[kind], self.pattern(depth - 1));
                        if kind > 2 {
                            continue;
                        }
                    } else {
                        all += self.of(&["a", "a", "b", ".", "[ab]", "\\w", "\\W", "", "\\b", "^", "$"]);
                        if all.is_empty() || all.ends_with(['b', '^', '$', '|', '(', ')', '?', '=', '!', '<'])
                        {
                            continue;
                        }
                    }
                    all += self.of(&["", "", "*", "+", "?", "*?", "+?", "??", "{2,}", "{2,}?", "{0,2}?"]);
                }
                all
            }
        }
        let mut random = Random(1);
        let (mut valid, mut matches, mut noted) = (0, 0, 0);
        for _ in 0..30_000 {
            let pattern = random.pattern(3);
            let text: String =
                (0..random.below(16)).map(|_| random.of(&["a", "b", "a", "a", "\n", "é"])).collect();
            let search = |patience| {
                find_with(
                    &Text::new(text.as_str()),
                    &Query { case: true, ..regex(&pattern) },
                    &AtomicBool::new(false),
                    Limits { patience, steps: 20_000, ..Limits::USUAL },
                )
            };
            let (with, without) = (search(0), search(u64::MAX));
            // Without memory, some take for ever.
            if without == Err(BadPattern::TooCostly) {
                noted += usize::from(with.is_ok());
                continue;
            }
            assert_eq!(with, without, "{pattern} in {text:?}");
            valid += usize::from(with.is_ok());
            matches += with.map_or(0, |found| found.len());
        }
        assert!(valid > 20_000 && matches > 40_000 && noted > 50, "{valid} {matches} {noted}");
    }

    #[test]
    fn patterns_that_explode_elsewhere_give_an_answer() {
        let text = "a".repeat(5_000);
        for pattern in [
            "(a+)+b",
            "(a|a)*b",
            "(a*)*b",
            "(?:a?){30}b",
            ".*.*.*=.*",
            "(?=(?:a+)+b)",
            "(?<=b(?:a+)+)c",
            "(?:a|aa)+$b",
            "(?:a*?)*b",
            "(?:(?:a??)*?)*b",
            "(?:(?:(?:a?b?)*c?)*d?)*$b",
        ] {
            assert_eq!(found(&text, &regex(pattern)), Ok(vec![]), "{pattern}");
        }
        assert_eq!(found(&text, &regex("(a+)+$")).unwrap().len(), 1);
    }

    #[test]
    fn too_much_work_is_refused() {
        let few = Limits {
            steps: 2_000_000,
            waiting: 100_000,
            failed: 1 << 24,
            instructions: 50_000,
            patience: 200,
        };
        let text = Text::new("a".repeat(200_000));
        let mut refused = 0;
        // Back references cannot be noted, some of these fill the memory, and some are too long.
        for pattern in [
            "(a*)*\\1b",
            "(a+)+\\1\\1b",
            "(?:(a)|b)*c",
            "(?:a|b)*c",
            "(?=(?:(a)|b)*)\\1",
            "(?=.*).",
            "(?:(?:(?:a?b?){1000}){1000}){1000}",
            "(?:a{0,1000}b){1000}",
            "(?:(?:){1000000000}){1000000000}",
            "((((a*)*)*)*)*b",
            "(?:a??){99999}b",
            "a{4294967296}",
        ] {
            let result = find_with(&text, &regex(pattern), &AtomicBool::new(false), few);
            assert_ne!(result, Err(BadPattern::Syntax), "{pattern}");
            refused += usize::from(result.is_err());
        }
        assert!(refused >= 5, "{refused}");
        assert_eq!(
            find_with(&text, &regex("(a+)+\\1\\1b"), &AtomicBool::new(false), few),
            Err(BadPattern::TooCostly)
        );
    }

    /// Reading a pattern takes time too, before there is anything to search.
    #[test]
    fn a_search_that_is_already_cancelled_finds_nothing() {
        for query in [plain("a"), regex("a"), regex("[\\p{sc=Zzzz}a]")] {
            assert_eq!(find(&Text::new("a"), &query, &AtomicBool::new(true)), Ok(vec![]), "{query:?}");
        }
        let many: String =
            (0..290).map(|n| format!("[\\p{{sc=Zzzz}}{}]?", char::from_u32(0x100 + n).unwrap())).collect();
        let start = Instant::now();
        assert!(found("a", &regex(&many)).is_ok());
        let took = start.elapsed();
        assert!(took < Duration::from_secs(5), "{took:?}");
    }

    #[test]
    fn a_search_can_be_cancelled() {
        let text = Text::new("a".repeat(1_000_000));
        let cancel = Arc::new(AtomicBool::new(false));
        let worker = std::thread::spawn({
            let cancel = cancel.clone();
            move || {
                std::thread::sleep(Duration::from_millis(50));
                cancel.store(true, Ordering::Relaxed);
                Instant::now()
            }
        });
        // It would take far longer.
        let result = find_with(
            &text,
            &regex("(a*)\\1b"),
            &cancel,
            Limits { steps: u64::MAX, waiting: 1 << 20, ..Limits::USUAL },
        );
        let end = Instant::now();
        assert_eq!(result, Ok(vec![]));
        let took = end.saturating_duration_since(worker.join().unwrap());
        assert!(took < Duration::from_millis(500), "{took:?}");
    }
}
