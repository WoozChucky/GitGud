use std::sync::Arc;

/// How most lines of a text end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// There is only one line.
    None,
    Lf,
    CrLf,
}

/// A place between two characters: line and column count from 0, columns in
/// UTF-16 units as in Monaco. A column can lie within an emoji.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    pub line: u32,
    pub column: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: Position,
    pub end: Position,
}

impl Span {
    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }
}

/// A text with its lines. A line ends at `\r\n`, `\n` or `\r`, so that even an
/// empty text has one line. A byte order mark at the start is not part of it.
#[derive(Clone, Debug)]
pub struct Text {
    all: Arc<str>,
    /// Where each line starts, in bytes.
    starts: Vec<u32>,
    /// Where the last line ends.
    end: u32,
    ending: Ending,
}

const MARK: char = '\u{feff}';

impl Text {
    pub fn new(text: impl Into<Arc<str>>) -> Text {
        Text::up_to(text.into(), u32::MAX as usize)
    }

    fn up_to(all: Arc<str>, limit: usize) -> Text {
        let mut end = all.len().min(limit);
        while !all.is_char_boundary(end) {
            end -= 1;
        }
        let first = if all.starts_with(MARK) { MARK.len_utf8() } else { 0 };
        let mut starts = vec![first as u32];
        let (mut with_cr, mut without) = (0usize, 0usize);
        let mut bytes = all.bytes().enumerate().take(end).skip(first).peekable();
        while let Some((at, byte)) = bytes.next() {
            let last = match byte {
                b'\n' => {
                    without += 1;
                    at
                }
                b'\r' => {
                    with_cr += 1;
                    bytes.next_if(|&(_, next)| next == b'\n').map_or(at, |(at, _)| at)
                }
                _ => continue,
            };
            starts.push(last as u32 + 1);
        }
        let ending = match (with_cr, without) {
            (0, 0) => Ending::None,
            _ if with_cr > without => Ending::CrLf,
            _ => Ending::Lf,
        };
        Text { all, starts, end: end as u32, ending }
    }

    /// Number of lines, at least 1.
    pub fn len(&self) -> u32 {
        self.starts.len() as u32
    }

    /// Whether there is nothing in it but an empty line.
    pub fn is_empty(&self) -> bool {
        self.raw().is_empty()
    }

    /// A line without its end. Lines that do not exist are empty.
    pub fn line(&self, n: u32) -> &str {
        let Some(&start) = self.starts.get(n as usize) else { return "" };
        let next = self.starts.get(n as usize + 1);
        let line = self.all.get(start as usize..*next.unwrap_or(&self.end) as usize).unwrap_or("");
        if next.is_none() {
            return line;
        }
        let line = line.strip_suffix('\n').unwrap_or(line);
        line.strip_suffix('\r').unwrap_or(line)
    }

    pub fn ending(&self) -> Ending {
        self.ending
    }

    /// Whether the file starts with a byte order mark, which no line shows.
    pub fn has_mark(&self) -> bool {
        self.all.starts_with(MARK)
    }

    /// Texts over 4 GiB are cut there; this one was.
    pub fn is_cut(&self) -> bool {
        self.end as usize != self.all.len()
    }

    /// Everything, with line ends but without the byte order mark.
    pub(crate) fn raw(&self) -> &str {
        let start = self.starts.first().copied().unwrap_or(0) as usize;
        self.all.get(start..self.end as usize).unwrap_or("")
    }

    /// The byte within its line where a position lies. Columns within a
    /// character count as its start, those after the end as the end.
    pub fn byte(&self, at: Position) -> usize {
        byte_of(self.line(at.line), at.column)
    }
}

pub(crate) fn byte_of(line: &str, column: u32) -> usize {
    let column = column as usize;
    // Usually everything up to there is ASCII, where units are bytes.
    if line.as_bytes().get(..column).is_some_and(<[u8]>::is_ascii) {
        return column;
    }
    let mut units = 0;
    for (at, char) in line.char_indices() {
        units += char.len_utf16();
        if units > column {
            return at;
        }
    }
    line.len()
}

pub(crate) fn units(text: &str) -> usize {
    if text.is_ascii() {
        text.len()
    } else {
        text.chars().map(char::len_utf16).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        let text = Text::new(text);
        (0..text.len()).map(|n| text.line(n).to_string()).collect()
    }

    #[test]
    fn lines_end_at_all_three_kinds() {
        assert_eq!(lines(""), [""]);
        assert_eq!(lines("a\r\nb\nc\rd"), ["a", "b", "c", "d"]);
        assert_eq!(lines("a\r\r\n\n\r"), ["a", "", "", "", ""]);
        assert_eq!(lines("a\u{2028}b\u{85}c\n"), ["a\u{2028}b\u{85}c", ""]);
        assert_eq!(lines("\u{feff}a\n\u{feff}b"), ["a", "\u{feff}b"]);
        assert_eq!(Text::new("a").line(1), "");
        assert_eq!(Text::new("a").line(u32::MAX), "");
    }

    #[test]
    fn the_ending_is_that_of_most_lines() {
        for (text, ending) in [
            ("a", Ending::None),
            ("a\n", Ending::Lf),
            ("a\r\nb\r\nc\n", Ending::CrLf),
            ("a\r\nb\n", Ending::Lf),
        ] {
            assert_eq!(Text::new(text).ending(), ending, "{text:?}");
        }
    }

    #[test]
    fn a_text_over_the_limit_is_cut_between_characters() {
        let text = Text::up_to("ab\ncä and more".into(), 5);
        assert!(text.is_cut());
        assert_eq!((text.len(), text.line(1)), (2, "c"));
        assert!(!Text::new("ab").is_cut());
    }

    #[test]
    fn columns_are_utf16() {
        let text = Text::new("aä😀b");
        let bytes = |column| text.byte(Position { line: 0, column });
        assert_eq!([0, 1, 2, 3, 4, 5, 99].map(bytes), [0, 1, 3, 3, 7, 8, 8]);
        assert_eq!(text.byte(Position { line: 7, column: 7 }), 0);
        assert_eq!((units("aä😀b"), units("abc")), (5, 3));
    }
}
