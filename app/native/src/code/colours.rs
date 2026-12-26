//! The colours of code. They are computed off the interface's thread and arrive
//! a part at a time, so that a large file is there before all of it has any.

use std::sync::atomic::{AtomicBool, Ordering};

use gud_diff::Text;
use gud_highlight::{colour, language_of, Highlighter, LanguageId, Rgb, State, Style};

use super::sheet::{Kind, Sheet, MARK, NONE};

/// Beyond these a file has no colours, as in Monaco.
const MOST_BYTES: usize = 20 * 1024 * 1024;
const MOST_LINES: u32 = 300_000;
/// The same for hunks and blame, for which the web interface colours in one go.
const MOST_IN_PAGE: usize = 500_000;

/// A stretch in one colour, up to the next one. Four bytes, because a large
/// file has hundreds of thousands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    /// In bytes. Lines that are too long for it have no colours.
    pub start: u16,
    pub style: Style,
    pub bracket: Bracket,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bracket {
    #[default]
    None,
    /// How deep it is, from 0 to 2 and again.
    Level(u8),
    /// It closes nothing.
    Alone,
}

/// The colours of the first lines of a text. More are added at the end.
#[derive(Default)]
pub struct Colours {
    /// Where the tokens of each line end.
    ends: Vec<u32>,
    tokens: Vec<Token>,
}

impl Colours {
    fn push(&mut self, line: impl IntoIterator<Item = Token>) {
        self.tokens.extend(line);
        self.ends.push(self.tokens.len() as u32);
    }

    pub fn append(&mut self, more: Colours) {
        if self.ends.is_empty() {
            *self = more;
            return;
        }
        let before = self.tokens.len() as u32;
        self.tokens.extend(more.tokens);
        self.ends.extend(more.ends.into_iter().map(|end| before + end));
    }

    /// Nothing for a line whose colours are not known.
    pub fn line(&self, line: u32) -> &[Token] {
        let line = line as usize;
        let Some(&end) = self.ends.get(line) else { return &[] };
        let start = line.checked_sub(1).and_then(|line| self.ends.get(line)).copied().unwrap_or(0);
        self.tokens.get(start as usize..end as usize).unwrap_or(&[])
    }

    /// How many lines have their colours.
    pub fn len(&self) -> u32 {
        self.ends.len() as u32
    }
}

/// The language whose colours a file gets, if it is not too large for them.
pub fn language(path: &str, text: &Text, bytes: usize) -> Option<LanguageId> {
    let fits = bytes <= MOST_BYTES && text.len() <= MOST_LINES;
    language_of(path, text.line(0)).filter(|_| fits)
}

/// Colours a text from the top, as much at a time as is asked for.
pub struct Painter {
    highlighter: Highlighter,
    state: State,
    next: u32,
    brackets: Option<Brackets>,
}

impl Painter {
    pub fn new(language: LanguageId, brackets: bool) -> Self {
        Self {
            highlighter: Highlighter::new(language),
            state: State::default(),
            next: 0,
            brackets: brackets.then(|| Brackets::new(language)),
        }
    }

    /// The colours of the next lines, for as long as `more` says so. `None` at
    /// the end, and when cancelled.
    pub fn next(
        &mut self,
        text: &Text,
        cancel: &AtomicBool,
        mut more: impl FnMut() -> bool,
    ) -> Option<Colours> {
        if self.next >= text.len() {
            return None;
        }
        let mut colours = Colours::default();
        while self.next < text.len() {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let line = text.line(self.next);
            let (tokens, state) = self.highlighter.line(line, &self.state);
            self.state = state;
            self.next += 1;
            let tokens = tokens.into_iter().map_while(|token| {
                let start = u16::try_from(token.start).ok()?;
                Some(Token { start, style: token.style, bracket: Bracket::None })
            });
            match &mut self.brackets {
                Some(brackets) => brackets.line(line, tokens, &mut colours),
                None => colours.push(tokens),
            }
            if self.next.is_multiple_of(16) && !more() {
                break;
            }
        }
        Some(colours)
    }
}

/// Brackets by how deep they are, over all lines.
struct Brackets {
    pairs: Vec<(u8, u8)>,
    /// The closing ones that are waited for.
    open: Vec<u8>,
}

/// In these a bracket is only a character.
fn is_text(style: Style) -> bool {
    let is = |red, green, blue| colour(style) == Rgb { red, green, blue };
    is_comment(style) || is(0xce, 0x91, 0x78) || is(0xb4, 0x66, 0x95)
}

