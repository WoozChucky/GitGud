//! JSON, which Monaco colours with a scanner instead of a grammar.
//!
//! Follows `languages/features/json/tokenization.js` of Monaco and `scanner.js`
//! of jsonc-parser (both MIT, Copyright (c) Microsoft Corporation).

/// Levels whether of an array or an object is remembered for. Deeper ones are
/// only counted, and taken for objects.
const MAX_LEVELS: u32 = 64 * 64;

/// Between two lines.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Json {
    error: Error,
    after_colon: bool,
    levels: Levels,
}

/// What is wrong with the last token of a line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Error {
    #[default]
    None,
    /// The next line goes on with the comment.
    OpenComment,
    /// The next line goes on with the string.
    OpenString,
    Number,
    Unicode,
    Escape,
    Character,
}

/// The brackets that are open, one bit each: set for an array.
#[derive(Clone, Debug, Default, PartialEq)]
struct Levels {
    count: u32,
    arrays: Vec<u64>,
}

impl Levels {
    fn push(&mut self, array: bool) {
        if self.count < MAX_LEVELS {
            let (word, bit) = (self.count as usize / 64, self.count % 64);
            if self.arrays.len() <= word {
                self.arrays.resize(word + 1, 0);
            }
            if let Some(word) = self.arrays.get_mut(word) {
                *word = *word & !(1 << bit) | u64::from(array) << bit;
            }
        }
        self.count = self.count.saturating_add(1);
    }

    fn pop(&mut self) {
        self.count = self.count.saturating_sub(1);
        // Equal levels must compare equal, whatever was there before.
        if self.count < MAX_LEVELS {
            let (words, bit) = (self.count as usize / 64, self.count % 64);
            self.arrays.truncate(words + usize::from(bit > 0));
            if let (Some(last), true) = (self.arrays.last_mut(), bit > 0) {
                *last &= (1 << bit) - 1;
            }
        }
    }

    fn array_at(&self, level: u32) -> bool {
        self.arrays
            .get(level as usize / 64)
            .is_some_and(|word| level < MAX_LEVELS && word >> (level % 64) & 1 == 1)
    }

    /// Monaco compares the levels from the inside out and only as far as both go.
    fn seem_equal(&self, other: &Levels) -> bool {
        (self.count == 0) == (other.count == 0)
            && (1..=self.count.min(other.count))
                .take(MAX_LEVELS as usize)
                .all(|up| self.array_at(self.count - up) == other.array_at(other.count - up))
    }

    fn in_array(&self) -> bool {
        self.count.checked_sub(1).is_some_and(|top| self.array_at(top))
    }
}

struct Scanner<'a> {
    text: &'a [u8],
    at: usize,
}

impl Scanner<'_> {
    /// 0 past the end, which stands for no sign the scanner looks for.
    fn byte(&self, ahead: usize) -> u8 {
        self.text.get(self.at + ahead).copied().unwrap_or(0)
    }

    fn while_byte(&mut self, wanted: impl Fn(u8) -> bool) {
        while self.at < self.text.len() && wanted(self.byte(0)) {
            self.at += 1;
        }
    }

    /// After the opening quote.
    fn string(&mut self) -> Error {
        let mut error = Error::None;
        while self.at < self.text.len() {
            match self.byte(0) {
                b'"' => {
                    self.at += 1;
                    return error;
                }
                b'\\' => {
                    self.at += 1;
                    let escaped = self.byte(0);
                    self.at += 1;
                    if escaped == b'u' {
                        let end = self.at + 4;
                        while self.at < end && self.byte(0).is_ascii_hexdigit() {
                            self.at += 1;
                        }
                        if self.at < end {
                            error = Error::Unicode;
                        }
                    } else if !matches!(escaped, b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') {
                        error = Error::Escape;
                    }
                }
                b'\n' | b'\r' => break,
                byte => {
                    if byte < 0x20 {
                        error = Error::Character;
                    }
                    self.at += 1;
                }
            }
        }
        Error::OpenString
    }

    fn number(&mut self) -> Error {
        if self.byte(0) == b'0' {
            self.at += 1;
        } else {
            self.while_byte(|byte| byte.is_ascii_digit());
        }
        if self.byte(0) == b'.' {
            self.at += 1;
            if !self.byte(0).is_ascii_digit() {
                return Error::Number;
            }
            self.while_byte(|byte| byte.is_ascii_digit());
        }
        if matches!(self.byte(0), b'e' | b'E') {
            self.at += 1;
            if matches!(self.byte(0), b'+' | b'-') {
                self.at += 1;
            }
            if !self.byte(0).is_ascii_digit() {
                return Error::Number;
            }
            self.while_byte(|byte| byte.is_ascii_digit());
        }
        Error::None
    }

    /// After the opening `/*`.
    fn comment(&mut self) -> Error {
        while self.at + 1 < self.text.len() {
            if self.byte(0) == b'*' && self.byte(1) == b'/' {
                self.at += 2;
                return Error::None;
            }
            self.at += 1;
        }
        self.at = self.text.len();
        Error::OpenComment
    }
}

