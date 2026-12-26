//! Where the keyboard goes in a text, as in Monaco.

use std::ops::Range;

use gud_diff::Side;

use super::sheet::{Place, Sheet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Left,
    Right,
    WordLeft,
    WordRight,
    /// So many rows down, or up when negative, also within a line that wraps.
    Rows(i32),
    RowStart,
    RowEnd,
    First,
    Last,
}

pub fn step(key: &str, control: bool, alt: bool, page: u32) -> Option<Step> {
    if alt {
        return None;
    }
    let page = page as i32;
    Some(match (key, control) {
        ("left", false) => Step::Left,
        ("left", true) => Step::WordLeft,
        ("right", false) => Step::Right,
        ("right", true) => Step::WordRight,
        ("up", false) => Step::Rows(-1),
        ("down", false) => Step::Rows(1),
        ("pageup", false) => Step::Rows(-page),
        ("pagedown", false) => Step::Rows(page),
        ("home", false) => Step::RowStart,
        ("end", false) => Step::RowEnd,
        ("home", true) => Step::First,
        ("end", true) => Step::Last,
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Blank,
    Sign,
    Word,
}

fn class(char: char) -> Class {
    match char {
        ' ' | '\t' | '\r' => Class::Blank,
        _ if char.is_ascii_punctuation() && char != '_' => Class::Sign,
        _ => Class::Word,
    }
}

/// Characters that belong to the one before, such as accents.
fn continues(char: char) -> bool {
    matches!(char, '\u{300}'..='\u{36f}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}'
        | '\u{20d0}'..='\u{20ff}')
}

fn right_of(line: &str, byte: usize) -> usize {
    let mut rest = line.get(byte..).unwrap_or("").char_indices();
    let mut before = rest.next().map(|(_, char)| char);
    for (at, char) in rest {
        if !continues(char) && before != Some('\u{200d}') {
            return byte + at;
        }
        before = Some(char);
    }
    line.len()
}

fn left_of(line: &str, byte: usize) -> usize {
    // From the start, because only from there it is known what belongs together.
    // Long lines are taken from a place that is far enough before.
    let from = super::line::floor(line, byte.saturating_sub(256));
    let mut at = from;
    loop {
        let next = right_of(line, at);
        if next >= byte || next == at {
            return at;
        }
        at = next;
    }
}

/// The word at a place, or what lies between two words there.
pub fn word_at(line: &str, byte: usize) -> Range<usize> {
    let byte = super::line::floor(line, byte);
    let (before, after) = line.split_at_checked(byte).unwrap_or((line, ""));
    // Between two kinds a word counts more than what is beside it.
    let next = after.chars().next().map(class);
    let last = before.chars().next_back().map(class);
    let kind = match (last, next) {
        (Some(Class::Word), Some(next)) if next != Class::Word => Class::Word,
        (_, Some(next)) => next,
        (Some(last), None) => last,
        (None, None) => return 0..0,
    };
    let same = |char: &char| class(*char) == kind;
    let left: usize = before.chars().rev().take_while(same).map(char::len_utf8).sum();
    let right: usize = after.chars().take_while(same).map(char::len_utf8).sum();
    byte - left..byte + right
}

/// Whether there is a word here, whose other places are marked.
pub fn is_word(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|char| class(char) == Class::Word)
}

fn word_left(line: &str, byte: usize) -> usize {
    let mut rest = line.get(..byte).unwrap_or("").chars().rev().peekable();
    let mut at = byte;
    while let Some(blank) = rest.next_if(|&char| class(char) == Class::Blank) {
        at -= blank.len_utf8();
    }
    let Some(&first) = rest.peek() else { return at };
    while let Some(char) = rest.next_if(|&char| class(char) == class(first)) {
        at -= char.len_utf8();
    }
    at
}

fn word_right(line: &str, byte: usize) -> usize {
    let mut rest = line.get(byte..).unwrap_or("").chars().peekable();
    let mut at = byte;
    while let Some(blank) = rest.next_if(|&char| class(char) == Class::Blank) {
        at += blank.len_utf8();
    }
    let Some(&first) = rest.peek() else { return at };
    while let Some(char) = rest.next_if(|&char| class(char) == class(first)) {
        at += char.len_utf8();
    }
    at
}

/// The place after a step that does not depend on how the text is laid out.
pub fn moved(sheet: &Sheet, from: Place, side: Option<Side>, step: Step) -> Place {
    let line = sheet.at(from.flat, side);
    let byte = from.byte as usize;
    let at = |byte: usize| Place { flat: from.flat, byte: byte as u32 };
    let above = || {
        let flat = sheet.beside(from.flat, side, false)?;
        Some(Place { flat, byte: sheet.at(flat, side).len() as u32 })
    };
    let below = || Some(Place { flat: sheet.beside(from.flat, side, true)?, byte: 0 });
    match step {
        Step::Left if byte == 0 => above().unwrap_or(from),
        Step::Left => at(left_of(line, byte)),
        Step::Right if byte >= line.len() => below().unwrap_or(from),
        Step::Right => at(right_of(line, byte)),
        Step::WordLeft if byte == 0 => above().unwrap_or(from),
        Step::WordLeft => at(word_left(line, byte)),
        Step::WordRight if byte >= line.len() => below().unwrap_or(from),
        Step::WordRight => at(word_right(line, byte)),
        Step::First => sheet.first(side),
        Step::Last => sheet.last(side),
        Step::Rows(_) | Step::RowStart | Step::RowEnd => from,
    }
}

#[cfg(test)]
mod tests {
    use gud_diff::Text;

    use super::*;

    #[test]
    fn words_end_where_monaco_ends_them() {
        let line = "let größe_2 = a.b(\"x\");";
        let word = |at: usize| &line[word_at(line, at)];
        assert_eq!([word(0), word(3), word(4), word(10)], ["let", "let", "größe_2", "größe_2"]);
        assert_eq!([word(14), word(15)], ["=", " "]);
        assert_eq!(&line[word_at(line, line.len())], "\");");
        assert_eq!(word_at("", 3), 0..0);
        assert!(is_word("größe_2") && !is_word("a.b") && !is_word(""));
    }

    #[test]
    fn steps_go_over_lines_and_characters() {
        let sheet = Sheet::file("a.ts", Text::new("ab cd\ne\u{301}👩\u{200d}🚀f\n\nx"));
        let place = |flat, byte| Place { flat, byte };
        let go = |from, step| moved(&sheet, from, None, step);
        assert_eq!(go(place(0, 5), Step::Right), place(1, 0));
        assert_eq!(go(place(1, 0), Step::Left), place(0, 5));
        // An accent and a joined emoji are one step.
        assert_eq!(go(place(1, 0), Step::Right), place(1, 3));
        assert_eq!(go(place(1, 3), Step::Right), place(1, 14));
        assert_eq!(go(place(1, 14), Step::Left), place(1, 3));
        assert_eq!(go(place(0, 0), Step::WordRight), place(0, 2));
        assert_eq!(go(place(0, 2), Step::WordRight), place(0, 5));
        assert_eq!(go(place(0, 5), Step::WordLeft), place(0, 3));
        assert_eq!(go(place(0, 0), Step::Left), place(0, 0));
        assert_eq!((go(place(1, 1), Step::First), go(place(1, 1), Step::Last)), (place(0, 0), place(3, 1)));
        assert_eq!(go(place(3, 1), Step::Right), place(3, 1));
    }
}
