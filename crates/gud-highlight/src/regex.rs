//! JavaScript's regular expressions on the `regex` crates.
//!
//! The syntax looks alike, but the same text can mean something else: `\w` and
//! `\b` know only ASCII in JavaScript, `{` may stand for itself, and without
//! the `u` flag a character beyond U+FFFF counts as two. So every pattern is
//! read and written again, with each class as an explicit list of ranges.

use std::fmt::Write;
use std::sync::OnceLock;

/// Steps back `fancy-regex` may take in one search. Real code needs a few
/// hundred; a line made to be slow gives up here and is shown plain.
const BACKTRACK_LIMIT: usize = 50_000;
/// For the automaton of one pattern, which the `regex` crates build as they
/// search. Patterns that outgrow it are still right, only slower.
const CACHE_LIMIT: usize = 512 * 1024;
const SIZE_LIMIT: usize = 4 * 1024 * 1024;

/// The first of the characters that stand for halves of others, see [`halves`].
/// Lines with halves have no other character from up there.
const HALF: u32 = 0xF0000;
const SURROGATES: (u32, u32) = (0xD800, 0xDFFF);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub ignore_case: bool,
    /// JavaScript's `u`: matches characters instead of their UTF-16 halves.
    pub unicode: bool,
}

/// Start and end of each group; `None` for one that took no part.
pub type Groups = Vec<Option<(usize, usize)>>;

/// The search was given up: too many steps.
#[derive(Debug, PartialEq, Eq)]
pub struct GaveUp;

/// A pattern that is compiled when it is first needed. Most rules of most
/// grammars never are.
#[derive(Debug)]
pub struct Pattern {
    source: String,
    flags: Flags,
    compiled: OnceLock<Result<Compiled, String>>,
}

#[derive(Debug)]
struct Compiled {
    engine: Engine,
    /// Groups that are empty and only mark where the match ends, see [`Reader::ahead`].
    marks: Vec<usize>,
}

#[derive(Debug)]
enum Engine {
    /// Linear in the length of the text, whatever the pattern.
    Plain(regex::Regex),
    /// With look-around.
    Fancy(Box<fancy_regex::Regex>),
}

impl Pattern {
    pub fn new(source: String, flags: Flags) -> Pattern {
        Pattern { source, flags, compiled: OnceLock::new() }
    }

    fn compiled(&self) -> Result<&Compiled, &str> {
        let compiled = self.compiled.get_or_init(|| compile(&self.source, self.flags));
        compiled.as_ref().map_err(String::as_str)
    }

    pub fn is_compiled(&self) -> bool {
        self.compiled.get().is_some()
    }

    /// Compiles now what the first search would.
    pub fn prepare(&self) {
        // A pattern that cannot be compiled says so when it is used.
        let _ = self.compiled();
    }

    /// The reason when the pattern cannot be compiled.
    #[cfg(test)]
    pub fn check(&self) -> Result<(), String> {
        self.compiled().map(|_| ()).map_err(|reason| format!("{}: {reason}", self.source))
    }

    pub fn find(&self, text: &str) -> Result<Option<(usize, usize)>, GaveUp> {
        let compiled = self.compiled().map_err(|_| GaveUp)?;
        if !compiled.marks.is_empty() {
            return Ok(self.groups(text)?.and_then(|groups| groups.first().copied().flatten()));
        }
        Ok(match &compiled.engine {
            Engine::Plain(regex) => regex.find(text).map(|found| (found.start(), found.end())),
            Engine::Fancy(regex) => {
                regex.find(text).map_err(|_| GaveUp)?.map(|found| (found.start(), found.end()))
            }
        })
    }

