//! The text that copying gives.

use super::fed;
use crate::{Select, Spot};

fn at(row: i32, column: u16) -> Spot {
    Spot { row, column, right_half: false }
}

/// Selects from one cell up to, without it, another.
#[track_caller]
fn copied(columns: u16, output: &str, from: (i32, u16), to: (i32, u16), block: bool) -> Option<String> {
    let mut fed = fed(columns, 6, output);
    fed.emulator.select(Select::Press { at: at(from.0, from.1), clicks: 1, block });
    fed.emulator.select(Select::Drag { at: at(to.0, to.1) });
    fed.emulator.selected_text()
}

#[test]
fn lines_end_as_windows_ends_them_and_without_blanks() {
    let output = "one   \r\n\x1b[44m  two\x1b[K\x1b[0m\r\n\r\nthree";
    assert_eq!(copied(20, output, (0, 1), (3, 3), false).unwrap(), "ne\r\n  two\r\n\r\nthr");
}

#[test]
fn wrapped_lines_are_one() {
    let output = "0123456789abc\r\nnext";
    assert_eq!(copied(5, output, (0, 0), (3, 4), false).unwrap(), "0123456789abc\r\nnext");
    // Also upwards.
    assert_eq!(copied(5, output, (3, 4), (0, 0), false).unwrap(), "0123456789abc\r\nnext");
}

#[test]
fn a_wide_character_is_copied_whole() {
    let output = "a日本b";
    assert_eq!(copied(20, output, (0, 0), (0, 6), false).unwrap(), "a日本b");
    assert_eq!(copied(20, output, (0, 1), (0, 3), false).unwrap(), "日");
    // One that did not fit at the end of a row leaves no blank.
    assert_eq!(copied(4, "abc日d", (0, 0), (1, 3), false).unwrap(), "abc日d");
}

#[test]
fn a_rectangle() {
    let output = "abcdef\r\nab\r\n0123456789xyz";
    assert_eq!(copied(10, output, (0, 1), (2, 4), true).unwrap(), "bcd\r\nb\r\n123");
    // From any corner.
    assert_eq!(copied(10, output, (2, 4), (0, 1), true).unwrap(), "bcd\r\nb\r\n123");
}

#[test]
fn marks_and_no_break_spaces() {
    assert_eq!(copied(20, "e\u{301}\u{a0}x", (0, 0), (0, 3), false).unwrap(), "e\u{301} x");
}

#[test]
fn nothing_is_not_copied() {
    assert_eq!(copied(20, "text", (0, 2), (0, 2), false), None);
    assert_eq!(copied(20, "text", (2, 1), (2, 5), false), None);
    assert_eq!(fed(20, 2, "text").emulator.selected_text(), None);
}

#[test]
fn everything() {
    let mut fed = fed(10, 2, "one\r\ntwo\r\nthree\r\nfour");
    fed.emulator.select(Select::All);
    assert_eq!(fed.emulator.selected_text().unwrap(), "one\r\ntwo\r\nthree\r\nfour");
}