impl Brackets {
    fn new(language: LanguageId) -> Self {
        let pair = |pair: &(String, String)| match (pair.0.as_bytes(), pair.1.as_bytes()) {
            // `<` is more often a comparison, so Monaco leaves it out too.
            (&[open], &[close]) if open != b'<' => Some((open, close)),
            _ => None,
        };
        Self { pairs: language.brackets().iter().filter_map(pair).collect(), open: Vec::new() }
    }

    fn of(&mut self, byte: u8) -> Bracket {
        let level = |depth: usize| Bracket::Level((depth % 3) as u8);
        if let Some(&(_, close)) = self.pairs.iter().find(|pair| pair.0 == byte) {
            self.open.push(close);
            return level(self.open.len() - 1);
        }
        if !self.pairs.iter().any(|pair| pair.1 == byte) {
            return Bracket::None;
        }
        // It also ends what was not closed within it.
        match self.open.iter().rposition(|&close| close == byte) {
            Some(at) => {
                self.open.truncate(at);
                level(at)
            }
            None => Bracket::Alone,
        }
    }

    fn line(&mut self, line: &str, tokens: impl Iterator<Item = Token>, to: &mut Colours) {
        let mut tokens = tokens.peekable();
        let mut found = Vec::new();
        while let Some(token) = tokens.next() {
            found.push(token);
            let end = tokens.peek().map_or(line.len(), |next| next.start as usize);
            let bytes = line.as_bytes().get(token.start as usize..end).unwrap_or(&[]);
            if is_text(token.style) {
                continue;
            }
            for (at, &byte) in bytes.iter().enumerate() {
                if byte.is_ascii_alphanumeric() || byte == b' ' {
                    continue;
                }
                let bracket = self.of(byte);
                if bracket == Bracket::None {
                    continue;
                }
                let Ok(start) = u16::try_from(token.start as usize + at) else { break };
                if found.last().is_some_and(|last| last.start == start) {
                    found.pop();
                }
                found.push(Token { start, bracket, ..token });
                if at + 1 < bytes.len() {
                    if let Some(start) = start.checked_add(1) {
                        found.push(Token { start, ..token });
                    }
                }
            }
        }
        to.push(found);
    }
}

/// All colours of a text at once, or none when it is too large for that.
pub fn whole(path: &str, text: &Text, bytes: usize, cancel: &AtomicBool) -> Option<Colours> {
    if bytes > MOST_IN_PAGE {
        return None;
    }
    let language = language(path, text, bytes)?;
    Painter::new(language, false).next(text, cancel, || true)
}

#[cfg(test)]
pub fn whole_with_brackets(path: &str, text: &Text, cancel: &AtomicBool) -> Colours {
    let language = language(path, text, 0).unwrap();
    Painter::new(language, true).next(text, cancel, || true).unwrap()
}

/// The colours of the lines of hunks. They come from the whole files, because a
/// hunk may start inside a comment, and only where the text is still the same.
pub fn of_hunks(path: &str, sheet: &Sheet, sides: (&str, &str), cancel: &AtomicBool) -> Option<Colours> {
    let Kind::Hunks(hunks) = &sheet.kind else { return None };
    let [old, new] = [sides.0, sides.1].map(|side| {
        let text = Text::new(side);
        let colours = whole(path, &text, side.len(), cancel);
        (text, colours)
    });
    if old.1.is_none() && new.1.is_none() {
        return None;
    }
    let mut found = Colours::default();
    for (n, &numbers) in hunks.numbers.iter().enumerate() {
        let (side, number) = if numbers.1 != NONE { (&new, numbers.1) } else { (&old, numbers.0) };
        let line = number.checked_sub(1).filter(|_| number != NONE);
        // The sign comes first, and has a colour of its own. A mark at the
        // start of a file is not in its first line.
        let mut before = 1;
        let mut code = sheet.new.line(n as u32).get(1..).unwrap_or("");
        if let Some(rest) = code.strip_prefix(MARK).filter(|_| number == 1) {
            (code, before) = (rest, 1 + MARK.len_utf8() as u16);
        }
        let tokens = match (line, &side.1) {
            (Some(line), Some(colours)) if side.0.line(line) == code => colours.line(line),
            _ => &[],
        };
        found.push(tokens.iter().filter_map(|token| {
            let start = if token.start == 0 { 1 } else { token.start.checked_add(before)? };
            Some(Token { start, ..*token })
        }));
    }
    Some(found)
}

/// In comments a letter of another language is no surprise.
pub fn is_comment(style: Style) -> bool {
    colour(style) == Rgb { red: 0x60, green: 0x8b, blue: 0x4e }
}