    pub fn groups(&self, text: &str) -> Result<Option<Groups>, GaveUp> {
        let compiled = self.compiled().map_err(|_| GaveUp)?;
        let found: Option<Groups> = match &compiled.engine {
            Engine::Plain(regex) => regex
                .captures(text)
                .map(|found| found.iter().map(|group| group.map(|it| (it.start(), it.end()))).collect()),
            Engine::Fancy(regex) => regex
                .captures(text)
                .map_err(|_| GaveUp)?
                .map(|found| found.iter().map(|group| group.map(|it| (it.start(), it.end()))).collect()),
        };
        Ok(found.map(|mut groups| {
            for &mark in compiled.marks.iter().rev() {
                if mark >= groups.len() {
                    continue;
                }
                if let (Some((_, end)), Some(Some(all))) = (groups.remove(mark), groups.first_mut()) {
                    all.1 = end;
                }
            }
            groups
        }))
    }
}

fn compile(source: &str, flags: Flags) -> Result<Compiled, String> {
    #[cfg(test)]
    held::compiles(held::Kind::Pattern);
    let plain = translate(source, flags, false)?;
    if !plain.looks_around {
        let built =
            regex::RegexBuilder::new(&plain.out).size_limit(SIZE_LIMIT).dfa_size_limit(CACHE_LIMIT).build();
        let engine = Engine::Plain(built.map_err(|error| error.to_string())?);
        return Ok(Compiled { engine, marks: plain.marks });
    }
    let fancy = translate(source, flags, true)?;
    let built = fancy_regex::RegexBuilder::new(&fancy.out)
        .backtrack_limit(BACKTRACK_LIMIT)
        .delegate_size_limit(SIZE_LIMIT)
        .delegate_dfa_size_limit(CACHE_LIMIT)
        .build();
    let engine = Engine::Fancy(Box::new(built.map_err(|error| error.to_string())?));
    Ok(Compiled { engine, marks: fancy.marks })
}

/// Writes `text` so that a pattern matches it and nothing else.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if r"\{}*+?|^$.[]()".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Puts two characters in the place of every one that has two halves in UTF-16,
/// because that is what JavaScript matches without the `u` flag. `None` when
/// the line has no such character.
pub fn halves(line: &str) -> Option<String> {
    // In UTF-8 they are the ones of four bytes.
    if !line.bytes().any(|byte| byte >= 0xF0) {
        return None;
    }
    let mut out = String::with_capacity(line.len() + line.len() / 2);
    for c in line.chars() {
        let mut units = [0; 2];
        match c.encode_utf16(&mut units) {
            [high, low] => out.extend([half(u32::from(*high)), half(u32::from(*low))]),
            _ => out.push(c),
        }
    }
    Some(out)
}

fn half(unit: u32) -> char {
    char::from_u32(unit - SURROGATES.0 + HALF).unwrap_or(char::REPLACEMENT_CHARACTER)
}

/// A set of characters as sorted ranges that do not touch, ends included.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Set(Vec<(u32, u32)>);

impl Set {
    fn of(ranges: &[(u32, u32)]) -> Set {
        Set(ranges.to_vec()).tidied()
    }

    fn tidied(mut self) -> Set {
        self.0.sort_unstable();
        let mut out: Vec<(u32, u32)> = Vec::with_capacity(self.0.len());
        for (from, to) in self.0 {
            match out.last_mut() {
                Some(last) if from <= last.1.saturating_add(1) => last.1 = last.1.max(to),
                _ => out.push((from, to)),
            }
        }
        Set(out)
    }

    fn without(&self, max: u32) -> Set {
        let mut out = Vec::new();
        let mut next = 0;
        for &(from, to) in &self.0 {
            if from > next {
                out.push((next, from - 1));
            }
            next = to + 1;
        }
        if next <= max {
            out.push((next, max));
        }
        Set(out)
    }

    /// JavaScript compares upper case without the `u` flag, and never takes a
    /// letter outside ASCII for one inside.
    fn with_other_case(self) -> Set {
        let mut out = self.0.clone();
        for &(from, to) in &self.0 {
            for c in from..=to {
                let Some(c) = char::from_u32(c) else { continue };
                if c.is_ascii() {
                    if c.is_ascii_alphabetic() {
                        let other = u32::from(c) ^ 0x20;
                        out.push((other, other));
                    }
                    continue;
                }
                let upper = canonical(c);
                for other in [upper, single(upper.to_lowercase(), upper), single(c.to_lowercase(), c)] {
                    if other != c && canonical(other) == upper {
                        out.push((u32::from(other), u32::from(other)));
                    }
                }
            }
        }
        Set(out).tidied()
    }

