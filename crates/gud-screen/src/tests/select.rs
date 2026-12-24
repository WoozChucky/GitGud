//! Selecting with the mouse.

use super::{fed, Fed};
use crate::{drag_scroll, Scroll, Select, Spot};

fn left(row: i32, column: u16) -> Spot {
    Spot { row, column, right_half: false }
}

fn right(row: i32, column: u16) -> Spot {
    Spot { row, column, right_half: true }
}

impl Fed {
    fn click(&mut self, at: Spot, clicks: u8) -> Option<String> {
        self.emulator.select(Select::Press { at, clicks, block: false });
        self.emulator.selected_text()
    }

    fn drag(&mut self, at: Spot) -> Option<String> {
        self.emulator.select(Select::Drag { at });
        self.emulator.selected_text()
    }

    fn extend(&mut self, at: Spot) -> Option<String> {
        self.emulator.select(Select::Extend { at });
        self.emulator.selected_text()
    }
}

#[test]
fn half_a_cell_decides() {
    let mut fed = fed(20, 3, "0123456789");
    fed.click(left(0, 2), 1);
    assert_eq!(fed.drag(left(0, 4)).unwrap(), "23");
    assert_eq!(fed.drag(right(0, 4)).unwrap(), "234");
    fed.click(right(0, 2), 1);
    assert_eq!(fed.drag(right(0, 4)).unwrap(), "34");
    assert_eq!(fed.drag(left(0, 0)).unwrap(), "012");
    assert_eq!(fed.drag(right(0, 2)), None);
}

#[test]
fn a_wide_character_is_taken_whole() {
    let mut fed = fed(20, 3, "a日本b");
    fed.click(right(0, 2), 1);
    assert_eq!(fed.drag(left(0, 5)).unwrap(), "本");
    let selected = fed.snapshot().selected.unwrap();
    assert_eq!(selected.columns(0), 3..5);
}

#[test]
fn two_clicks_take_a_word() {
    let mut fed = fed(40, 3, "git log --oneline 'src/main.rs'  (done)");
    assert_eq!(fed.click(left(0, 1), 2).unwrap(), "git");
    assert_eq!(fed.click(right(0, 12), 2).unwrap(), "--oneline");
    assert_eq!(fed.click(left(0, 22), 2).unwrap(), "src/main.rs");
    // A bracket takes the word next to it; nothing jumps to its other end.
    assert_eq!(fed.click(left(0, 33), 2).unwrap(), "(done");
    // Blanks give the run of them, of which nothing is copied at the end.
    fed.click(left(0, 32), 2);
    assert_eq!(fed.snapshot().selected.unwrap().columns(0), 31..33);
}

#[test]
fn a_word_goes_on_in_the_next_row() {
    let mut fed = fed(5, 5, "ab cdefghijkl mn");
    assert_eq!(fed.click(left(1, 2), 2).unwrap(), "cdefghijkl");
    assert_eq!(fed.click(left(0, 3), 2).unwrap(), "cdefghijkl");
    assert_eq!(fed.click(left(2, 1), 2).unwrap(), "cdefghijkl");
}

#[test]
fn dragging_after_two_clicks_goes_by_words() {
    let mut fed = fed(40, 3, "one two three four\r\nfive six");
    assert_eq!(fed.click(left(0, 9), 2).unwrap(), "three");
    assert_eq!(fed.drag(left(0, 15)).unwrap(), "three four");
    assert_eq!(fed.drag(left(0, 5)).unwrap(), "two three");
    assert_eq!(fed.drag(left(0, 1)).unwrap(), "one two three");
    assert_eq!(fed.drag(left(0, 10)).unwrap(), "three");
    assert_eq!(fed.drag(left(1, 6)).unwrap(), "three four\r\nfive six");
}

#[test]
fn three_clicks_take_the_line() {
    let mut fed = fed(5, 6, "first\r\n0123456789ab\r\nlast");
    assert_eq!(fed.click(left(2, 1), 3).unwrap(), "0123456789ab");
    assert_eq!(fed.drag(left(4, 0)).unwrap(), "0123456789ab\r\nlast");
    assert_eq!(fed.drag(left(0, 3)).unwrap(), "first\r\n0123456789ab");
    assert_eq!(fed.drag(left(2, 0)).unwrap(), "0123456789ab");
}

