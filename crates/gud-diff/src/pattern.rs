//! Regular expressions as JavaScript reads them with the flags `u` and, if
//! asked for, `i` and `m`. No crate has the same syntax and meaning, and the
//! ones with look-around cannot be interrupted.
use crate::properties;
use regex_syntax::hir::{Class, ClassUnicode, ClassUnicodeRange, HirKind};
use std::{
    collections::HashMap,
    ops::Range,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        OnceLock,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadPattern {
    /// JavaScript refuses it too.
    Syntax,
    /// It is too long, or this text would take too long to search.
    TooCostly,
}

/// Longer patterns are refused, and so are deeper ones: reading them is recursive.
const LONGEST: usize = 5_000;
const DEEPEST: u32 = 100;
pub const FOREVER: u32 = u32::MAX;

#[derive(Debug)]
pub enum Node {
    Empty,
    Char(Rc<Set>),
    All(Vec<Node>),
    Any(Vec<Node>),
    Group(u32, Box<Node>),
    Look {
        ahead: bool,
        negative: bool,
        node: Box<Node>,
    },
    At(Place),
    /// What one of these groups found. More than one group can have the same name.
    Again {
        groups: Rc<[u32]>,
        fold: bool,
    },
    /// `inside` are the groups within, which each round forgets.
    Repeat {
        node: Box<Node>,
        least: u32,
        most: u32,
        greedy: bool,
        inside: Range<u32>,
    },
}

#[derive(Clone, Debug)]
pub enum Place {
    Start {
        of_line: bool,
    },
    End {
        of_line: bool,
    },
    /// At the edge of a word made of these characters, or not at one.
    Edge {
        word: Rc<Set>,
        negative: bool,
    },
}

/// A set of characters.
#[derive(Debug, PartialEq, Eq)]
pub struct Set {
    ascii: u128,
    /// All ranges, in order.
    ranges: Box<[(char, char)]>,
}

impl Set {
    fn new(class: &ClassUnicode) -> Set {
        let ranges: Box<[_]> = class.iter().map(|range| (range.start(), range.end())).collect();
        let mut set = Set { ascii: 0, ranges };
        set.ascii = (0..128u8).filter(|&byte| set.search(byte.into())).fold(0, |all, byte| all | 1 << byte);
        set
    }

    pub fn has(&self, char: char) -> bool {
        if char.is_ascii() {
            self.ascii >> char as u32 & 1 == 1
        } else {
            self.search(char)
        }
    }

    pub fn has_ascii(&self, byte: u8) -> bool {
        self.has(byte.into())
    }

    pub fn is_only_ascii(&self) -> bool {
        self.ranges.last().is_none_or(|last| last.1.is_ascii())
    }

    fn search(&self, char: char) -> bool {
        let after = self.ranges.partition_point(|range| range.1 < char);
        self.ranges.get(after).is_some_and(|range| range.0 <= char)
    }
}

pub fn is_line_end(char: char) -> bool {
    matches!(char, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// The character that stands for all that are the same but for their case.
pub fn folded(char: char) -> char {
    if char.is_ascii() {
        return char.to_ascii_lowercase();
    }
    let mut class = ClassUnicode::new([ClassUnicodeRange::new(char, char)]);
    let _ = class.try_case_fold_simple();
    class.iter().next().map_or(char, |first| first.start().to_ascii_lowercase())
}

#[derive(Debug)]
pub struct Pattern {
    pub node: Node,
    /// Whether it refers to what a group found.
    pub refers: bool,
    pub groups: u32,
}

/// When cancelled, the result says nothing about the pattern.
pub fn read<'a>(
    pattern: &'a str,
    fold: bool,
    lines: bool,
    cancel: &'a AtomicBool,
) -> Result<Pattern, BadPattern> {
    if pattern.len() > LONGEST {
        return Err(BadPattern::TooCostly);
    }
    let mut reader = Reader {
        rest: pattern,
        flags: Flags { fold, lines, dot_all: false },
        depth: 0,
        groups: 0,
        names: HashMap::new(),
        known: None,
        refers: false,
        sets: HashMap::new(),
        properties: HashMap::new(),
        cancel,
    };
    let node = reader.everything()?;
    if !reader.refers {
        return Ok(Pattern { node, refers: false, groups: reader.groups });
    }
    // Groups can be referred to before they appear, and now all are known.
    reader.known = Some((reader.groups, std::mem::take(&mut reader.names)));
    (reader.rest, reader.groups) = (pattern, 0);
    let node = reader.everything()?;
    Ok(Pattern { node, refers: true, groups: reader.groups })
}

#[derive(Clone, Copy)]
struct Flags {
    fold: bool,
    lines: bool,
    dot_all: bool,
}

struct Reader<'a> {
    rest: &'a str,
    flags: Flags,
    depth: u32,
    groups: u32,
    names: HashMap<String, Vec<u32>>,
    /// Number and names of all groups; `None` when reading for the first time.
    known: Option<(u32, HashMap<String, Vec<u32>>)>,
    refers: bool,
    /// Sets by how they are written, since large ones take time.
    sets: HashMap<(String, bool), Rc<Set>>,
    /// Properties by name, because sets that differ can have the same ones.
    properties: HashMap<&'a str, ClassUnicode>,
    /// Hundreds of large sets take a while.
    cancel: &'a AtomicBool,
}

type Read<T> = Result<T, BadPattern>;
const BAD: BadPattern = BadPattern::Syntax;

/// One character of a class, or several.
enum Item {
    /// Can be half of a pair, which no text contains.
    One(u32),
    Many(ClassUnicode),
}

fn class(ranges: &[(char, char)]) -> ClassUnicode {
    ClassUnicode::new(ranges.iter().map(|&(first, last)| ClassUnicodeRange::new(first, last)))
}

/// Characters from one number to another. Those that are half of a pair do not count.
fn between(first: u32, last: u32) -> ClassUnicode {
    let first = char::from_u32(first).unwrap_or('\u{e000}');
    let last = char::from_u32(last).unwrap_or('\u{d7ff}');
    if first <= last {
        class(&[(first, last)])
    } else {
        class(&[])
    }
}

fn negated(mut class: ClassUnicode) -> ClassUnicode {
    class.negate();
    class
}

fn digits() -> ClassUnicode {
    class(&[('0', '9')])
}

fn spaces() -> ClassUnicode {
    let mut all = class(&[
        ('\t', '\r'),
        (' ', ' '),
        ('\u{a0}', '\u{a0}'),
        ('\u{1680}', '\u{1680}'),
        ('\u{2000}', '\u{200a}'),
    ]);
    all.union(&class(&[
        ('\u{2028}', '\u{2029}'),
        ('\u{202f}', '\u{202f}'),
        ('\u{205f}', '\u{205f}'),
        ('\u{3000}', '\u{3000}'),
        ('\u{feff}', '\u{feff}'),
    ]));
    all
}

fn letters(fold: bool) -> ClassUnicode {
    let mut all = class(&[('0', '9'), ('A', 'Z'), ('_', '_'), ('a', 'z')]);
    if fold {
        let _ = all.try_case_fold_simple();
    }
    all
}

impl<'a> Reader<'a> {
    fn peek(&self) -> Option<char> {
        self.rest.chars().next()
    }

    fn next(&mut self) -> Option<char> {
        let mut chars = self.rest.chars();
        let next = chars.next();
        self.rest = chars.as_str();
        next
    }

    fn eat(&mut self, text: &str) -> bool {
        self.rest.strip_prefix(text).map(|rest| self.rest = rest).is_some()
    }

    fn expect(&mut self, text: &str) -> Read<()> {
        if self.eat(text) {
            Ok(())
        } else {
            Err(BAD)
        }
    }

    fn everything(&mut self) -> Read<Node> {
        let (node, _) = self.any()?;
        if self.rest.is_empty() {
            Ok(node)
        } else {
            Err(BAD)
        }
    }

    /// Everything up to one of these, which is skipped.
    fn until(&mut self, end: char) -> Read<&'a str> {
        let (found, rest) = self.rest.split_once(end).ok_or(BAD)?;
        self.rest = rest;
        Ok(found)
    }

    /// Alternatives, and the names of the groups within.
    fn any(&mut self) -> Read<(Node, Vec<String>)> {
        self.depth += 1;
        if self.depth > DEEPEST {
            return Err(BadPattern::TooCostly);
        }
        let mut all = Vec::new();
        let mut names = Vec::new();
        loop {
            let (node, found) = self.all()?;
            all.push(node);
            names.extend(found);
            if !self.eat("|") {
                break;
            }
        }
        self.depth -= 1;
        let only = if all.len() == 1 { all.pop() } else { None };
        Ok((only.unwrap_or(Node::Any(all)), names))
    }

    fn all(&mut self) -> Read<(Node, Vec<String>)> {
        let mut nodes = Vec::new();
        let mut names: Vec<String> = Vec::new();
        while self.peek().is_some_and(|next| !matches!(next, '|' | ')')) {
            let first = self.groups;
            let (node, found, repeats) = self.term()?;
            // Two groups can only have the same name when never both of them take part.
            if found.iter().any(|name| names.contains(name)) {
                return Err(BAD);
            }
            names.extend(found);
            nodes.push(match self.count()? {
                None => node,
                Some(_) if !repeats => return Err(BAD),
                Some((least, most)) => {
                    let greedy = !self.eat("?");
                    Node::Repeat {
                        node: Box::new(node),
                        least,
                        most,
                        greedy,
                        inside: first + 1..self.groups + 1,
                    }
                }
            });
        }
        let only = if nodes.len() == 1 { nodes.pop() } else { None };
        Ok((only.unwrap_or(if nodes.is_empty() { Node::Empty } else { Node::All(nodes) }), names))
    }

    fn count(&mut self) -> Read<Option<(u32, u32)>> {
        Ok(Some(match self.peek() {
            Some('*') => (self.next(), (0, FOREVER)).1,
            Some('+') => (self.next(), (1, FOREVER)).1,
            Some('?') => (self.next(), (0, 1)).1,
            Some('{') => {
                self.next();
                let least = self.number().ok_or(BAD)?;
                let most = if !self.eat(",") { least } else { self.number().unwrap_or(FOREVER) };
                self.expect("}")?;
                if least > most {
                    return Err(BAD);
                }
                (least, most)
            }
            _ => return Ok(None),
        }))
    }

    /// Larger numbers than there are count as the largest.
    fn number(&mut self) -> Option<u32> {
        let rest = self.rest.trim_start_matches(|char: char| char.is_ascii_digit());
        let digits = self.rest.strip_suffix(rest)?;
        self.rest = rest;
        if digits.is_empty() {
            return None;
        }
        Some(digits.parse().unwrap_or(FOREVER))
    }

    /// One part, the names within, and whether it can be repeated.
    fn term(&mut self) -> Read<(Node, Vec<String>, bool)> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(BadPattern::TooCostly);
        }
        let before = self.rest;
        let flags = self.flags;
        let at = |place| Ok((Node::At(place), vec![], false));
        let node = match self.next().ok_or(BAD)? {
            '^' => return at(Place::Start { of_line: flags.lines }),
            '$' => return at(Place::End { of_line: flags.lines }),
            '(' => return self.group(),
            '.' if flags.dot_all => self.set(".s", || between(0, char::MAX as u32)),
            '.' => self.set(".", || negated(class(&[('\n', '\n'), ('\r', '\r'), ('\u{2028}', '\u{2029}')]))),
            '[' => {
                let (class, negative) = self.class()?;
                self.set(before.strip_suffix(self.rest).unwrap_or(before), || {
                    let class = all_cases(class, flags.fold);
                    if negative {
                        negated(class)
                    } else {
                        class
                    }
                })
            }
            '\\' => match self.peek().ok_or(BAD)? {
                'b' | 'B' => {
                    let negative = self.next() == Some('B');
                    let word = self.shared("\\w", flags.fold, || letters(flags.fold));
                    return at(Place::Edge { word, negative });
                }
                '1'..='9' => {
                    let group = self.number().ok_or(BAD)?;
                    if self.known.as_ref().is_some_and(|known| group > known.0) {
                        return Err(BAD);
                    }
                    self.again([group].into())
                }
                'k' => {
                    self.next();
                    self.expect("<")?;
                    let name = self.name()?;
                    let groups = match &self.known {
                        Some((_, names)) => names.get(&name).ok_or(BAD)?.as_slice().into(),
                        None => [].into(),
                    };
                    self.again(groups)
                }
                _ => {
                    let class = match self.escape(false)? {
                        Item::One(one) => between(one, one),
                        Item::Many(many) => many,
                    };
                    self.set(before.strip_suffix(self.rest).unwrap_or(before), || {
                        all_cases(class, flags.fold)
                    })
                }
            },
            '*' | '+' | '?' | ')' | ']' | '{' | '}' | '|' => return Err(BAD),
            char => self.set(char.encode_utf8(&mut [0; 4]), || all_cases(class(&[(char, char)]), flags.fold)),
        };
        Ok((node, vec![], true))
    }

    fn again(&mut self, groups: Rc<[u32]>) -> Node {
        self.refers = true;
        Node::Again { groups, fold: self.flags.fold }
    }

    fn set(&mut self, written: &str, make: impl FnOnce() -> ClassUnicode) -> Node {
        Node::Char(self.shared(written, self.flags.fold, make))
    }

    fn shared(&mut self, written: &str, fold: bool, make: impl FnOnce() -> ClassUnicode) -> Rc<Set> {
        self.sets.entry((written.to_string(), fold)).or_insert_with(|| Rc::new(Set::new(&make()))).clone()
    }

    /// What follows an opening parenthesis.
    fn group(&mut self) -> Read<(Node, Vec<String>, bool)> {
        let looks = [("?=", true, false), ("?!", true, true), ("?<=", false, false), ("?<!", false, true)];
        if let Some((_, ahead, negative)) = looks.into_iter().find(|look| self.eat(look.0)) {
            let (node, names) = self.any()?;
            self.expect(")")?;
            return Ok((Node::Look { ahead, negative, node: Box::new(node) }, names, false));
        }
        let before = self.flags;
        let mut own = None;
        let mut index = None;
        if self.eat("?<") {
            own = Some(self.name()?);
        }
        if own.is_none() && self.eat("?") {
            self.change_flags()?;
        } else {
            self.groups += 1;
            index = Some(self.groups);
        }
        let (node, mut names) = self.any()?;
        self.expect(")")?;
        self.flags = before;
        if let (Some(name), Some(index)) = (own, index) {
            if names.contains(&name) {
                return Err(BAD);
            }
            self.names.entry(name.clone()).or_default().push(index);
            names.push(name);
        }
        let node = match index {
            Some(index) => Node::Group(index, Box::new(node)),
            None => node,
        };
        Ok((node, names, true))
    }

    /// Reads the likes of `i-m:`.
    fn change_flags(&mut self) -> Read<()> {
        let flags = self.until(':')?;
        let (on, off) = flags.split_once('-').unwrap_or((flags, ""));
        if flags == "-" {
            return Err(BAD);
        }
        let mut seen = String::new();
        for (chars, to) in [(on, true), (off, false)] {
            for char in chars.chars() {
                if seen.contains(char) {
                    return Err(BAD);
                }
                seen.push(char);
                match char {
                    'i' => self.flags.fold = to,
                    'm' => self.flags.lines = to,
                    's' => self.flags.dot_all = to,
                    _ => return Err(BAD),
                }
            }
        }
        Ok(())
    }

    fn name(&mut self) -> Read<String> {
        let mut name = String::new();
        loop {
            let char = match self.next().ok_or(BAD)? {
                '>' if !name.is_empty() => return Ok(name),
                '\\' if self.eat("u") => char::from_u32(self.unicode()?).ok_or(BAD)?,
                char => char,
            };
            let property = if name.is_empty() { "ID_Start" } else { "ID_Continue" };
            let of_name =
                self.shared(property, false, || self::property(property).unwrap_or_else(|_| class(&[])));
            if !of_name.has(char)
                && !matches!(char, '$' | '_')
                && (name.is_empty() || !matches!(char, '\u{200c}' | '\u{200d}'))
            {
                return Err(BAD);
            }
            name.push(char);
        }
    }

    /// What follows a backslash.
    fn escape(&mut self, in_class: bool) -> Read<Item> {
        let fold = self.flags.fold;
        let one = |char: char| Ok(Item::One(char.into()));
        match self.next().ok_or(BAD)? {
            'd' => Ok(Item::Many(digits())),
            'D' => Ok(Item::Many(negated(digits()))),
            's' => Ok(Item::Many(spaces())),
            'S' => Ok(Item::Many(negated(spaces()))),
            'w' => Ok(Item::Many(letters(fold))),
            'W' => Ok(Item::Many(negated(letters(fold)))),
            negative @ ('p' | 'P') => {
                self.expect("{")?;
                let name = self.until('}')?;
                let class = match self.properties.get(name) {
                    Some(class) => class.clone(),
                    None => {
                        let class = property(name)?;
                        self.properties.insert(name, class.clone());
                        class
                    }
                };
                Ok(Item::Many(if negative == 'P' { negated(class) } else { class }))
            }
            't' => one('\t'),
            'n' => one('\n'),
            'v' => one('\u{b}'),
            'f' => one('\u{c}'),
            'r' => one('\r'),
            'b' if in_class => one('\u{8}'),
            '-' if in_class => one('-'),
            '0' if !self.peek().is_some_and(|next| next.is_ascii_digit()) => one('\0'),
            'c' => match self.next() {
                Some(char) if char.is_ascii_alphabetic() => Ok(Item::One(char as u32 % 32)),
                _ => Err(BAD),
            },
            'x' => self.hex(2).map(Item::One),
            'u' => self.unicode().map(Item::One),
            char if "^$\\.*+?()[]{}|/".contains(char) => one(char),
            _ => Err(BAD),
        }
    }

    fn hex(&mut self, count: usize) -> Read<u32> {
        let (digits, rest) = self.rest.split_at_checked(count).ok_or(BAD)?;
        self.rest = rest;
        hex(digits)
    }

    /// What follows `\u`. Two halves of a pair are one character.
    fn unicode(&mut self) -> Read<u32> {
        if self.eat("{") {
            return hex(self.until('}')?).ok().filter(|&number| number <= char::MAX as u32).ok_or(BAD);
        }
        let first = self.hex(4)?;
        let after = self.rest;
        if (0xd800..0xdc00).contains(&first) && self.eat("\\u") {
            if let Ok(second @ 0xdc00..0xe000) = self.hex(4) {
                return Ok(0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00));
            }
            self.rest = after;
        }
        Ok(first)
    }

    /// What follows an opening bracket: the characters, and whether all others are meant.
    fn class(&mut self) -> Read<(ClassUnicode, bool)> {
        let negative = self.eat("^");
        let mut all = Vec::new();
        while !self.eat("]") {
            let first = self.item()?;
            // At the end, a minus is only a minus.
            if self.rest.starts_with('-') && !self.rest.starts_with("-]") {
                self.next();
                match (first, self.item()?) {
                    (Item::One(first), Item::One(last)) if first <= last => all.push(between(first, last)),
                    _ => return Err(BAD),
                }
            } else {
                all.push(match first {
                    Item::One(one) => between(one, one),
                    Item::Many(many) => many,
                });
            }
        }
        // All at once, because each time they are put in order.
        Ok((ClassUnicode::new(all.iter().flat_map(|class| class.iter().copied())), negative))
    }

    fn item(&mut self) -> Read<Item> {
        match self.next().ok_or(BAD)? {
            '\\' => self.escape(true),
            char => Ok(Item::One(char.into())),
        }
    }
}