    /// Moves the halves to where [`halves`] puts them.
    fn with_halves_moved(mut self) -> Set {
        let mut moved = Vec::new();
        for &(from, to) in &self.0 {
            let (from, to) = (from.max(SURROGATES.0), to.min(SURROGATES.1));
            if from <= to {
                moved.push((from - SURROGATES.0 + HALF, to - SURROGATES.0 + HALF));
            }
        }
        self.0.extend(moved);
        self
    }

    /// `more` is what only the `regex` crates know the characters of.
    fn write(&self, more: &str, out: &mut String) {
        out.push('[');
        out.push_str(more);
        for &(from, to) in &self.0 {
            // No character is a surrogate in Rust.
            let from = if (SURROGATES.0..=SURROGATES.1).contains(&from) { SURROGATES.1 + 1 } else { from };
            let to = if (SURROGATES.0..=SURROGATES.1).contains(&to) { SURROGATES.0 - 1 } else { to };
            if from > to {
                continue;
            }
            write_character(out, from);
            if to > from {
                out.push('-');
                write_character(out, to);
            }
        }
        out.push(']');
    }
}

fn single(mut cased: impl Iterator<Item = char>, otherwise: char) -> char {
    match (cased.next(), cased.next()) {
        (Some(c), None) => c,
        _ => otherwise,
    }
}

fn canonical(c: char) -> char {
    let upper = single(c.to_uppercase(), c);
    if upper.is_ascii() && !c.is_ascii() || (upper > '\u{FFFF}') != (c > '\u{FFFF}') {
        c
    } else {
        upper
    }
}

fn write_character(out: &mut String, c: u32) {
    match char::from_u32(c) {
        Some(c) if c.is_ascii_alphanumeric() => out.push(c),
        // Writing to a String does not fail.
        _ => drop(write!(out, "\\x{{{c:X}}}")),
    }
}

const DIGIT: &[(u32, u32)] = &[(0x30, 0x39)];
const WORD: &[(u32, u32)] = &[(0x30, 0x39), (0x41, 0x5A), (0x5F, 0x5F), (0x61, 0x7A)];
const BLANK: &[(u32, u32)] = &[
    (0x09, 0x0D),
    (0x20, 0x20),
    (0xA0, 0xA0),
    (0x1680, 0x1680),
    (0x2000, 0x200A),
    (0x2028, 0x2029),
    (0x202F, 0x202F),
    (0x205F, 0x205F),
    (0x3000, 0x3000),
    (0xFEFF, 0xFEFF),
];
const LINE_END: &[(u32, u32)] = &[(0x0A, 0x0A), (0x0D, 0x0D), (0x2028, 0x2029)];

/// What an escape stands for.
enum Escape {
    Character(u32),
    Set(Set),
    /// `\p{…}`, passed on as it is.
    Property(String),
    Boundary(bool),
}

struct Reader<'a> {
    left: std::iter::Peekable<std::str::Chars<'a>>,
    flags: Flags,
    /// Whether to write for `fancy-regex`.
    fancy: bool,
    /// Whether only that will do.
    looks_around: bool,
    /// The groups that are open: whether each takes part in the numbering.
    open: Vec<bool>,
    groups: usize,
    marks: Vec<usize>,
    out: String,
}

fn translate(source: &str, flags: Flags, fancy: bool) -> Result<Reader<'_>, String> {
    let mut reader = Reader {
        left: source.chars().peekable(),
        flags,
        fancy,
        looks_around: false,
        open: Vec::new(),
        groups: 0,
        marks: Vec::new(),
        out: String::with_capacity(source.len() * 2),
    };
    while let Some(c) = reader.left.next() {
        reader.one(c)?;
    }
    Ok(reader)
}

