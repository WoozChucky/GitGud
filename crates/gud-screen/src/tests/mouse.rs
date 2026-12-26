//! The mouse in programs that use it, and the wheel.

use super::{fed, Fed};
use crate::mouse::Pointer;
use crate::{Action, Button, Modifiers, Mouse, Scroll};

const NONE: Modifiers = Modifiers { shift: false, alt: false, ctrl: false };

struct Hand {
    fed: Fed,
    pointer: Pointer,
}

fn hand(modes: &str) -> Hand {
    Hand { fed: fed(300, 5, &format!("a\r\nb\r\nc\r\nd\r\ne\r\nf\r\ng{modes}")), pointer: Pointer::default() }
}

impl Hand {
    /// `None` when it was not for the program.
    fn does(&mut self, action: Action, column: u16, row: u16, modifiers: Modifiers) -> Option<String> {
        let (x, y) = (u32::from(column) * 7 + 3, u32::from(row) * 15 + 4);
        let sent =
            self.fed.emulator.mouse(&mut self.pointer, Mouse { action, column, row, x, y, modifiers })?;
        Some(sent.into_iter().map(char::from).collect())
    }

    fn wheel(&mut self, lines: f32, modifiers: Modifiers) -> String {
        let by = Scroll::Wheel { lines, column: 2, row: 1, x: 17, y: 19, modifiers };
        self.scroll(by)
    }

    fn scroll(&mut self, by: Scroll) -> String {
        String::from_utf8(self.fed.emulator.scroll(&mut self.pointer, by)).unwrap()
    }

    fn offset(&self) -> usize {
        self.fed.snapshot().offset
    }
}

use Action::{Move, Press, Release};
use Button::{Left, Middle, Right};

#[test]
fn without_a_program_that_wants_it_the_mouse_selects() {
    let mut hand = hand("");
    assert_eq!(hand.does(Press(Left), 1, 1, NONE), None);
    assert_eq!(hand.does(Release(Left), 1, 1, NONE), None);
}

#[test]
fn clicks() {
    let mut hand = hand("\x1b[?1000h\x1b[?1006h");
    let sent = |text: &str| Some(text.to_owned());
    assert_eq!(hand.does(Press(Left), 4, 1, NONE), sent("\x1b[<0;5;2M"));
    assert_eq!(hand.does(Move(Some(Left)), 5, 1, NONE), sent(""));
    assert_eq!(hand.does(Release(Left), 5, 1, NONE), sent("\x1b[<0;6;2m"));
    assert_eq!(hand.does(Press(Middle), 0, 0, NONE), sent("\x1b[<1;1;1M"));
    assert_eq!(hand.does(Release(Middle), 0, 0, NONE), sent("\x1b[<1;1;1m"));
    let held = Modifiers { shift: false, alt: true, ctrl: true };
    assert_eq!(hand.does(Press(Right), 0, 0, held), sent("\x1b[<26;1;1M"));
    // Outside the text.
    assert_eq!(hand.does(Press(Left), 300, 0, NONE), sent(""));
    assert_eq!(hand.does(Press(Left), 0, 5, NONE), sent(""));
}

#[test]
fn shift_selects_and_the_program_hears_nothing_of_it() {
    let mut hand = hand("\x1b[?1002h\x1b[?1006h");
    let shift = Modifiers { shift: true, ..NONE };
    assert_eq!(hand.does(Press(Left), 4, 1, shift), None);
    assert_eq!(hand.does(Move(Some(Left)), 5, 1, NONE), None);
    assert_eq!(hand.does(Release(Left), 5, 1, NONE), None);
}

#[test]
fn movement_is_reported_once_for_each_cell() {
    let mut hand = hand("\x1b[?1002h\x1b[?1006h");
    assert_eq!(hand.does(Move(None), 1, 1, NONE).unwrap(), "");
    hand.does(Press(Left), 1, 1, NONE);
    assert_eq!(hand.does(Move(Some(Left)), 2, 1, NONE).unwrap(), "\x1b[<32;3;2M");
    assert_eq!(hand.does(Move(Some(Left)), 2, 1, NONE).unwrap(), "");
    assert_eq!(hand.does(Move(Some(Left)), 3, 1, NONE).unwrap(), "\x1b[<32;4;2M");
    hand.fed.feed("\x1b[?1003h");
    hand.does(Release(Left), 3, 1, NONE);
    assert_eq!(hand.does(Move(None), 4, 1, NONE).unwrap(), "\x1b[<35;5;2M");
}

