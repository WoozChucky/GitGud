//! What reaches the shell, checked without one: until it is there, the view
//! keeps what is typed. And what is drawn, and when.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, ClipboardItem, Entity, EntityInputHandler as _,
    Focusable as _, Keystroke, TestAppContext, VisualTestContext,
};
use gud_screen::{encode, Screen, Size, Snapshot, SpawnOptions, Theme};

use super::element::Caret;
use super::paint::colour;
use super::question::Question;
use super::screen_view::{preview, Early, ScreenView};
use crate::frame::Frame;
use crate::{overlay, shell, texts, ui};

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
    // The same line ends as those that are sent.
    let gud_screen::Paste::Ask { lines, bytes } = gud_screen::prepare_paste("a\r\nb\rc\x1b[0m\nd", false)
    else {
        panic!("it would run");
    };
    assert_eq!((lines, preview(&bytes).as_str()), (4, "a\nb\nc[0m\nd"));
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
