//! One line of code as it is drawn: tabs as blanks, characters nobody could
//! see made visible, and where it continues below when it is too long.
//!
//! `breaks` is a translation of Monaco's `monospaceLineBreaksComputer.ts`, so
//! that a line continues at the same place in both interfaces. See
//! `crates/gud-diff/LICENSE-monaco.txt`.

use std::ops::Range;

use super::unicode::{is_misleading, is_unseen};

/// Lines from here on, in bytes, continue after a fixed number of bytes and
/// are drawn piece by piece: nothing may take longer the longer a line is.
pub const LONG: usize = 10_000;

/// Whether each byte is a character that takes one column and is drawn as it is.
pub fn is_plain(line: &str) -> bool {
    line.bytes().all(|byte| (0x20..0x7f).contains(&byte))
}

fn is_wide(char: char) -> bool {
    matches!(char, '\u{2e80}'..='\u{d7af}' | '\u{f900}'..='\u{faff}' | '\u{ff01}'..='\u{ff5e}' | '\u{10000}'..)
}

/// How many columns the character at a byte takes when it starts at `column`.
fn columns_of(line: &str, at: usize, char: char, column: u32, tab: u32) -> u32 {
    match char {
        '\t' => tab - column % tab,
        ' '..='~' => 1,
        // A picture of it, or its number in brackets.
        _ if char <= '\x7f' => 1,
        _ if is_unseen(line, at, char) => 4 + (char as u32).ilog(16).max(3) + 1,
        _ if is_wide(char) => 2,
        _ => 1,
    }
}

/// The width of a line in columns. Only an estimate for what is not in Consolas.
pub fn columns(line: &str, tab: u32) -> u32 {
    columns_in(line, 0..line.len(), tab)
}

/// The width of a part of a line, as if it started at the first column.
pub fn columns_in(line: &str, part: Range<usize>, tab: u32) -> u32 {
    column_after(line, part, 0, tab)
}

/// The column that a part of a line ends at, when it begins at `column`.
pub fn column_after(line: &str, part: Range<usize>, column: u32, tab: u32) -> u32 {
    let text = line.get(part.clone()).unwrap_or("");
    if is_plain(text) {
        return column + text.len() as u32;
    }
    let all = text.char_indices();
    all.fold(column, |column, (at, char)| column + columns_of(line, part.start + at, char, column, tab))
}

/// The byte, from byte `from` on, at which a line reaches a column, and that
/// column. A tab or a wide character can lie across it; then it is the one
/// after. Only `farthest` bytes are looked at, unless every character takes one
/// column.
pub fn byte_at(line: &str, from: usize, wanted: u32, start: u32, tab: u32, farthest: usize) -> (usize, u32) {
    let text = line.get(from..).unwrap_or("");
    let length = text.len().min(wanted as usize);
    if text.get(..length).is_some_and(is_plain) {
        return (from + length, start + length as u32);
    }
    let mut column = start;
    for (at, char) in text.char_indices() {
        if column - start >= wanted || at >= farthest {
            return (from + at, column);
        }
        column += columns_of(line, from + at, char, column, tab);
    }
    (line.len(), column)
}

/// A stretch that is drawn in another way than it is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Part {
    source: u32,
    source_end: u32,
    drawn: u32,
    drawn_end: u32,
}

/// A character that is marked, as nobody can see what it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Odd {
    pub char: char,
    /// It looks like nothing, and not like another one.
    pub is_unseen: bool,
}

/// A piece of a line as it is drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Drawn {
    pub text: String,
    parts: Vec<Part>,
    /// Parts of `text` that stand for a hidden character, for a mark behind them.
    pub hidden: Vec<(u32, u32)>,
    /// Characters in `text` that look like others, for a frame around them,
    /// with the byte of the piece they are at.
    pub misleading: Vec<(u32, u32, u32)>,
}