impl Json {
    /// Gives the start and the name of each token to `emit`.
    pub fn line(&self, line: &str, mut emit: impl FnMut(usize, &'static str)) -> Json {
        // What is open goes on as if it began here.
        let opening = match self.error {
            Error::OpenComment => "/*",
            Error::OpenString => "\"",
            _ => "",
        };
        let text = format!("{opening}{line}");
        let mut scanner = Scanner { text: text.as_bytes(), at: 0 };
        let mut state = self.clone();
        while scanner.at < scanner.text.len() {
            let start = scanner.at;
            state.error = Error::None;
            let byte = scanner.byte(0);
            let mut after_colon = false;
            let name = match (byte, scanner.byte(1)) {
                (b' ' | b'\t', _) => {
                    scanner.while_byte(|byte| matches!(byte, b' ' | b'\t'));
                    after_colon = state.after_colon;
                    ""
                }
                (b'\n' | b'\r', _) => {
                    scanner.at += 1;
                    after_colon = state.after_colon;
                    ""
                }
                (b'{' | b'}' | b'[' | b']', _) => {
                    scanner.at += 1;
                    match byte {
                        b'{' | b'[' => state.levels.push(byte == b'['),
                        _ => state.levels.pop(),
                    }
                    if matches!(byte, b'{' | b'}') {
                        "delimiter.bracket.json"
                    } else {
                        "delimiter.array.json"
                    }
                }
                (b':', _) => {
                    scanner.at += 1;
                    after_colon = true;
                    "delimiter.colon.json"
                }
                (b',', _) => {
                    scanner.at += 1;
                    "delimiter.comma.json"
                }
                (b'"', _) => {
                    scanner.at += 1;
                    state.error = scanner.string();
                    if state.after_colon || state.levels.in_array() {
                        "string.value.json"
                    } else {
                        "string.key.json"
                    }
                }
                (b'/', b'/') => {
                    scanner.while_byte(|byte| !matches!(byte, b'\n' | b'\r'));
                    after_colon = state.after_colon;
                    "comment.line.json"
                }
                (b'/', b'*') => {
                    scanner.at += 2;
                    state.error = scanner.comment();
                    after_colon = state.after_colon;
                    "comment.block.json"
                }
                (b'/', _) => {
                    scanner.at += 1;
                    after_colon = state.after_colon;
                    ""
                }
                (b'0'..=b'9', _) | (b'-', b'0'..=b'9') => {
                    scanner.at += usize::from(byte == b'-');
                    state.error = scanner.number();
                    "number.json"
                }
                (b'-', _) => {
                    scanner.at += 1;
                    after_colon = state.after_colon;
                    ""
                }
                _ => {
                    scanner.while_byte(|byte| {
                        !matches!(
                            byte,
                            b' ' | b'\t'
                                | b'\n'
                                | b'\r'
                                | b'}'
                                | b']'
                                | b'{'
                                | b'['
                                | b'"'
                                | b':'
                                | b','
                                | b'/'
                        )
                    });
                    if matches!(text.get(start..scanner.at), Some("true" | "false" | "null")) {
                        "keyword.json"
                    } else {
                        after_colon = state.after_colon;
                        ""
                    }
                }
            };
            state.after_colon = after_colon;
            emit(start.saturating_sub(opening.len()), name);
        }
        // Monaco keeps the old state when the new one seems the same, even if it
        // is deeper. So an array in an array does not count when it begins on a
        // line of its own, and what follows it may have the colour of a key.
        let same = state.error == self.error
            && state.after_colon == self.after_colon
            && state.levels.seem_equal(&self.levels);
        if same {
            self.clone()
        } else {
            state
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_that_are_the_same_compare_equal() {
        let mut levels = Levels::default();
        for i in 0..200 {
            levels.push(i % 3 == 0);
            assert_eq!(levels.in_array(), i % 3 == 0);
        }
        for i in (0..200).rev() {
            assert_eq!(levels.in_array(), i % 3 == 0);
            levels.pop();
        }
        levels.pop();
        assert_eq!(levels, Levels::default());
    }

    #[test]
    fn deep_nesting_takes_little_memory() {
        let mut state = Json::default();
        for _ in 0..200 {
            state = state.line(&"[[{".repeat(5_000), |_, _| {});
            state = state.line(&"{[".repeat(5_000), |_, _| {});
        }
        assert!(state.levels.count > MAX_LEVELS);
        assert_eq!(state.levels.arrays.len(), 64);
        for _ in 0..500 {
            state = state.line(&"]".repeat(10_001), |_, _| {});
        }
        assert_eq!(state, Json::default());
    }

    #[test]
    fn an_array_on_its_own_line_is_forgotten_as_in_monaco() {
        let mut state = Json::default();
        let mut names = Vec::new();
        for line in ["[", "  [", "    1", "  ],", "\"x\""] {
            state = state.line(line, |_, name| names.push(name));
        }
        assert_eq!(names.last(), Some(&"string.key.json"));
    }
}