/// Goes on to the bracket that closes the current group. `false` at the end.
fn skip_group(left: &mut std::iter::Peekable<std::str::Chars>) -> bool {
    let (mut depth, mut in_class) = (0, false);
    while let Some(c) = left.next() {
        match c {
            '\\' => drop(left.next()),
            ']' => in_class = false,
            _ if in_class => {}
            '[' => in_class = true,
            '(' => depth += 1,
            ')' if depth == 0 => return true,
            ')' => depth -= 1,
            _ => {}
        }
    }
    false
}

impl Reader<'_> {
    fn max(&self) -> u32 {
        if self.flags.unicode {
            0x10FFFF
        } else {
            0xFFFF
        }
    }

    fn one(&mut self, c: char) -> Result<(), String> {
        match c {
            '\\' => match self.escape(false)? {
                Escape::Character(c) => self.character(c),
                Escape::Set(set) => self.set(set, ""),
                Escape::Property(name) => self.out.push_str(&name),
                Escape::Boundary(at) => self.boundary(at),
            },
            '[' => {
                let (set, properties) = self.class()?;
                self.set(set, &properties);
            }
            '.' => self.set(Set::of(LINE_END).without(self.max()), ""),
            '^' => self.out.push_str("\\A"),
            '$' => self.out.push_str("\\z"),
            '(' => self.group()?,
            ')' => {
                self.open.pop();
                self.out.push(c);
            }
            '|' | '*' | '+' | '?' => self.out.push(c),
            '{' => {
                let ahead: String = self.left.clone().take_while(|&c| c != '}').take(12).collect();
                let closed = self.left.clone().nth(ahead.chars().count()) == Some('}');
                let (least, most) = ahead.split_once(',').unwrap_or((&ahead, ""));
                let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
                if closed && !least.is_empty() && digits(least) && digits(most) {
                    self.out.push('{');
                    self.out.push_str(&ahead);
                    self.out.push('}');
                    self.left.by_ref().take(ahead.len() + 1).for_each(drop);
                } else {
                    self.character(u32::from(c));
                }
            }
            _ => self.character(u32::from(c)),
        }
        Ok(())
    }

    fn group(&mut self) -> Result<(), String> {
        if self.left.next_if_eq(&'?').is_none() {
            self.groups += 1;
            self.open.push(true);
            self.out.push('(');
            return Ok(());
        }
        match self.left.next() {
            Some(':') => self.out.push_str("(?:"),
            Some('=') if self.ahead_is_last() => {
                self.groups += 1;
                self.marks.push(self.groups);
                self.out.push_str("()(?:");
            }
            Some(kind @ ('=' | '!')) => {
                self.looks_around = true;
                self.out.push_str("(?");
                self.out.push(kind);
            }
            // Looking back and named groups: no grammar has them.
            _ => return Err("a kind of group that is not supported".into()),
        }
        self.open.push(false);
        Ok(())
    }

    /// Whether nothing follows after looking ahead here, inside `(?=`. Then the
    /// text ahead can be matched like the rest, with an empty group to mark
    /// where the match really ends, and the pattern needs no backtracking.
    fn ahead_is_last(&self) -> bool {
        let mut left = self.left.clone();
        if !skip_group(&mut left) {
            return false;
        }
        for &numbered in self.open.iter().rev() {
            let closed = match left.peek() {
                Some(')') => left.next().is_some(),
                // The other branches are no concern of this one.
                Some('|') => skip_group(&mut left),
                _ => false,
            };
            if !closed || numbered || matches!(left.peek(), Some('*' | '+' | '?' | '{')) {
                return false;
            }
        }
        matches!(left.peek(), None | Some('|'))
    }

    fn character(&mut self, c: u32) {
        let set = Set(vec![(c, c)]);
        let set = if self.flags.ignore_case { set.with_other_case() } else { set };
        match set.0.as_slice() {
            [(c, to)] if c == to && !(SURROGATES.0..=SURROGATES.1).contains(c) => {
                write_character(&mut self.out, *c)
            }
            _ => self.set(set, ""),
        }
    }

    fn set(&mut self, set: Set, properties: &str) {
        let set = if self.flags.unicode { set } else { set.with_halves_moved() };
        set.write(properties, &mut self.out);
    }

    /// Between a letter, digit or underscore of ASCII and anything else.
    fn boundary(&mut self, at: bool) {
        self.out.push_str(match (self.fancy, at) {
            (false, true) => r"(?-u:\b)",
            (false, false) => r"(?-u:\B)",
            // Its own `\b` knows the letters of all scripts.
            (true, true) => "(?:(?<=[0-9A-Z_a-z])(?![0-9A-Z_a-z])|(?<![0-9A-Z_a-z])(?=[0-9A-Z_a-z]))",
            (true, false) => "(?:(?<=[0-9A-Z_a-z])(?=[0-9A-Z_a-z])|(?<![0-9A-Z_a-z])(?![0-9A-Z_a-z]))",
        });
    }

    fn hex(&mut self, digits: usize) -> Option<u32> {
        let text: String = self.left.clone().take(digits).collect();
        if text.len() != digits || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        self.left.by_ref().take(digits).for_each(drop);
        u32::from_str_radix(&text, 16).ok()
    }

    /// After a backslash.
    fn escape(&mut self, in_class: bool) -> Result<Escape, String> {
        let Some(c) = self.left.next() else { return Err("ends with a backslash".into()) };
        let max = self.max();
        Ok(match c {
            'd' => Escape::Set(Set::of(DIGIT)),
            'D' => Escape::Set(Set::of(DIGIT).without(max)),
            'w' => Escape::Set(Set::of(WORD)),
            'W' => Escape::Set(Set::of(WORD).without(max)),
            's' => Escape::Set(Set::of(BLANK)),
            'S' => Escape::Set(Set::of(BLANK).without(max)),
            'b' if in_class => Escape::Character(8),
            'b' => Escape::Boundary(true),
            'B' if !in_class => Escape::Boundary(false),
            't' => Escape::Character(9),
            'n' => Escape::Character(10),
            'v' => Escape::Character(11),
            'f' => Escape::Character(12),
            'r' => Escape::Character(13),
            '0' => Escape::Character(0),
            '1'..='9' => return Err("a reference to a group".into()),
            // Without its digits the letter stands for itself.
            'x' => Escape::Character(self.hex(2).unwrap_or(u32::from('x'))),
            'u' => Escape::Character(self.hex(4).unwrap_or(u32::from('u'))),
            'p' if self.flags.unicode => {
                let name: String = self.left.by_ref().take_while(|&c| c != '}').collect();
                Escape::Property(format!("\\p{name}}}"))
            }
            'c' | 'k' | 'p' | 'P' => return Err(format!("\\{c}")),
            _ => Escape::Character(u32::from(c)),
        })
    }

    /// After the opening bracket: the characters, and properties like `\p{…}`.
    fn class(&mut self) -> Result<(Set, String), String> {
        let negated = self.left.next_if_eq(&'^').is_some();
        let mut ranges = Vec::new();
        let mut properties = String::new();
        while let Some(from) = self.member()? {
            // A dash is a range only between two characters.
            let mut ahead = self.left.clone();
            let dash = ahead.next() == Some('-') && !matches!(ahead.next(), None | Some(']'));
            let mut members = vec![from];
            if dash {
                self.left.next();
                members.push(Escape::Character(u32::from('-')));
                members.push(self.member()?.ok_or("a class that does not end")?);
            }
            if let [Escape::Character(from), _, Escape::Character(to)] = members.as_slice() {
                if from > to {
                    return Err("a range that runs backwards".into());
                }
                ranges.push((*from, *to));
                continue;
            }
            for member in members {
                match member {
                    Escape::Character(c) => ranges.push((c, c)),
                    Escape::Set(set) => ranges.extend(set.0),
                    Escape::Property(name) => properties.push_str(&name),
                    Escape::Boundary(_) => return Err("not possible in a class".into()),
                }
            }
        }
        let set = Set(ranges).tidied();
        let set = if self.flags.ignore_case { set.with_other_case() } else { set };
        if negated && !properties.is_empty() || !negated && set.0.is_empty() && properties.is_empty() {
            return Err("a class that is not supported".into());
        }
        Ok((if negated { set.without(self.max()) } else { set }, properties))
    }

    /// One member of a class, `None` at the end.
    fn member(&mut self) -> Result<Option<Escape>, String> {
        match self.left.next() {
            None => Err("a class that does not end".into()),
            Some(']') => Ok(None),
            Some('\\') => self.escape(true).map(Some),
            Some(c) => Ok(Some(Escape::Character(u32::from(c)))),
        }
    }
}