impl Drawn {
    /// `column` is where the piece starts, which matters for tabs.
    pub fn new(line: &str, range: Range<usize>, mut column: u32, tab: u32) -> Self {
        let piece = line.get(range.clone()).unwrap_or("");
        if is_plain(piece) {
            return Self { text: piece.to_owned(), ..Self::default() };
        }
        let mut this = Self { text: String::with_capacity(piece.len() + 16), ..Self::default() };
        for (at, char) in piece.char_indices() {
            let of_line = range.start + at;
            let width = columns_of(line, of_line, char, column, tab);
            let drawn = this.text.len() as u32;
            let changed = match char {
                '\t' => {
                    this.text.extend((0..width).map(|_| ' '));
                    true
                }
                '\x7f' => {
                    this.text.push('\u{2421}');
                    true
                }
                _ if char < ' ' => {
                    this.text.push(char::from_u32(0x2400 + char as u32).unwrap_or(' '));
                    true
                }
                _ if is_unseen(line, of_line, char) => {
                    this.text.push_str(&format!("[U+{:04X}]", char as u32));
                    true
                }
                _ => {
                    this.text.push(char);
                    if is_misleading(line, of_line, char) {
                        this.misleading.push((drawn, this.text.len() as u32, at as u32));
                    }
                    false
                }
            };
            if changed {
                let drawn_end = this.text.len() as u32;
                let source_end = (at + char.len_utf8()) as u32;
                this.parts.push(Part { source: at as u32, source_end, drawn, drawn_end });
                if char != '\t' {
                    this.hidden.push((drawn, drawn_end));
                }
            }
            column += width;
        }
        this
    }

    /// The marked characters of the piece, with where they are in `text`.
    pub fn odd<'a>(&'a self, piece: &'a str) -> impl Iterator<Item = (Range<usize>, Odd)> + 'a {
        let char = |at: u32| piece.get(at as usize..)?.chars().next();
        let alike = self.misleading.iter().filter_map(move |&(from, to, at)| {
            Some((from as usize..to as usize, Odd { char: char(at)?, is_unseen: false }))
        });
        let unseen = self.parts.iter().filter_map(move |part| {
            let char = char(part.source).filter(|char| *char != '\t')?;
            Some((part.drawn as usize..part.drawn_end as usize, Odd { char, is_unseen: true }))
        });
        alike.chain(unseen)
    }

    /// Where a byte of the piece is in `text`.
    pub fn to_drawn(&self, byte: usize) -> usize {
        let after = self.parts.partition_point(|part| part.source_end as usize <= byte);
        if let Some(part) = self.parts.get(after).filter(|part| part.source as usize <= byte) {
            return part.drawn as usize;
        }
        let (source, drawn) = self.before(after);
        (drawn + byte.saturating_sub(source)).min(self.text.len())
    }

    /// The byte of the piece that a byte of `text` stands for. Within a tab
    /// that is the nearer end of it.
    pub fn to_source(&self, byte: usize) -> usize {
        let after = self.parts.partition_point(|part| part.drawn_end as usize <= byte);
        if let Some(part) = self.parts.get(after).filter(|part| part.drawn as usize <= byte) {
            let is_nearer_end = (byte - part.drawn as usize) * 2 >= (part.drawn_end - part.drawn) as usize;
            return if is_nearer_end && byte > part.drawn as usize { part.source_end } else { part.source }
                as usize;
        }
        let (source, drawn) = self.before(after);
        source + byte.saturating_sub(drawn)
    }

    /// The ends of the part before this one.
    fn before(&self, part: usize) -> (usize, usize) {
        let before = part.checked_sub(1).and_then(|part| self.parts.get(part));
        before.map_or((0, 0), |part| (part.source_end as usize, part.drawn_end as usize))
    }
}

// ---- lines that continue below ----

/// Where a line that is too long for its room continues.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Breaks {
    /// The byte at which each row after the first one starts.
    pub at: Vec<u32>,
    /// Columns that these rows are moved in, so that they stay below the text.
    pub indent: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    None,
    /// Rather at the start of the next row, such as an opening bracket.
    Before,
    /// Rather at the end of a row, such as a comma.
    After,
    /// A row can start and end with it.
    Ideograph,
}

const BEFORE: &str = "([{‘“〈《「『【〔（［｛｢£¥＄￡￥+＋";
const AFTER: &str = " \t})]?|/&.,;¢°′″‰℃、。｡､￠，．：；？！％・･ゝゞヽヾーァィゥェォッャュョヮヵヶぁぃぅぇぉっゃゅょゎゕゖㇰㇱㇲㇳㇴㇵㇶㇷㇸㇹㇺㇻㇼㇽㇾㇿ々〻ｧｨｩｪｫｬｭｮｯｰ”〉》」』】〕）］｝｣";

fn class(char: char) -> Class {
    if char.is_ascii_alphanumeric() {
        return Class::None;
    }
    // In this order, as Monaco asks.
    if matches!(char, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}') {
        Class::Ideograph
    } else if BEFORE.contains(char) {
        Class::Before
    } else if AFTER.contains(char) {
        Class::After
    } else {
        Class::None
    }
}

fn can_break(before: Class, char: char, class: Class) -> bool {
    char != ' '
        && ((before == Class::After && class != Class::After)
            || (before != Class::Before && class == Class::Before)
            || (before == Class::Ideograph && class != Class::After)
            || (class == Class::Ideograph && before != Class::Before))
}