#[test]
fn older_ways_to_report() {
    let mut old = hand("\x1b[?1000h");
    assert_eq!(old.does(Press(Left), 0, 0, NONE).unwrap(), "\x1b[M !!");
    assert_eq!(old.does(Release(Left), 0, 0, NONE).unwrap(), "\x1b[M#!!");
    // As one byte each. Beyond 223 there is no number.
    assert_eq!(old.does(Press(Left), 222, 0, NONE).unwrap(), "\x1b[M \u{ff}!");
    assert_eq!(old.does(Press(Left), 223, 0, NONE).unwrap(), "");
    let mut oldest = hand("\x1b[?9h");
    let held = Modifiers { ctrl: true, ..NONE };
    assert_eq!(oldest.does(Press(Left), 0, 0, held).unwrap(), "\x1b[M !!");
    assert_eq!(oldest.does(Release(Left), 0, 0, NONE).unwrap(), "");
    let mut pixels = hand("\x1b[?1000h\x1b[?1016h");
    assert_eq!(pixels.does(Press(Left), 2, 1, NONE).unwrap(), "\x1b[<0;17;19M");
}

#[test]
fn the_wheel_scrolls_by_whole_lines() {
    let mut hand = hand("");
    assert_eq!(hand.wheel(0.4, NONE), "");
    assert_eq!(hand.offset(), 0);
    hand.wheel(0.7, NONE);
    assert_eq!(hand.offset(), 1);
    hand.wheel(-1.2, NONE);
    assert_eq!(hand.offset(), 0);
    hand.wheel(0.3, Modifiers { alt: true, ..NONE });
    assert_eq!(hand.offset(), 1);
    hand.wheel(3.0, Modifiers { shift: true, ..NONE });
    assert_eq!(hand.offset(), 1);
    for odd in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        hand.wheel(odd, NONE);
        assert_eq!(hand.offset(), 1);
    }
    hand.wheel(f32::MAX, NONE);
    assert_eq!(hand.offset(), 2);
    hand.wheel(f32::MIN, NONE);
    assert_eq!(hand.offset(), 0);
}

#[test]
fn the_wheel_in_programs() {
    let mut editor = hand("\x1b[?1049h");
    assert_eq!(editor.wheel(3.0, NONE), "\x1b[A");
    assert_eq!(editor.wheel(-3.0, NONE), "\x1b[B");
    editor.fed.feed("\x1b[?1h");
    assert_eq!(editor.wheel(3.0, NONE), "\x1bOA");
    let mut mouse = hand("\x1b[?1049h\x1b[?1000h\x1b[?1006h");
    assert_eq!(mouse.wheel(3.0, NONE), "\x1b[<64;3;2M");
    assert_eq!(mouse.wheel(-3.0, NONE), "\x1b[<65;3;2M");
}

#[test]
fn other_ways_to_scroll() {
    let mut hand = hand("");
    hand.fed.feed(&"\r\nline".repeat(100));
    let mut after = |by| {
        hand.scroll(by);
        hand.offset()
    };
    assert_eq!(after(Scroll::Pages(1)), 4);
    assert_eq!(after(Scroll::Pages(2)), 12);
    assert_eq!(after(Scroll::Lines(-5)), 7);
    assert_eq!(after(Scroll::To(50)), 50);
    assert_eq!(after(Scroll::Top), 102);
    assert_eq!(after(Scroll::Pages(i32::MIN)), 0);
    assert_eq!(after(Scroll::To(usize::MAX)), 102);
    assert_eq!(after(Scroll::Bottom), 0);
    assert_eq!(after(Scroll::Lines(i32::MIN)), 0);
    assert_eq!(after(Scroll::Lines(i32::MAX)), 102);
}

#[test]
fn output_leaves_a_view_that_is_scrolled_up_where_it_is() {
    let mut hand = hand("");
    hand.scroll(Scroll::Lines(1));
    let before = hand.fed.rows();
    hand.fed.feed("\r\nmore\r\nand more");
    assert_eq!(hand.fed.rows(), before);
    assert_eq!(hand.offset(), 3);
}
