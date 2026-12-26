//! The colours of source code, the same as in the web interface: Monaco's own
//! language definitions, run without Monaco.
//!
//! ```
//! use gud_highlight::{colour, language_of, Highlighter, State};
//!
//! let highlighter = Highlighter::new(language_of("src/main.rs", "").unwrap());
//! let mut state = State::default();
//! for line in ["/* a comment", "goes on */ fn main() {}"] {
//!     let (tokens, after) = highlighter.line(line, &state);
//!     for token in tokens {
//!         let _ = (token.start, colour(token.style));
//!     }
//!     state = after;
//! }
//! ```

#![deny(clippy::unwrap_used, clippy::indexing_slicing)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::indexing_slicing))]

mod grammar;
mod json;
mod languages;
mod regex;
mod state;
mod theme;

pub use languages::{language_of, LanguageId};
pub use state::State;
pub use theme::{colour, Rgb, Style};

#[doc(hidden)]
pub use languages::monaco_version;

use grammar::{tokenize, Budget, Sink};

/// Lines with this many UTF-16 units and more are plain, as in Monaco.
pub const MAX_LINE: usize = 20_000;

/// A stretch of a line in one style, up to the next one or the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    /// In bytes, at the beginning of a character.
    pub start: u32,
    pub style: Style,
}

/// Colours files of one language. Its grammar, and those of languages inside
/// it, are compiled as lines need them, which takes some milliseconds in all,
/// and are then shared: making a second highlighter costs nothing.
#[derive(Clone, Copy, Debug)]
pub struct Highlighter {
    language: LanguageId,
}

impl Highlighter {
    pub fn new(language: LanguageId) -> Highlighter {
        Highlighter { language }
    }

    /// The tokens of a line, given without its ending, and the state for the
    /// line after it. The first line of a file has the default state.
    ///
    /// Never fails: a line that is too long, takes too long or is too much for
    /// the grammar is plain and leaves the state as it was.
    ///
    /// A line has a time limit, so that it never takes more than 50 ms. Lines
    /// of many thousand characters can reach it, or the limit for going back in
    /// a pattern, where Monaco still finds colours: a paragraph of
    /// reStructuredText on a slow computer, an unclosed `**` in Markdown, prose
    /// in an Elixir string. So can any line that long when more than eight
    /// threads colour the same language, because they then share too little.
    ///
    /// The first lines of a language can take longer than that on a slow or busy
    /// computer, because they compile what they need of the grammar, or wait
    /// for another thread that does. That time does not count: the tokens are
    /// the same as later.
    pub fn line(&self, line: &str, state: &State) -> (Vec<Token>, State) {
        let mut styles = Styles(Vec::new());
        match self.run(line, state, &mut styles) {
            Some((after, changed)) => {
                if let Some(text) = changed {
                    styles.move_back(line, &text);
                }
                (styles.0, after)
            }
            None if line.is_empty() => (Vec::new(), state.clone()),
            None => (vec![Token { start: 0, style: Style::PLAIN }], state.clone()),
        }
    }

    /// The tokens as Monaco names them, with offsets in UTF-16 units. `None`
    /// for a line that is plain because something went wrong.
    #[doc(hidden)]
    pub fn names(&self, line: &str, state: &State) -> Option<(Vec<(u32, String)>, State)> {
        let mut names = Names::default();
        let (after, text) = self.run(line, state, &mut names)?;
        // Tokens come in order, so one way through the text is enough.
        let mut characters = text.as_deref().unwrap_or(line).chars();
        let (mut bytes, mut units) = (0, 0);
        let mut units_at = |at: usize| {
            while bytes < at {
                let Some(c) = characters.next() else { break };
                bytes += c.len_utf8();
                // In the text with halves each character is one unit.
                units += if text.is_some() { 1 } else { c.len_utf16() as u32 };
            }
            units
        };
        Some((names.tokens.into_iter().map(|(at, name)| (units_at(at), name)).collect(), after))
    }

    /// Also gives the text the offsets are for if it is not the line itself.
    fn run(&self, line: &str, state: &State, sink: &mut dyn Sink) -> Option<(State, Option<String>)> {
        // A character has at most three bytes for each of its units.
        if line.len() >= MAX_LINE && (line.len() > 3 * MAX_LINE || line.encode_utf16().count() >= MAX_LINE) {
            sink.token(0, "", Style::PLAIN, None);
            return Some((state.clone(), None));
        }
        let whole = self.language.grammar().is_none_or(|grammar| grammar.whole_characters());
        let halves = if whole { None } else { regex::halves(line) };
        let text = halves.as_deref().unwrap_or(line);
        let after = tokenize(self.language, text, state, 0, 0, &mut Budget::new(text), sink).ok()?;
        Some((after, halves))
    }
}

struct Styles(Vec<Token>);

impl Sink for Styles {
    fn token(&mut self, start: usize, _: &str, style: Style, _: Option<LanguageId>) {
        // Lines are far shorter than that.
        let start = u32::try_from(start).unwrap_or(u32::MAX);
        if self.0.last().is_some_and(|last| last.start == start) {
            self.0.pop();
        }
        if self.0.last().is_none_or(|last| last.style != style) {
            self.0.push(Token { start, style });
        }
    }

    fn part(&mut self) {}
}

impl Styles {
    /// From offsets in `text`, in which halves stand for some characters of
    /// `line`, to offsets in `line`. A token that begins in the middle of a
    /// character begins after it.
    fn move_back(&mut self, line: &str, text: &str) {
        let mut characters = line.chars();
        let mut units = text.chars();
        let (mut in_line, mut in_text) = (0, 0);
        for token in &mut self.0 {
            while in_text < token.start as usize {
                let Some(c) = characters.next() else { break };
                in_line += c.len_utf8();
                in_text += units.by_ref().take(c.len_utf16()).map(char::len_utf8).sum::<usize>();
            }
            token.start = in_line as u32;
        }
        // Two that now begin at the same place: the second is what is left.
        let mut kept: Vec<Token> = Vec::with_capacity(self.0.len());
        for token in self.0.drain(..).filter(|token| (token.start as usize) < line.len()) {
            if kept.last().is_some_and(|last| last.start == token.start) {
                kept.pop();
            }
            if kept.last().is_none_or(|last| last.style != token.style) {
                kept.push(token);
            }
        }
        self.0 = kept;
    }
}

#[derive(Default)]
struct Names {
    tokens: Vec<(usize, String)>,
    /// The language of the last token, if the next one may continue it.
    last: Option<Option<LanguageId>>,
}

impl Sink for Names {
    fn token(&mut self, start: usize, name: &str, _: Style, language: Option<LanguageId>) {
        if self.last == Some(language) && self.tokens.last().is_some_and(|(_, last)| last == name) {
            return;
        }
        self.last = Some(language);
        self.tokens.push((start, name.to_string()));
    }

    fn part(&mut self) {
        self.last = None;
    }
}