/// How the rows of a line that continues below divide it. Made once for all of
/// them, because finding the breaks takes a walk through the line.
pub enum Pieces {
    /// It fits.
    Whole(usize),
    /// So many bytes for each row, which are always as many columns or fewer.
    Even {
        step: usize,
        length: usize,
    },
    Uneven {
        breaks: Breaks,
        length: usize,
    },
}

impl Pieces {
    /// `columns` is how many the line takes, `room` how many fit.
    pub fn new(line: &str, columns: u32, room: u32, tab: u32) -> Self {
        let length = line.len();
        if columns <= room {
            Self::Whole(length)
        } else if length >= LONG {
            Self::Even { step: room.max(8) as usize, length }
        } else {
            Self::Uneven { breaks: breaks(line, room, tab), length }
        }
    }

    pub fn len(&self) -> u32 {
        match self {
            Self::Whole(_) => 1,
            Self::Even { step, length } => length.div_ceil(*step) as u32,
            Self::Uneven { breaks, .. } => breaks.at.len() as u32 + 1,
        }
    }

    /// The bytes in one of the rows.
    pub fn range(&self, line: &str, row: u32) -> Range<usize> {
        let row = row as usize;
        match self {
            Self::Whole(length) => 0..*length,
            Self::Even { step, .. } => floor(line, row * step)..floor(line, (row + 1) * step),
            Self::Uneven { breaks, length } => {
                let at = |row: usize| breaks.at.get(row).map_or(*length, |&at| at as usize);
                row.checked_sub(1).map_or(0, at)..at(row)
            }
        }
    }

    /// How many columns a row is moved in.
    pub fn indent(&self, row: u32) -> u32 {
        match self {
            Self::Uneven { breaks, .. } if row > 0 => breaks.indent,
            _ => 0,
        }
    }

    /// The row that has a byte. Between two it is the lower one.
    pub fn find(&self, byte: usize) -> u32 {
        match self {
            Self::Whole(_) => 0,
            Self::Even { step, .. } => ((byte / step) as u32).min(self.len() - 1),
            Self::Uneven { breaks, .. } => breaks.at.partition_point(|&at| at as usize <= byte) as u32,
        }
    }
}