fn hex(digits: &str) -> Read<u32> {
    if digits.is_empty() || !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return Err(BAD);
    }
    // Any number of zeros can come first.
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        Ok(0)
    } else {
        u32::from_str_radix(digits, 16).map_err(|_| BAD)
    }
}

/// Adds the same characters in other cases.
fn all_cases(mut class: ClassUnicode, fold: bool) -> ClassUnicode {
    if fold {
        // Folding looks at each character, of which many sets have a million.
        let mut cased = have_cases().clone();
        cased.intersect(&class);
        let _ = cased.try_case_fold_simple();
        class.union(&cased);
    }
    class
}

/// All characters that exist in more than one case, and some more.
fn have_cases() -> &'static ClassUnicode {
    static ALL: OnceLock<ClassUnicode> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all = property("CWCM").unwrap_or_else(|_| between(0, char::MAX as u32));
        all.union(&property("CWCF").unwrap_or_else(|_| class(&[])));
        all
    })
}

fn property(written: &str) -> Read<ClassUnicode> {
    let has = |names: &str, name: &str| names.split(' ').any(|known| known == name);
    let known = match written.split_once('=') {
        Some(("General_Category" | "gc", name)) => has(properties::CATEGORIES, name),
        Some(("Script" | "sc" | "Script_Extensions" | "scx", name)) => has(properties::SCRIPTS, name),
        Some(_) => false,
        None => has(properties::CATEGORIES, written) || has(properties::BINARY, written),
    };
    if !known {
        return Err(BAD);
    }
    if written.ends_with("Surrogate") || written.ends_with("Cs") {
        // Halves of a pair, which no text contains.
        return Ok(class(&[]));
    }
    if let Some((_, "Unknown" | "Zzzz")) = written.split_once('=') {
        let mut all = class(&[]);
        for name in properties::SCRIPTS.split(' ').filter(|name| !matches!(*name, "Unknown" | "Zzzz")) {
            all.union(&property(&format!("sc={name}"))?);
        }
        return Ok(negated(all));
    }
    match regex_syntax::parse(&format!("\\p{{{written}}}")).map(|found| found.into_kind()) {
        Ok(HirKind::Class(Class::Unicode(class))) => Ok(class),
        // A set of one character.
        Ok(HirKind::Literal(one)) => {
            let text = std::str::from_utf8(&one.0).unwrap_or("");
            Ok(class(&text.chars().map(|char| (char, char)).collect::<Vec<_>>()))
        }
        _ => Err(BAD),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_names_of_properties_are_known() {
        let missing = |names: &str, before: &str| -> Vec<String> {
            names
                .split(' ')
                .filter(|name| property(&format!("{before}{name}")).is_err())
                .map(str::to_string)
                .collect()
        };
        assert_eq!(missing(properties::CATEGORIES, ""), [""; 0]);
        assert_eq!(missing(properties::BINARY, ""), [""; 0]);
        for before in ["sc=", "scx="] {
            assert_eq!(missing(properties::SCRIPTS, before), [""; 0]);
        }
    }

    #[test]
    fn long_and_deep_patterns_are_refused() {
        for bad in ["(".repeat(200), "(?:".repeat(5000), "a".repeat(LONGEST + 1), "(?=".repeat(200)] {
            assert_eq!(read(&bad, true, true, &AtomicBool::new(false)).err(), Some(BadPattern::TooCostly));
        }
        assert!(read(
            &format!("{}a{}", "(".repeat(90), ")".repeat(90)),
            true,
            false,
            &AtomicBool::new(false)
        )
        .is_ok());
    }

    #[test]
    fn no_character_with_cases_is_forgotten() {
        let mut others = have_cases().clone();
        others.negate();
        let before = others.clone();
        others.try_case_fold_simple().unwrap();
        assert_eq!(before, others);
    }

    #[test]
    fn folds_as_unicode_does() {
        let folded = |text: &str| text.chars().map(super::folded).collect::<String>();
        assert_eq!(
            folded("AzK\u{212a}\u{17f}ẞΣςÅ\u{212b}"),
            "azkks\u{df}\u{3a3}\u{3a3}\u{c5}\u{c5}".replace('\u{df}', &folded("ß"))
        );
        assert_eq!(folded("İıé€"), format!("İı{}€", folded("É")));
    }
}
