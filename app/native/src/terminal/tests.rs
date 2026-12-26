//! What reaches the shell, checked without one: until it is there, the view
//! keeps what is typed. And what is drawn, and when.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, ClipboardEntry, ClipboardItem, CursorStyle, Entity,
    EntityInputHandler as _, ExternalPaths, Focusable as _, InputEvent as _, KeyDownEvent, Keystroke,
    TestAppContext, VisualTestContext,
};
use gud_screen::{encode, Ended, Screen, Size, Snapshot, SpawnOptions, Theme};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SetKeyboardState, VK_ADD, VK_DECIMAL, VK_DIVIDE, VK_MULTIPLY, VK_NUMPAD0, VK_SEPARATOR, VK_SUBTRACT,
};

use super::element::Caret;
use super::paint::colour;
use super::question::{Question, QuestionView};
use super::screen_view::{how_it_ended, preview, Early, ScreenView};
use super::texts::ENGLISH;
use crate::clipboard::Busy;
use crate::frame::Frame;
use crate::{overlay, shell, soon, texts, ui};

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
        self.sent()
    }

    /// What the shell gets of all that was typed since the last time.
    fn sent(&mut self) -> Vec<u8> {
        self.cx.run_until_parked();
        let early = self.view.update(self.cx, |view, _| std::mem::take(&mut view.early));
        early.into_iter().flat_map(bytes).collect()
    }

    /// Does something, and everything that follows from it.
    fn with<R>(
        &mut self,
        act: impl FnOnce(&mut ScreenView, &mut gpui::Window, &mut gpui::Context<ScreenView>) -> R,
    ) -> R {
        let view = self.view.clone();
        let done = self
            .cx
            .update_window(self.window, |_, window, cx| view.update(cx, |view, cx| act(view, window, cx)));
        self.cx.run_until_parked();
        self.cx.update_window(self.window, |_, window, cx| window.render_frame(cx)).unwrap();
        self.cx.run_until_parked();
        done.unwrap()
    }

    /// Gives it a shell that is there already. The number counts how often that
    /// had something to say.
    fn has_shell(&mut self, args: &[&str]) -> (Arc<Screen>, Arc<AtomicUsize>) {
        // Shells need real time.
        self.cx.executor().allow_parking();
        let wakes = Arc::<AtomicUsize>::default();
        let (count, wake) = (wakes.clone(), self.with(|view, _, _| view.wake.clone()));
        let screen = cmd(args, 80, 24, move || {
            count.fetch_add(1, Ordering::Relaxed);
            let _ = wake.unbounded_send(());
        });
        let screen = Arc::new(screen);
        self.with(|view, _, cx| view.has_started(Ok(screen.clone()), cx));
        (screen, wakes)
    }

    /// Gives it a shell that is gone, and that shows only this.
    fn shows(&mut self, text: &str) -> Arc<Screen> {
        let (screen, _) = self.has_shell(&["/c", "exit"]);
        wait_for_end(&screen);
        self.until("its end is told", |_| screen_text(&screen).contains("[process ended]"));
        screen.print(&format!("\x1b[?25h\x1b[0m\x1b[2J\x1b[3J\x1b[H{text}"));
        self.with(|_, _, cx| cx.notify());
        screen
    }

    /// The middle of a cell.
    fn cell(&mut self, row: usize, column: usize) -> gpui::Point<gpui::Pixels> {
        let place = self.with(|view, _, _| view.place).unwrap();
        place.area(row, column..column + 1).center()
    }

    fn says(&mut self, text: &str) -> bool {
        let find =
            |_, window: &mut gpui::Window, _: &mut gpui::App| !window.find_all_by_label(text).is_empty();
        self.cx.update_window(self.window, find).unwrap()
    }

    fn until(&mut self, what: &str, mut is_it: impl FnMut(&mut Self) -> bool) {
        let start = Instant::now();
        while !is_it(self) {
            assert!(start.elapsed() < Duration::from_secs(20), "{what}");
            std::thread::sleep(Duration::from_millis(5));
            self.with(|_, _, _| ());
        }
    }

    fn caret(&mut self) -> Caret {
        self.with(|_, _, _| ());
        self.with(|view, window, _| view.looks(window).caret)
    }

    /// How the cursor looks during two seconds, and how often the view wanted to
    /// be drawn in them.
    fn watch(&mut self) -> (Vec<Caret>, usize) {
        let count = Arc::<AtomicUsize>::default();
        let seen = count.clone();
        let _watch =
            self.cx.update(|cx| cx.observe(&self.view, move |_, _| _ = seen.fetch_add(1, Ordering::Relaxed)));
        let mut carets = Vec::new();
        for _ in 0..4 {
            carets.push(self.caret());
            self.cx.executor().advance_clock(Duration::from_millis(500));
            self.with(|_, _, _| ());
        }
        (carets, count.load(Ordering::Relaxed))
    }
}