/// The beginning of the character that has this byte.
pub fn floor(text: &str, mut byte: usize) -> usize {
    byte = byte.min(text.len());
    while !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

/// Where a line continues when `room` columns fit in a row.
pub fn breaks(line: &str, room: u32, tab: u32) -> Breaks {
    let room = room.max(2);
    let mut indent = 0;
    if let Some(text) = line.find(|char| char != ' ' && char != '\t') {
        for char in line.chars().take(text) {
            indent += if char == '\t' { tab - indent % tab } else { 1 };
        }
        if indent + 2 > room {
            indent = 0;
        }
    }
    let further = room - indent;
    let mut found = Breaks { at: Vec::new(), indent };
    let mut characters = line.char_indices();
    let Some((_, first)) = characters.next() else { return found };
    let mut before = class(first);
    let mut column = columns_of(line, 0, first, 0, tab);
    let mut end = room;
    // Where it could break, and the column there.
    let mut candidate = (0, 0);
    for (at, char) in characters {
        let class = class(char);
        let width = columns_of(line, at, char, column, tab);
        if can_break(before, char, class) {
            candidate = (at, column);
        }
        column += width;
        if column > end {
            if candidate.0 == 0 || column - candidate.1 > further {
                candidate = (at, column - width);
            }
            found.at.push(candidate.0 as u32);
            end = candidate.1 + further;
            candidate = (0, 0);
        }
        before = class;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces(line: &str, room: u32) -> Vec<&str> {
        let columns = columns(line, 4);
        let pieces = Pieces::new(line, columns, room, 4);
        (0..pieces.len()).map(|n| &line[pieces.range(line, n)]).collect()
    }

    #[test]
    fn a_line_continues_where_monaco_continues_it() {
        // From `sbs-1000.png`: 61 columns fit.
        let line = r#"export function item7(value: number): string { return "n" + value * 7; }"#;
        assert_eq!(pieces(line, 61), [&line[..60], &line[60..]]);
        assert_eq!(pieces("aaa bbb ccc", 7), ["aaa ", "bbb ccc"]);
        assert_eq!(pieces("aaa bbb", 7), ["aaa bbb"]);
        // Nothing to break at.
        assert_eq!(pieces("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(pieces("call(first,second)", 11), ["call(first,", "second)"]);
        assert_eq!(pieces("漢字漢字漢字", 5), ["漢字", "漢字", "漢字"]);
        assert_eq!(pieces("", 5), [""]);
        let rows = Pieces::new("aaa bbb ccc", 11, 7, 4);
        assert_eq!([0, 3, 4, 10, 11].map(|byte| rows.find(byte)), [0, 0, 1, 1, 1]);
    }

    #[test]
    fn the_rest_stays_below_the_text() {
        let line = "    let a = one + two + three;";
        assert_eq!(breaks(line, 16, 4).indent, 4);
        assert_eq!(pieces(line, 16), ["    let a = one ", "+ two + ", "three;"]);
        assert_eq!(breaks("\t\tlet a = one + two;", 12, 4).indent, 8);
        // No room for it.
        assert_eq!(breaks("            abcdef", 13, 4).indent, 0);
    }

    #[test]
    fn a_very_long_line_continues_at_once() {
        let line = "ä".repeat(3_000_000);
        let start = std::time::Instant::now();
        let pieces = Pieces::new(&line, columns(&line, 4), 100, 4);
        assert_eq!(pieces.len(), 60_000);
        assert_eq!(pieces.range(&line, pieces.len() - 1).end, line.len());
        let all: usize = (0..pieces.len()).map(|n| pieces.range(&line, n).len()).sum();
        assert_eq!(all, line.len(), "nothing is missing or there twice");
        assert_eq!(pieces.find(line.len()), pieces.len() - 1);
        assert!(start.elapsed().as_secs() < 2);
    }

    #[test]
    fn a_column_is_found() {
        assert_eq!(byte_at("abcdef", 0, 4, 0, 4, 100), (4, 4));
        assert_eq!(byte_at("abc", 0, 9, 0, 4, 100), (3, 3));
        assert_eq!(byte_at("a\tb漢c", 0, 4, 0, 4, 100), (2, 4));
        assert_eq!(byte_at("a\tb漢c", 0, 6, 0, 4, 100), (6, 7));
        assert_eq!(byte_at("\tb", 0, 1, 7, 8, 100), (1, 8));
        assert_eq!(byte_at("ééé", 0, 3, 0, 4, 2), (2, 1));
        assert_eq!(byte_at("a\tb漢c", 2, 2, 0, 4, 100), (6, 3));
    }

    #[test]
    fn tabs_and_hidden_characters_keep_their_places() {
        let drawn = drawn_of("a\tb\u{202e}c\x07", 0, 4);
        assert_eq!(drawn.text, "a   b[U+202E]c\u{2407}");
        assert_eq!(drawn.hidden, [(5, 13), (14, 17)]);
        // a, tab, b, mark, c, bell, end
        let source = [0, 1, 2, 3, 6, 7, 8];
        let there = [0, 1, 4, 5, 13, 14, 17];
        assert_eq!(source.map(|at| drawn.to_drawn(at)), there);
        assert_eq!(there.map(|at| drawn.to_source(at)), source);
        // Within a tab the nearer end counts.
        assert_eq!([1, 2, 3].map(|at| drawn.to_source(at)), [1, 1, 2]);
        assert_eq!(columns("a\tb\u{202e}c\x07", 4), 4 + 1 + 8 + 1 + 1);
        // A piece that starts within a line.
        assert_eq!(drawn_of("\tx", 6, 8).text, "  x");
        let plain = drawn_of("abc", 0, 4);
        assert_eq!((plain.to_drawn(2), plain.to_source(3), plain.to_drawn(9)), (2, 3, 3));
    }
    fn drawn_of(line: &str, column: u32, tab: u32) -> Drawn {
        Drawn::new(line, 0..line.len(), column, tab)
    }

    #[test]
    fn what_nobody_sees_has_its_number() {
        let line = "a\u{200b}b = \u{feff}1;\u{e0041}";
        let drawn = drawn_of(line, 0, 4);
        assert_eq!(drawn.text, "a[U+200B]b = [U+FEFF]1;[U+E0041]");
        assert_eq!(drawn.hidden, [(1, 9), (13, 21), (23, 32)]);
        assert_eq!(columns(line, 4), drawn.text.len() as u32);
        assert_eq!((drawn.to_source(9), drawn.to_drawn(4)), (4, 9));

        let line = "if аdmin❤\u{fe0f}";
        let drawn = drawn_of(line, 0, 4);
        assert_eq!((drawn.text.as_str(), drawn.hidden.len()), (line, 0));
        assert_eq!(drawn.misleading, [(3, 5, 3)]);
        // What is around a piece counts, also where a row ends.
        let line = "می\u{200c}خ";
        assert_eq!(Drawn::new(line, 4..7, 0, 4).text, "\u{200c}");
        assert_eq!((columns(line, 4), columns_in(line, 4..7, 4)), (4, 1));
    }
}