/// Lets a test decide how long compiling takes.
#[cfg(test)]
pub mod held {
    use std::cell::Cell;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Kind {
        Grammar,
        Pattern,
    }

    type Held = Option<(Kind, Box<dyn FnOnce()>)>;
    thread_local!(static HELD: Cell<Held> = const { Cell::new(None) });

    /// Does something when this thread next compiles one of that kind.
    pub fn hold(kind: Kind, run: impl FnOnce() + 'static) {
        HELD.set(Some((kind, Box::new(run))));
    }

    /// Whether what `hold` was given is still to be done.
    pub fn waits() -> bool {
        let held = HELD.take();
        let waits = held.is_some();
        HELD.set(held);
        waits
    }

    pub fn compiles(kind: Kind) {
        match HELD.take() {
            Some((wanted, run)) if wanted == kind => run(),
            held => HELD.set(held),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Flags = Flags { ignore_case: false, unicode: false };
    const IGNORE_CASE: Flags = Flags { ignore_case: true, unicode: false };
    const UNICODE: Flags = Flags { ignore_case: false, unicode: true };

    fn found(source: &str, flags: Flags, text: &str) -> Option<String> {
        let pattern = Pattern::new(source.into(), flags);
        pattern.check().unwrap();
        let text = if flags.unicode { None } else { halves(text) }.unwrap_or_else(|| text.into());
        pattern.find(&text).unwrap().map(|(from, to)| text[from..to].to_string())
    }

    #[test]
    fn classes_know_what_they_know_in_javascript() {
        assert_eq!(found(r"\w+", PLAIN, "né").as_deref(), Some("n"));
        assert_eq!(found(r"\d", PLAIN, "٣"), None);
        assert_eq!(found(r"\s", PLAIN, "\u{85}"), None);
        assert_eq!(found(r"\s", PLAIN, "\u{feff}").as_deref(), Some("\u{feff}"));
        assert_eq!(found(r".+", PLAIN, "a\u{2028}b").as_deref(), Some("a"));
        assert_eq!(found(r"[^\W\d]+", PLAIN, "12ab3").as_deref(), Some("ab"));
        assert_eq!(found(r"[^]+", PLAIN, "a\n").as_deref(), Some("a\n"));
        assert_eq!(found(r"[\w-$]+", PLAIN, "%a-$").as_deref(), Some("a-$"));
        assert_eq!(found(r"[a&&b[~~]+", PLAIN, "x[&~").as_deref(), Some("[&~"));
        assert_eq!(found(r"\bé", PLAIN, "aé").as_deref(), Some("é"));
        assert_eq!(found(r"\bé(?!x)", PLAIN, "aé").as_deref(), Some("é"));
        assert_eq!(found(r"a\B(?=b)", PLAIN, "ab").as_deref(), Some("a"));
    }

    #[test]
    fn signs_stand_for_themselves_where_javascript_lets_them() {
        assert_eq!(found(r"a{", PLAIN, "a{").as_deref(), Some("a{"));
        assert_eq!(found(r"{,3}", PLAIN, "{,3}").as_deref(), Some("{,3}"));
        assert_eq!(found(r"a{2}}", PLAIN, "aa}").as_deref(), Some("aa}"));
        assert_eq!(found(r"a{2,}b{1,2}", PLAIN, "aaabb").as_deref(), Some("aaabb"));
        assert_eq!(found(r"\<\/\-\#]", PLAIN, "</-#]").as_deref(), Some("</-#]"));
        assert_eq!(found(r"\u00e9\x41\q", PLAIN, "éAq").as_deref(), Some("éAq"));
        assert_eq!(found(r"a$", PLAIN, "a\n"), None);
    }

    #[test]
    fn case_is_ignored_as_in_javascript() {
        assert_eq!(found(r"select|[k-m]+", IGNORE_CASE, "SeLeCt").as_deref(), Some("SeLeCt"));
        assert_eq!(found(r"[^a-z]", IGNORE_CASE, "Az"), None);
        // The Kelvin sign and the long s are not k and s without the `u` flag.
        assert_eq!(found(r"[ks]|k|s", IGNORE_CASE, "\u{212a}\u{17f}"), None);
        assert_eq!(found(r"é", IGNORE_CASE, "É").as_deref(), Some("É"));
        assert_eq!(found(r"[σ]+", IGNORE_CASE, "Σσ").as_deref(), Some("Σσ"));
    }

    #[test]
    fn a_character_beyond_ffff_has_two_halves() {
        assert_eq!(found(r"^'.'", PLAIN, "'😀'"), None);
        assert!(found(r"^'..'", PLAIN, "'😀'").is_some());
        assert!(found(r"^'[^']{2}'", PLAIN, "'😀'").is_some());
        assert!(found(r"[\ud800-\udbff][\udc00-\udfff]", PLAIN, "😀").is_some());
        assert_eq!(found(r"^'.'", UNICODE, "'😀'").as_deref(), Some("'😀'"));
        assert_eq!(found(r"[_\u0061-\uffff]+", PLAIN, "\u{e0a0}").as_deref(), Some("\u{e0a0}"));
        assert_eq!(found(r"\p{XID_Start}+", UNICODE, "1é").as_deref(), Some("é"));
        assert_eq!(found(r"[_\p{XID_Start}-]+", UNICODE, "1_é-").as_deref(), Some("_é-"));
    }

    #[test]
    fn looking_ahead_at_the_end_needs_no_backtracking() {
        let check = |source: &str, text: &str, expected: Option<&str>, plain: bool| {
            assert_eq!(found(source, PLAIN, text).as_deref(), expected, "{source}");
            let engine = compile(source, PLAIN).unwrap().engine;
            assert_eq!(matches!(engine, Engine::Plain(_)), plain, "{source}");
        };
        check("^(?:a+(?=b))", "aab", Some("aa"), true);
        check("^(?:a+?(?=(b)|$))", "aa", Some("aa"), true);
        check("^(?:(?:a(?=[)b])|c)|d)", "ab", Some("a"), true);
        check("^(?:(?:a(?=b)|c)|d)", "ca", Some("c"), true);
        check("(?=b)", "ab", Some(""), true);
        check("^(?:a(?=b)b)", "ab", Some("ab"), false);
        check("^(?:(?:a(?=b|a))+)", "aab", Some("aa"), false);
        check("^(a(?=b))", "ab", Some("a"), false);
        check("^(?:a(?!b))", "ab", None, false);
        let groups = Pattern::new("^(?:(x)(y)(?=(z)))".into(), PLAIN).groups("xyz").unwrap().unwrap();
        assert_eq!(groups, [Some((0, 2)), Some((0, 1)), Some((1, 2)), Some((2, 3))]);
    }

    #[test]
    fn escaped_text_matches_itself() {
        for text in ["a.b", "$x", "é-1 [2]", "\\n", "{,}", "#a/b", "a\tb"] {
            assert_eq!(found(&format!("^{}$", escape(text)), PLAIN, text).as_deref(), Some(text));
        }
    }

    #[test]
    fn a_search_that_takes_too_long_is_given_up() {
        let pattern = Pattern::new("^(?:(?:a|a(?=.))+)+$".into(), PLAIN);
        pattern.check().unwrap();
        assert_eq!(pattern.find(&format!("{}b", "a".repeat(5000))), Err(GaveUp));
        assert!(Pattern::new("a(".into(), PLAIN).check().is_err());
        assert_eq!(Pattern::new("a(".into(), PLAIN).find("a"), Err(GaveUp));
    }
}