/// `cmd.exe` in a terminal of this size.
fn cmd(args: &[&str], columns: u16, rows: u16, wake: impl Fn() + Send + Sync + 'static) -> Screen {
    let args = std::iter::once(&"/d").chain(args).map(|arg| (*arg).to_owned()).collect();
    let options = SpawnOptions { shell: Some("cmd.exe".into()), args, ..SpawnOptions::default() };
    Screen::open(options, Size { columns, rows }, wake).unwrap()
}

fn wait_for_end(screen: &Screen) {
    let start = Instant::now();
    while screen.ended().is_none() {
        assert!(start.elapsed() < Duration::from_secs(20), "it does not end");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A terminal of 10 by 4 whose shell is gone and that shows only this.
pub(super) fn showing(text: &str) -> Screen {
    let screen = cmd(&["/c", "exit"], 10, 4, || ());
    wait_for_end(&screen);
    screen.print(&format!("\x1b[?25h\x1b[0m\x1b[2J\x1b[3J\x1b[H{text}"));
    screen
}

pub(super) fn snapshot(screen: &Screen) -> Snapshot {
    let mut snapshot = Snapshot::default();
    screen.snapshot(&mut snapshot);
    snapshot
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
        ("alt-0", "\x1b0"),
        ("alt-9", "\x1b9"),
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

/// AltGr is Ctrl and Alt for Windows. GPUI says when such a key types something,
/// and that arrives as text afterwards.
#[gpui_kit::test]
fn a_key_that_types_with_altgr_is_no_shortcut(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    let mut press = |key_char: Option<&str>| {
        let keystroke =
            Keystroke { key_char: key_char.map(Into::into), ..Keystroke::parse("ctrl-alt-e").unwrap() };
        let event = KeyDownEvent { keystroke, is_held: false, prefer_character_input: key_char.is_some() };
        let press = |_, window: &mut gpui::Window, cx: &mut gpui::App| {
            window.dispatch_event(event.to_platform_input(), cx).propagate
        };
        let is_free = typed.cx.update_window(typed.window, press).unwrap();
        (is_free, typed.sent())
    };
    assert_eq!(press(Some("€")), (true, Vec::new()));
    assert_eq!(press(None), (false, b"\x1b\x05".to_vec()), "without AltGr it is one");
}

/// Alt and digits of the pad write a character by its number. Windows puts it
/// together from keys nobody has taken.
#[gpui_kit::test]
fn a_character_is_typed_by_its_number(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    let hold = |key: Option<u16>| {
        let mut keys = [0_u8; 256];
        if let Some(key) = key {
            keys[usize::from(key)] = 0x80;
        }
        // SAFETY: it reads 256 bytes, and changes only what this thread is told.
        assert_ne!(unsafe { SetKeyboardState(keys.as_ptr()) }, 0);
    };
    for digit in 0..=9 {
        hold(Some(VK_NUMPAD0 + digit));
        assert_eq!(typed.press(&format!("alt-{digit}")), b"", "Alt and {digit} of the pad");
        assert_eq!(typed.press(&format!("ctrl-{digit}")), b"", "Ctrl and {digit} of the pad");
    }
    // Neither do its signs, whichever of them a country has for decimals.
    for (sign, key) in [
        ("*", VK_MULTIPLY),
        ("+", VK_ADD),
        ("-", VK_SUBTRACT),
        ("/", VK_DIVIDE),
        (".", VK_DECIMAL),
        (",", VK_DECIMAL),
        (",", VK_SEPARATOR),
    ] {
        hold(Some(key));
        assert_eq!(typed.press(&format!("alt-{sign}")), b"", "Alt and {sign} of the pad");
        hold(None);
        assert_eq!(typed.press(&format!("alt-{sign}")), format!("\x1b{sign}").as_bytes());
    }
    // The one above the letters, while another key of the pad is down.
    hold(Some(VK_NUMPAD0 + 7));
    assert_eq!(typed.press("alt-8"), b"\x1b8");
    hold(None);
    assert_eq!(typed.press("alt-7"), b"\x1b7");
}

#[gpui_kit::test]
fn a_copy_that_does_not_work_is_told(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    let (screen, _) = typed.has_shell(&["/c", "exit"]);
    wait_for_end(&screen);
    screen.print("\x1b[2J\x1b[Hsome text");
    screen.select(gud_screen::Select::All);
    let refused = |typed: &mut Typed| {
        let find = |_, window: &mut gpui::Window, _: &mut gpui::App| {
            !window
                .find_all_by_label(
                    "Nothing was copied, because another program is using the clipboard. Try it again.",
                )
                .is_empty()
        };
        typed.cx.update_window(typed.window, find).unwrap()
    };
    // Somebody else has the clipboard, for longer than it is tried.
    typed.cx.set_global(Busy(usize::MAX));
    assert!(typed.with(|view, _, cx| view.copy(cx)));
    assert!(!refused(&mut typed), "it is tried again first");
    for _ in 0..5 {
        typed.cx.executor().advance_clock(Duration::from_millis(20));
        typed.with(|_, _, _| ());
    }
    assert!(refused(&mut typed));
    assert!(screen.copy().is_some(), "it is still selected");
}

#[gpui_kit::test]
fn files_are_not_pasted(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    let paths = ExternalPaths(["C:/one.txt", "C:/two.txt"].into_iter().map(Into::into).collect());
    let mut item = ClipboardItem { entries: vec![ClipboardEntry::ExternalPaths(paths)] };
    typed.cx.write_to_clipboard(item.clone());
    assert_eq!(typed.press("ctrl-v"), b"");
    assert!(!typed.cx.update(|cx| overlay::is_open(cx)));
    // Some programs offer both.
    item.entries.extend(ClipboardItem::new_string("text".into()).entries);
    typed.cx.write_to_clipboard(item);
    assert_eq!(typed.press("ctrl-v"), b"text");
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

#[gpui_kit::test]
fn what_an_input_method_composes_is_drawn(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    let mut black = |text: &str| {
        typed.with(|view, window, cx| view.replace_and_mark_text_in_range(None, text, None, window, cx));
        let quads = typed.cx.update_window(typed.window, |_, window, _| window.painted_quads()).unwrap();
        quads.iter().filter(|quad| quad.background == gpui::black().into()).count()
    };
    assert_eq!((black("か"), black("")), (1, 0));
}

#[gpui_kit::test]
fn keys_are_kept_until_the_next_shell(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    let (screen, _) = typed.has_shell(&["/c", "exit"]);
    wait_for_end(&screen);
    let view = typed.view.clone();
    // All of it before there is another picture, which starts the shell.
    let mut after = |act: &dyn Fn(&mut ScreenView)| {
        let early = typed.cx.update_window(typed.window, |_, window, cx| {
            view.update(cx, |view, cx| {
                act(view);
                view.show(window, cx);
                view.replace_text_in_range(None, "dir", window, cx);
                let early = view.early.clone();
                view.hide(cx);
                assert_eq!(view.early, [], "nothing is typed into a shell nobody has seen");
                early
            })
        });
        early.unwrap().into_iter().flat_map(bytes).collect::<Vec<_>>()
    };
    assert_eq!(after(&|_| ()), b"dir");
    // One that could not start is tried again too.
    assert_eq!(
        after(&|view| {
            view.end();
            view.failure = Some("no".into());
        }),
        b"dir"
    );
}

#[gpui_kit::test]
fn a_shell_closed_while_it_starts_does_not_come_back(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    typed.cx.executor().allow_parking();
    let view = typed.view.clone();
    let mut start = |is_closed: bool| {
        let act = |_, window: &mut gpui::Window, cx: &mut gpui::App| {
            view.update(cx, |view, cx| view.show(window, cx));
            // It is started when there is room for it.
            window.render_frame(cx);
            view.update(cx, |view, cx| {
                assert!(view.starting.is_some());
                if is_closed {
                    view.end();
                    view.hide(cx);
                }
            });
        };
        typed.cx.update_window(typed.window, act).unwrap();
        typed.cx.run_until_parked();
        typed.with(|view, _, _| view.screen.is_some() || view.starting.is_some())
    };
    assert!(!start(true));
    assert!(start(false), "one that is not closed is there by now");
}

#[gpui_kit::test]
fn a_new_shell_has_the_size_of_the_panel(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    // It was started with 80 by 24, and the panel has another size since.
    let (screen, _) = typed.has_shell(&["/k", "prompt $G"]);
    let wanted = typed.with(|view, _, _| view.size).unwrap();
    assert!(wanted.columns != 80 && wanted.rows != 24);
    typed.until("it has the size of the panel", |_| {
        let snapshot = snapshot(&screen);
        (snapshot.columns, snapshot.rows.len()) == (wanted.columns.into(), wanted.rows.into())
    });
}

#[gpui_kit::test]
fn long_text_in_a_question_scrolls(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(None));
    let made = seen.clone();
    typed.cx.update(|cx| {
        let made = move |_: &mut QuestionView, _: Option<&mut gpui::Window>, cx: &mut gpui::Context<_>| {
            made.replace(Some(cx.entity()));
        };
        cx.observe_new(made).detach();
    });
    let what = "line\n".repeat(100).into();
    let question = Question { title: "Title".into(), hint: None, what, confirm: "Yes".into() };
    let _answer = typed.with(|_, window, cx| question.ask(window, cx));
    let view = seen.take().unwrap();
    let mut after = |key: &str| {
        typed.press(key);
        let scroll = view.read_with(typed.cx, |view, _| view.scroll.clone());
        assert!(scroll.max_offset().y > px(500.));
        f32::from(scroll.offset().y)
    };
    let keys = ["up", "down", "down", "up", "pagedown", "pageup", "pageup"];
    assert_eq!(keys.map(&mut after), [0., -34., -68., -34., -180., -34., 0.]);
}

#[gpui_kit::test]
fn the_cursor_blinks_only_where_one_types(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    let (screen, _) = typed.has_shell(&["/k", "prompt $G"]);
    typed.with(|view, window, cx| view.show(window, cx));
    typed.until("the shell is there", |typed| {
        typed.with(|view, _, _| view.text().contains('>')) && snapshot(&screen).cursor.is_some()
    });
    let (carets, drawn) = typed.watch();
    assert!(carets.contains(&Caret::Solid) && carets.contains(&Caret::Hidden), "{carets:?}");
    assert!(drawn >= 4, "drawn {drawn} times");

    // Neither while something else has the focus, nor another program.
    let quiet = (vec![Caret::Hollow; 4], 0);
    let question = Question { title: "Title".into(), hint: None, what: "what".into(), confirm: "Yes".into() };
    let _answer = typed.with(|_, window, cx| question.ask(window, cx));
    assert_eq!(typed.watch(), quiet);
    typed.press("escape");
    assert_eq!(typed.caret(), Caret::Solid);
    VisualTestContext::from_window(typed.window, typed.cx).deactivate_window();
    assert_eq!(typed.watch(), quiet);
    typed.cx.update_window(typed.window, |_, window, _| window.activate_window()).unwrap();
    assert_eq!(typed.caret(), Caret::Solid);

    typed.with(|view, _, cx| view.hide(cx));
    assert_eq!(typed.watch().1, 0, "it is hidden");
}

/// GPUI tells about the focus while it draws, and forgets a view that wants to be
/// drawn again then.
#[gpui_kit::test]
fn the_cursor_shows_at_once_that_the_focus_is_back(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    let question = Question { title: "Title".into(), hint: None, what: "what".into(), confirm: "Yes".into() };
    let _answer = typed.with(|_, window, cx| question.ask(window, cx));
    assert_eq!(typed.caret(), Caret::Hollow);
    let count = Arc::<AtomicUsize>::default();
    let seen = count.clone();
    let _watch =
        typed.cx.update(|cx| cx.observe(&typed.view, move |_, _| _ = seen.fetch_add(1, Ordering::Relaxed)));
    typed.press("escape");
    assert_eq!(typed.caret(), Caret::Solid);
    assert!(count.load(Ordering::Relaxed) > 0, "nobody draws it");
}

#[gpui_kit::test]
fn what_a_shell_says_is_drawn_at_once(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    let asked_after = |typed: &mut Typed| {
        let before = typed.with(|_, _, cx| soon::asked(cx));
        typed.with(|view, _, _| view.wake.unbounded_send(()).unwrap());
        typed.with(|_, _, cx| soon::asked(cx)) - before
    };
    typed.with(|view, window, cx| {
        soon::paint_with(|| true, cx);
        view.show(window, cx);
    });
    assert_eq!(asked_after(&mut typed), 1);
    typed.with(|view, _, cx| view.hide(cx));
    assert_eq!(asked_after(&mut typed), 0, "nobody sees it");
}

#[gpui_kit::test]
fn what_an_input_method_writes_is_drawn_at_once(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    typed.with(|_, _, cx| soon::paint_with(|| true, cx));
    for is_finished in [false, true] {
        std::thread::sleep(Duration::from_millis(30)); // keys do not come faster
        let before = typed.with(|_, _, cx| soon::asked(cx));
        typed.with(|view, window, cx| match is_finished {
            true => view.replace_text_in_range(None, "か", window, cx),
            false => view.replace_and_mark_text_in_range(None, "か", None, window, cx),
        });
        assert_eq!(typed.with(|_, _, cx| soon::asked(cx)), before + 1);
    }
}

#[gpui_kit::test]
fn a_hidden_terminal_wakes_nobody(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    let (screen, wakes) = typed.has_shell(&["/k", "prompt $G"]);
    let printed = |typed: &mut Typed, word: &str| {
        let before = wakes.load(Ordering::Relaxed);
        screen.text(&format!("echo {word}&echo {word}"));
        screen.key(&gud_screen::Key {
            code: gud_screen::Code::Enter,
            shift: false,
            alt: false,
            ctrl: false,
            meta: false,
        });
        let start = Instant::now();
        // Looked at without the view, which would take that for its own.
        while !screen_text(&screen).contains(&format!("\n{word}\n{word}")) {
            assert!(start.elapsed() < Duration::from_secs(20), "{}", screen_text(&screen));
            std::thread::sleep(Duration::from_millis(5));
        }
        typed.with(|_, _, _| ());
        wakes.load(Ordering::Relaxed) - before
    };
    typed.with(|view, window, cx| view.show(window, cx));
    assert!(printed(&mut typed, "seen") > 0);
    typed.with(|view, _, cx| view.hide(cx));
    assert_eq!(printed(&mut typed, "hidden"), 0);
    typed.with(|view, window, cx| view.show(window, cx));
    assert!(typed.with(|view, _, _| view.text()).contains("\nhidden"));
}

fn screen_text(screen: &Screen) -> String {
    let row = |row: &gud_screen::Row| {
        row.cells.iter().map(|cell| cell.character).collect::<String>().trim_end().to_owned()
    };
    snapshot(screen).rows.iter().map(row).collect::<Vec<_>>().join("\n")
}

#[gpui_kit::test]
fn an_answer_to_a_paste_is_only_for_its_shell(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    typed.cx.write_to_clipboard(ClipboardItem::new_string("one\ntwo".into()));
    assert_eq!(typed.press("ctrl-v"), b"");
    assert_eq!(typed.press("enter"), b"one\rtwo");

    assert_eq!(typed.press("ctrl-v"), b"");
    typed.with(|view, _, _| view.end());
    assert!(typed.cx.update(|cx| overlay::is_open(cx)));
    assert_eq!(typed.press("enter"), b"");
    assert!(!typed.cx.update(|cx| overlay::is_open(cx)));
}

#[test]
fn a_question_shows_what_will_run() {
    assert_eq!(preview(b"echo hi\rdel x\r"), "echo hi\ndel x");
    assert_eq!(preview(b"one\r\r\ttwo"), "one\n\n    two");
    let long = preview("é".repeat(6000).as_bytes());
    assert_eq!((long.chars().count(), long.ends_with("é…")), (5001, true));
    // Each of these changes the order in which the others are shown.
    for letter in ['\u{61c}', '\u{200e}', '\u{200f}']
        .into_iter()
        .chain('\u{202a}'..='\u{202e}')
        .chain('\u{2066}'..='\u{2069}')
    {
        let named = format!("a<U+{:04X}>b", u32::from(letter));
        assert_eq!(preview(format!("a{letter}b").as_bytes()), named);
    }
    assert_eq!(preview("del \u{202e}x\u{2066}".as_bytes()), "del <U+202E>x<U+2066>");
    assert_eq!(preview("e\u{301}ש👩\u{200d}💻".as_bytes()), "e\u{301}ש👩\u{200d}💻");
    // The same line ends as those that are sent.
    let gud_screen::Paste::Ask { lines, bytes } = gud_screen::prepare_paste("a\r\nb\rc\x1b[0m\nd", false)
    else {
        panic!("it would run");
    };
    assert_eq!((lines, preview(&bytes).as_str()), (4, "a\nb\nc[0m\nd"));
}

#[gpui_kit::test]
fn the_mouse_finds_a_link(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    typed.shows("\x1b]8;;https://example.com/a\x07link\x1b]8;;\x07 text");
    let mut at = |column: usize| {
        let to = typed.cell(0, column);
        typed.cx.update_window(typed.window, |_, window, cx| window.pointer_move(to, None, cx)).unwrap();
        let looks = typed.with(|view, window, _| view.looks(window));
        (looks.link.map(|link| link.address().to_owned()), looks.pointer)
    };
    let link = (Some("https://example.com/a".to_owned()), CursorStyle::PointingHand);
    let text = (None, CursorStyle::IBeam);
    assert_eq!([at(5), at(0), at(3), at(4)], [text.clone(), link.clone(), link, text]);
}

#[gpui_kit::test]
fn an_input_method_shows_its_choices_at_the_cursor(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    typed.shows("one\r\ntwo");
    let bounds = |view: &mut ScreenView, window: &mut gpui::Window, cx: &mut gpui::Context<_>| {
        (view.bounds_for_range(0..0, gpui::Bounds::default(), window, cx), view.place)
    };
    let (at, place) = typed.with(bounds);
    assert_eq!(at, Some(place.unwrap().area(1, 3..4)));
}

#[gpui_kit::test]
fn the_menu_key_opens_the_menu_below_the_cursor(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    typed.shows("one\r\ntwo");
    assert_eq!(typed.press("menu"), b"");
    let copy = typed.cx.update_window(typed.window, |_, window, _| window.find_by_label("Copy")).unwrap();
    let from = copy.bounds().origin - typed.with(|view, _, _| view.place).unwrap().corner(2, 3);
    let near = px(0.)..px(12.);
    assert!(near.contains(&from.x) && near.contains(&from.y), "{from:?} from the cursor");
    typed.press("escape");
    assert!(!typed.says("Copy"));
}

#[gpui_kit::test]
fn the_scrollbar_shows_for_a_moment_that_something_scrolled(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    let screen = typed.shows("text");
    let bar = |typed: &mut Typed| typed.with(|view, window, _| view.looks(window).bar);
    typed.cx.executor().advance_clock(Duration::from_millis(500));
    assert_eq!(bar(&mut typed), None);
    screen.print(&"\r\n".repeat(100));
    typed.with(|_, _, cx| cx.notify());
    assert_eq!(bar(&mut typed), Some(0.2));
    typed.cx.executor().advance_clock(Duration::from_millis(500));
    assert_eq!(bar(&mut typed), None);
}

#[gpui_kit::test]
fn a_paste_that_is_refused_is_told(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    // More than is ever kept for a program.
    let paste = |typed: &mut Typed| {
        typed.with(|view, _, cx| view.send(vec![b'x'; (64 << 20) + 1], cx));
        typed.says(ENGLISH.paste_refused)
    };
    typed.shows("");
    assert!(!paste(&mut typed), "that the shell is gone was told before");
    typed.has_shell(&["/k", "prompt $G"]);
    assert!(paste(&mut typed));
}

#[gpui_kit::test]
fn a_crash_is_not_told_like_any_other_end(cx: &mut TestAppContext) {
    let typed = Typed::new(cx);
    let told = |crashed| typed.cx.update(|cx| how_it_ended(Ended { code: None, crashed }, cx));
    assert_eq!([told(false), told(true)], ["process ended", ENGLISH.crashed]);
}

#[gpui_kit::test]
fn the_keyboard_stays_in_an_open_dialog(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    typed.has_shell(&["/k", "prompt $G"]);
    let has_focus =
        |typed: &mut Typed| typed.with(|view, window, cx| view.focus_handle(cx).is_focused(window));
    let question = Question { title: "Title".into(), hint: None, what: "what".into(), confirm: "Yes".into() };
    let _answer = typed.with(|_, window, cx| question.ask(window, cx));
    typed.with(|view, window, cx| view.show(window, cx));
    assert!(!has_focus(&mut typed));
    typed.press("escape");
    assert!(has_focus(&mut typed));
}

#[gpui_kit::test]
fn an_error_cannot_command_the_terminal(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    let error = || Err("bad\x1b[2J\r\n\u{9b}1mshell".to_owned());
    typed.with(|view, _, cx| view.has_started(error(), cx));
    let failure = typed.with(|view, _, _| view.failure.clone()).unwrap();
    assert!(failure.contains("bad [2J") && !failure.contains(char::is_control), "{failure:?}");

    // The same below what an earlier shell left.
    let (screen, _) = typed.has_shell(&["/c", "exit"]);
    wait_for_end(&screen);
    screen.print("\x1b[2J\x1b[Hbefore\r\n");
    typed.with(|view, _, cx| view.has_started(error(), cx));
    let text = typed.with(|view, _, _| view.text());
    assert!(text.starts_with("before\n") && text.contains("bad [2J"), "{text}");
}

#[gpui_kit::test]
fn what_is_on_the_screen_is_painted(cx: &mut TestAppContext) {
    let mut typed = Typed::new(cx);
    let (screen, _) = typed.has_shell(&["/c", "exit"]);
    wait_for_end(&screen);
    screen.print("\x1b[0m\x1b[2J\x1b[H\x1b[41m~~~\x1b[0m");
    typed.with(|_, _, cx| cx.notify());
    let red = colour(Theme::default().ansi[1]);
    let picture = typed.with(|view, _, _| view.picture.clone());
    let area = picture.borrow().drawing.areas.iter().find(|area| area.colour == red).copied().unwrap();
    let (quads, scale) = typed
        .cx
        .update_window(typed.window, |_, window, _| (window.painted_quads(), window.scale_factor()))
        .unwrap();
    let quad = quads.iter().find(|quad| quad.background == red.into()).expect("the background");
    // On whole pixels.
    let (is, wanted) = (quad.bounds, area.bounds.scale(scale));
    assert_eq!(is.origin, wanted.origin);
    assert!((is.size.width.as_f32() - wanted.size.width.as_f32()).abs() < 1.);
    assert!(picture.borrow().glyphs.has_drawn('~') && !picture.borrow().glyphs.has_drawn('^'));
}