#[test]
fn shift_extends_what_is_there() {
    let mut fed = fed(20, 3, "0123456789");
    assert_eq!(fed.extend(left(0, 4)), None);
    fed.click(left(0, 2), 1);
    fed.drag(left(0, 4));
    assert_eq!(fed.extend(left(0, 7)).unwrap(), "23456");
    assert_eq!(fed.extend(left(0, 0)).unwrap(), "01");
}

#[test]
fn dragging_out_of_the_text_reaches_its_edges() {
    let mut fed = fed(10, 3, "one\r\ntwo\r\nthree");
    fed.click(left(1, 1), 1);
    assert_eq!(fed.drag(left(-5, 7)).unwrap(), "one\r\nt");
    assert_eq!(fed.drag(left(99, 0)).unwrap(), "wo\r\nthree");
    assert_eq!(fed.drag(left(1, u16::MAX)).unwrap(), "wo");
    for row in [i32::MIN, i32::MAX] {
        for clicks in 1..=3 {
            fed.click(left(row, u16::MAX), clicks);
            fed.drag(right(-row.max(-i32::MAX), 0));
        }
    }
}

#[test]
fn dragging_scrolls_faster_further_out() {
    assert_eq!(drag_scroll(0.0), 0);
    assert_eq!(drag_scroll(-1.0), 1);
    assert_eq!(drag_scroll(1.0), -1);
    assert_eq!(drag_scroll(-25.0), 8);
    assert_eq!(drag_scroll(-50.0), 15);
    assert_eq!(drag_scroll(5000.0), -15);
    assert_eq!(drag_scroll(f32::NAN), 0);
}

#[test]
fn a_selection_moves_with_its_text() {
    let mut fed = fed(10, 3, "one\r\ntwo\r\nthree");
    fed.click(left(1, 0), 2);
    fed.feed("\r\nfour\r\nfive");
    assert_eq!(fed.emulator.selected_text().unwrap(), "two");
    assert!(fed.snapshot().selected.is_none());
    fed.emulator.scroll(&mut Default::default(), Scroll::Lines(1));
    let selected = fed.snapshot().selected.unwrap();
    assert_eq!((selected.rows(), selected.columns(0)), (0..1, 0..3));
}

#[test]
fn what_ends_a_selection_and_what_does_not() {
    let selected = |output: &str| {
        let mut fed = fed(10, 3, "one\r\ntwo\r\nthree");
        fed.click(left(0, 0), 2);
        fed.feed(output);
        fed.emulator.selected_text().is_some()
    };
    // A shell that redraws its line, or a program that updates another.
    assert!(selected("\x1b[3;1H\x1b[Kagain"));
    assert!(selected("\x1b[3;1H\x1b[J"));
    assert!(selected("\x1b[3;1H\x1b[M\x1b[L"));
    assert!(!selected("\x1b[?1049h"));
    assert!(!selected("\x1b[?1000h"));
}

#[test]
fn a_click_with_alt_moves_the_shells_cursor() {
    let moved = |columns, output: &str, at| {
        let mut fed = fed(columns, 5, output);
        String::from_utf8(fed.emulator.select(Select::MoveCursor { at }).unwrap_or_default()).unwrap()
    };
    assert_eq!(moved(20, "$ abc", left(0, 3)), "\x1b[D\x1b[D");
    assert_eq!(moved(20, "$ abc\x1b[1;1H", left(0, 3)), "\x1b[C\x1b[C\x1b[C");
    assert_eq!(moved(20, "\x1b[?1h$ abc", left(0, 4)), "\x1bOD");
    // Over a wrapped line.
    assert_eq!(moved(5, "0123456", left(0, 4)), "\x1b[D".repeat(3));
    // In an editor by lines.
    assert_eq!(
        moved(20, "\x1b[?1049h\x1b[Hone\r\ntwo\r\nthree", left(0, 2)),
        "\x1b[A\x1b[A\x1b[D\x1b[D\x1b[D"
    );
    assert_eq!(moved(20, "$ abc", left(-1, 0)), "");
    assert_eq!(moved(20, "$ abc", left(0, 999)), "");
}
