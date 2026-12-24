//! What reaches the shell, checked without one: until it is there, the view
//! keeps what is typed.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Entity, EntityInputHandler as _, Focusable as _, Keystroke,
    TestAppContext,
};
use gud_screen::encode;

use super::screen_view::{Early, ScreenView};
use crate::frame::Frame;
use crate::{shell, texts, ui};

struct Typed<'a> {
    cx: &'a mut TestAppContext,
    window: AnyWindowHandle,
    view: Entity<ScreenView>,
}

impl<'a> Typed<'a> {
    /// A window with the keys of the whole program.
    fn new(cx: &'a mut TestAppContext) -> Self {
        let mut view = None;
        cx.update(|cx| {
            ui::init(cx);
            texts::init(Some("en"), cx);
            shell::init(cx);
        });
        let window = cx.open_window(size(px(800.), px(600.)), |window, cx| {
            let content = cx.new(|cx| ScreenView::new(String::new(), window, cx));
            view = Some(content.clone());
            Frame::root(content, window, cx)
        });
        let view = view.unwrap();
        let typed = Self { cx, window: window.into(), view };
        let focus = typed.view.read_with(typed.cx, |view, cx| view.focus_handle(cx));
        typed
            .cx
            .update_window(typed.window, |_, window, cx| {
                window.activate_window();
                focus.focus(window, cx);
                window.render_frame(cx);
            })
            .unwrap();
        typed
    }

    /// What the shell gets when these are pressed.
    fn press(&mut self, key: &str) -> Vec<u8> {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.press(key, cx);
                window.render_frame(cx);
            })
            .unwrap();
        self.cx.run_until_parked();
        let early = self.view.update(self.cx, |view, _| std::mem::take(&mut view.early));
        early.into_iter().flat_map(bytes).collect()
    }
}

fn bytes(early: Early) -> Vec<u8> {
    match early {
        Early::Key(key) => encode(&key, false).unwrap(),
        Early::Text(text) => text.into_bytes(),
        Early::Paste(bytes) => bytes,
    }
}

/// Fails when a library starts to bind one of them for itself: bindings come
/// before the terminal.
#[gpui_kit::test]
fn every_key_reaches_the_shell(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    let mut wrong = Vec::new();
    let mut check = |key: &str, expected: &str| {
        let sent = String::from_utf8(typed.press(key)).unwrap();
        if sent != expected {
            wrong.push(format!("{key}: {sent:?} instead of {expected:?}"));
        }
    };
    for (key, expected) in [
        ("enter", "\r"),
        ("shift-enter", "\r"),
        ("alt-enter", "\x1b\r"),
        ("backspace", "\x7f"),
        ("ctrl-backspace", "\x08"),
        ("alt-backspace", "\x1b\x7f"),
        ("tab", "\t"),
        ("ctrl-tab", "\t"),
        ("shift-tab", "\x1b[Z"),
        ("escape", "\x1b"),
        ("alt-escape", "\x1b\x1b"),
        ("insert", "\x1b[2~"),
        ("delete", "\x1b[3~"),
        ("ctrl-delete", "\x1b[3;5~"),
        ("pageup", "\x1b[5~"),
        ("ctrl-pagedown", "\x1b[6;5~"),
        ("shift-f10", "\x1b[21;2~"),
        ("ctrl-space", "\0"),
        ("ctrl-3", "\x1b"),
        ("ctrl-7", "\x1f"),
        ("ctrl-8", "\x7f"),
        ("ctrl-[", "\x1b"),
        ("ctrl-]", "\x1d"),
        ("alt-x", "\x1bx"),
        ("ctrl-alt-c", "\x1b\x03"),
    ] {
        check(key, expected);
    }
    for (key, last) in
        [("up", 'A'), ("down", 'B'), ("right", 'C'), ("left", 'D'), ("home", 'H'), ("end", 'F')]
    {
        check(key, &format!("\x1b[{last}"));
        check(&format!("shift-{key}"), &format!("\x1b[1;2{last}"));
        check(&format!("alt-{key}"), &format!("\x1b[1;3{last}"));
        check(&format!("ctrl-{key}"), &format!("\x1b[1;5{last}"));
    }
    for (number, last) in ('P'..='S').enumerate() {
        check(&format!("f{}", number + 1), &format!("\x1bO{last}"));
        check(&format!("ctrl-f{}", number + 1), &format!("\x1b[1;5{last}"));
    }
    for (number, code) in [15, 17, 18, 19, 20, 21, 23, 24].iter().enumerate() {
        check(&format!("f{}", number + 5), &format!("\x1b[{code}~"));
    }
    // On some keyboards this one opens and closes the panel.
    if !shell::opens_terminal(&Keystroke::parse("ctrl-\\").unwrap()) {
        check("ctrl-\\", "\x1c");
    }
    // Ctrl+V pastes, and nothing is selected for Ctrl+C.
    for letter in ('a'..='z').filter(|letter| *letter != 'v') {
        check(&format!("ctrl-{letter}"), &char::from(letter as u8 - b'a' + 1).to_string());
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[gpui_kit::test]
fn what_belongs_to_the_window_does_not_reach_the_shell(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    for key in ["ctrl-`", "alt-f4", "alt-space", "shift-pageup", "ctrl-v"] {
        assert_eq!(typed.press(key), b"", "{key}");
    }
}

#[gpui_kit::test]
fn text_reaches_the_shell_as_it_is(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    typed.cx.update_window(typed.window, |_, window, cx| window.input("aé€?", cx)).unwrap();
    assert_eq!(typed.press("enter"), "aé€?\r".as_bytes());
}

#[gpui_kit::test]
fn what_an_input_method_composes_is_sent_once(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    let view = typed.view.clone();
    typed
        .cx
        .update_window(typed.window, |_, window, cx| {
            view.update(cx, |view, cx| {
                for text in ["k", "か", "かn"] {
                    view.replace_and_mark_text_in_range(None, text, None, window, cx);
                    assert_eq!(view.marked_text_range(window, cx), Some(0..text.chars().count()));
                }
                assert!(view.early.is_empty(), "nothing before it is finished");
                view.replace_text_in_range(None, "漢", window, cx);
                assert_eq!(view.marked_text_range(window, cx), None);
            });
        })
        .unwrap();
    assert_eq!(typed.press("enter"), "漢\r".as_bytes());
}