#[cfg(test)]
mod tests {
    use gud_app::diffs::HunkView;

    use super::*;

    fn paint(path: &str, text: &str, brackets: bool) -> Colours {
        let text = Text::new(text);
        let language = language(path, &text, 1).unwrap();
        Painter::new(language, brackets).next(&text, &AtomicBool::new(false), || true).unwrap()
    }

    fn brackets(path: &str, text: &str) -> Vec<(u16, Bracket)> {
        let colours = paint(path, text, true);
        let tokens = colours.tokens.iter().filter(|token| token.bracket != Bracket::None);
        tokens.map(|token| (token.start, token.bracket)).collect()
    }

    #[test]
    fn a_token_is_small() {
        assert_eq!((size_of::<Token>(), size_of::<Option<Token>>() <= 6), (6, true));
    }

    #[test]
    fn brackets_are_coloured_by_how_deep_they_are() {
        use Bracket::{Alone, Level};
        assert_eq!(
            brackets("a.ts", "f([{}])"),
            [(1, Level(0)), (2, Level(1)), (3, Level(2)), (4, Level(2)), (5, Level(1)), (6, Level(0))]
        );
        // Also over lines, and not in a string or a comment.
        assert_eq!(brackets("a.ts", "f(\n\"(\", // (\n)"), [(1, Level(0)), (0, Level(0))]);
        assert_eq!(brackets("a.ts", ")("), [(0, Alone), (1, Level(0))]);
        // One that closes further out ends what is within.
        assert_eq!(brackets("a.ts", "([)("), [(0, Level(0)), (1, Level(1)), (2, Level(0)), (3, Level(0))]);
        assert_eq!(brackets("a.ts", "a < b"), []);
    }

    #[test]
    fn a_text_comes_in_parts() {
        let text = Text::new("/* a\n b */ let c = 1;\n".repeat(100));
        let all = paint("a.ts", &"/* a\n b */ let c = 1;\n".repeat(100), true);
        let mut painter = Painter::new(language("a.ts", &text, 1).unwrap(), true);
        let mut parts = Colours::default();
        let mut count = 0;
        while let Some(part) = painter.next(&text, &AtomicBool::new(false), || false) {
            parts.append(part);
            count += 1;
        }
        assert_eq!((count, parts.len()), (201usize.div_ceil(16), 201));
        assert!(parts.tokens == all.tokens && parts.ends == all.ends);
        let mut painter = Painter::new(language("a.ts", &text, 1).unwrap(), true);
        assert!(painter.next(&text, &AtomicBool::new(true), || true).is_none(), "cancelled");
    }

    #[test]
    fn hunks_are_coloured_as_part_of_their_file() {
        let old = "/*\nin a comment\n*/\nlet a = 1;\r\n";
        let new = "/*\nin a comment\n*/\nlet b = 1;\r\n";
        let lines = [" in a comment", " */", "-let a = 1;\r", "+let b = 1;\r", " let gone;"];
        let hunk = HunkView { header: "@@ -2,4 +2,4 @@".into(), lines: lines.map(str::to_owned).to_vec() };
        let sheet = Sheet::hunks(vec![hunk], true);
        let cancel = AtomicBool::new(false);
        let found = of_hunks("a.ts", &sheet, (old, new), &cancel).unwrap();
        assert_eq!(found.line(0), []);
        assert_eq!(colour(found.line(1)[0].style), Rgb { red: 0x60, green: 0x8b, blue: 0x4e });
        assert_eq!((found.line(3)[0].start, found.line(4)[0].start), (1, 1));
        assert_eq!(colour(found.line(3)[0].style), Rgb { red: 0x56, green: 0x9c, blue: 0xd6 });
        assert_eq!(found.line(5), [], "the file changed meanwhile");
        assert!(of_hunks("a.unknown", &sheet, (old, new), &cancel).is_none());

        // A mark at the start is shown when it is new, and is no part of the code.
        let lines = ["-let a;", "+\u{feff}let a;"].map(str::to_owned).to_vec();
        let sheet = Sheet::hunks(vec![HunkView { header: "@@ -1 +1 @@".into(), lines }], true);
        let found = of_hunks("a.ts", &sheet, ("let a;", "\u{feff}let a;"), &cancel).unwrap();
        let starts = |line| found.line(line).iter().map(|token| token.start).collect::<Vec<_>>();
        assert_eq!(starts(1)[..2], [1, 4]);
        assert_eq!(starts(2)[..2], [1, 7]);
    }
}
