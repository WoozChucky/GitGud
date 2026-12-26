//! The terminal below the graph, with real shells.

mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use common::place::{commit, git, until, wait, Place};
use common::Ui;
use gitgud_native::app::{AppModel, Page};
use gitgud_native::memory;
use gitgud_native::shell::{self, Shell};
use gitgud_native::terminal::TerminalView;
use gpui_kit::test::{ClickOptions, ElementSnapshot, TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    point, px, size, ClipboardItem, Entity, InputEvent as _, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, Point, Role, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext,
    WeakEntity,
};
use gud_store::{Session, SessionTab, UiSettings};
use gud_ui_core::history::SettingsTab;

/// The program with these repositories, the last one in front, and a shell that
/// starts at once.
struct Program<'a> {
    ui: Ui<'a>,
    model: Entity<AppModel>,
    views: Rc<RefCell<Vec<WeakEntity<TerminalView>>>>,
}

fn start<'a>(place: &Place, open: &[&str], cx: &'a mut TestAppContext) -> Program<'a> {
    start_with(place, open, "cmd.exe", cx)
}

fn start_with<'a>(place: &Place, open: &[&str], shell: &str, cx: &'a mut TestAppContext) -> Program<'a> {
    // The folder of a test is as long as a line here.
    std::env::set_var("PROMPT", "$G");
    // A test that was started in the background would hand on that it ignores
    // Ctrl+C.
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(handler: *const std::ffi::c_void, add: i32) -> i32;
    }
    // SAFETY: without a handler it only sets that this process does not ignore it.
    unsafe { SetConsoleCtrlHandler(std::ptr::null(), 0) };
    let model = place.model(cx);
    let core = model.read_with(cx, |model, _| model.bridge().core().clone());
    let tab = |path: &&str| SessionTab { path: (*path).into(), alias: None, parent: None };
    let session =
        Session { tabs: open.iter().map(tab).collect(), active: open.last().map(|path| (*path).to_owned()) };
    core.set_session(session, core.list_profiles().unwrap().active).unwrap();
    let ui = core.get_settings().unwrap().ui;
    let profile = core.list_profiles().unwrap().active;
    let new = UiSettings { terminal_shell: Some(shell.into()), ..ui.clone() };
    core.set_ui_settings(profile.into(), ui, new).unwrap();
    let views = Rc::<RefCell<Vec<_>>>::default();
    let made = views.clone();
    cx.update(|cx| {
        let seen = cx.observe_new::<TerminalView>(move |_, _, cx| made.borrow_mut().push(cx.weak_entity()));
        seen.detach();
    });
    let of = model.clone();
    let (mut ui, _) = Ui::open(cx, |window, cx| Shell::new(&of, window, cx));
    ui.cx.update(shell::init);
    ui.with(|_, cx| model.update(cx, |model, cx| model.start(cx)));
    until(ui.cx, "a repository is there", |cx| model.read_with(cx, |model, _| model.active().is_some()));
    ui.with(|_, _| ());
    Program { ui, model, views }
}

impl Program<'_> {
    fn grid(&mut self) -> ElementSnapshot {
        let mut elements = self.ui.elements().into_iter();
        elements.find(|element| element.role() == Some(Role::Terminal)).expect("no terminal")
    }

    fn is_shown(&mut self) -> bool {
        self.ui.elements().iter().any(|element| element.role() == Some(Role::Terminal))
    }

    /// What is visible in the terminal.
    fn text(&mut self) -> String {
        self.ui.with(|_, _| ());
        let views = self.views.borrow();
        let text = |view: &WeakEntity<TerminalView>| {
            view.upgrade().map(|view| view.read_with(self.ui.cx, |view, cx| view.text(cx)))
        };
        views.iter().filter_map(text).flatten().next().unwrap_or_default()
    }

    fn sees(&mut self, text: &str) {
        self.waits(text, |shown| shown.contains(text));
    }

    fn waits(&mut self, what: &str, mut is_it: impl FnMut(&str) -> bool) {
        let start = Instant::now();
        loop {
            let text = self.text();
            if is_it(&text) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "{what}, but there is:\n{text}");
            wait(self.ui.cx, 10);
        }
    }

    fn run(&mut self, line: &str) {
        self.ui.write(line);
        self.ui.press("enter");
    }

    fn toggle(&mut self) {
        self.ui.press("ctrl-`");
    }

    fn is_open(&mut self) -> bool {
        self.model.read_with(self.ui.cx, |model, _| model.is_terminal_open())
    }

    fn copied(&mut self) -> Option<String> {
        self.ui.cx.read_from_clipboard().and_then(|item| item.text())
    }

    /// The middle of the first of these letters.
    fn place_of(&mut self, text: &str) -> Point<Pixels> {
        let shown = self.text();
        let (row, line) =
            shown.lines().enumerate().filter(|(_, line)| line.contains(text)).last().expect("it is there");
        let column = line.find(text).unwrap();
        let bounds = self.grid().bounds();
        let (width, height) = self.cell();
        bounds.origin + point(px(6. + width * (column as f32 + 0.25)), px(4. + height * (row as f32 + 0.5)))
    }

    /// The size of a cell of Consolas at 13 pixels.
    fn cell(&mut self) -> (f32, f32) {
        self.ui.with(|window, _| {
            let text = window.text_system();
            let id = text.resolve_font(&gpui_kit::font("Consolas"));
            let height = text.ascent(id, px(13.)) + text.descent(id, px(13.)).abs();
            (text.ch_advance(id, px(13.)).unwrap().into(), window.pixel_snap(height).into())
        })
    }

    /// Rows and columns there is room for. Beside the text are 6 and 2 pixels and
    /// the scrollbar, above and below it 4 and 2.
    fn fits(&mut self) -> [usize; 2] {
        let (width, height) = self.cell();
        let room = self.grid().bounds().size;
        [((f32::from(room.height) - 6.) / height) as usize, ((f32::from(room.width) - 22.) / width) as usize]
    }

    fn click(&mut self, at: Point<Pixels>, button: MouseButton, click_count: usize, modifiers: Modifiers) {
        self.ui.move_to(at);
        self.ui.with(|window, cx| {
            let down = MouseDownEvent { button, position: at, modifiers, click_count, first_mouse: false };
            window.dispatch_event(down.to_platform_input(), cx);
        });
        self.ui.with(|window, cx| {
            let up = MouseUpEvent { button, position: at, modifiers, click_count };
            window.dispatch_event(up.to_platform_input(), cx);
        });
    }

    fn wheel(&mut self, at: Point<Pixels>, lines: f32) {
        self.ui.move_to(at);
        self.ui.with(|window, cx| {
            let delta = ScrollDelta::Lines(point(0., lines));
            let event = ScrollEvent { position: at, delta, ..ScrollEvent::default() };
            window.dispatch_event(event.to_platform_input(), cx);
        });
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        let ui = &mut self.ui;
        ui.with(|window, cx| window.pointer_move(from, None, cx));
        self.press_and_drag(from, to);
        self.ui.with(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
    }

    /// The button stays down.
    fn press_and_drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.ui.with(|window, cx| window.pointer_down(from, MouseButton::Left, cx));
        self.ui.with(|window, cx| window.pointer_move(to, Some(MouseButton::Left), cx));
    }

    /// A program that wants to be told what `modes` says, and shows what it is
    /// sent after the word "ready". Windows passes such things on only to a
    /// program that reads its keys as those of Git's shell do.
    fn listen(&mut self, path: &str, modes: &str) {
        let script = format!("stty raw -echo; printf '{modes}ready '; cat -v");
        std::fs::write(std::path::Path::new(path).join("listen.sh"), script).unwrap();
        git(path, &["config", "alias.listen", "!sh listen.sh"]);
        self.run("git listen");
        self.sees("\nready");
    }
}

#[gpui_kit::test]
fn a_shell_runs_what_is_typed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    assert!(!program.is_shown());

    program.toggle();
    // Typed while the shell is on its way, which takes a while.
    program.run("echo a%NUMBER_OF_PROCESSORS:~0,0%b");
    program.sees("\nab");
    program.run("cd");
    program.waits("it is in the folder of the repository", |text| text.contains("\\one\n"));
    assert_eq!(program.ui.focused(), ["Terminal"]);

    // Tab completes the name of a file, and does not leave the terminal.
    program.ui.write("type a.t");
    program.ui.press("tab");
    program.sees("type a.txt");
    program.ui.press("enter");
    program.sees("\none");
    assert_eq!(program.ui.focused(), ["Terminal"]);

    // Nothing is selected, so this ends the program.
    program.run("ping -n 60 127.0.0.1");
    program.sees("127.0.0.1:");
    program.ui.press("ctrl-c");
    program.sees("^C");
    program.run("echo again");
    program.sees("\nagain");
}

#[gpui_kit::test]
fn hiding_keeps_the_shell_and_closing_ends_it(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.run("set KEPT=yes");
    program.run("echo %KEPT%");
    program.sees("\nyes");

    // From inside of the terminal too.
    program.toggle();
    assert!(!program.is_open() && !program.is_shown());
    program.toggle();
    assert_eq!(program.ui.focused(), ["Terminal"]);
    program.run("echo still %KEPT%");
    program.sees("\nstill yes");
    program.ui.click("Hide (Ctrl+`), keep running");
    assert!(!program.is_open());
    program.toggle();
    program.sees("still yes");

    program.ui.click("End this terminal");
    assert!(!program.is_open());
    program.toggle();
    program.run("echo now %KEPT%.");
    program.sees("\nnow %KEPT%.");
    assert!(!program.text().contains("still"), "nothing is left of the first");
}

#[gpui_kit::test]
fn a_shell_that_ended_says_so_and_is_followed_by_another(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.run("echo before");
    program.sees("\nbefore");
    program.run("exit");
    program.sees("[process ended]");
    program.run("echo nobody");
    assert_eq!(program.text().matches("[process ended]").count(), 1);
    assert!(!program.text().contains("nobody"));

    program.toggle();
    program.toggle();
    program.run("echo after");
    program.sees("\nafter");
    let middle = program.grid().bounds().center();
    program.wheel(middle, 99.);
    assert!(program.text().contains("\nbefore"), "what was there stays:\n{}", program.text());
}

#[gpui_kit::test]
fn a_shell_that_cannot_start_says_why(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start_with(&place, &[&path], "no-such-shell.exe", cx);
    program.toggle();
    let start = Instant::now();
    loop {
        let alerts: Vec<_> = program.ui.elements();
        let alerts = alerts.iter().filter(|element| element.role() == Some(Role::Alert));
        if alerts.filter_map(|alert| alert.label()).any(|text| text.contains("no-such-shell.exe")) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "nothing says why");
        wait(program.ui.cx, 10);
    }
}

#[gpui_kit::test]
fn every_repository_has_a_shell_of_its_own(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (one, two) = (place.repo("one"), place.repo("two"));
    let mut program = start(&place, &[&one, &two], cx);
    program.toggle();
    program.run("echo in two");
    program.sees("\nin two");
    let model = program.model.clone();
    program.ui.with(|_, cx| model.update(cx, |model, cx| model.open(&one, cx)));
    program.waits("the other shell", |text| !text.contains("in two"));
    program.run("echo in one");
    program.sees("\nin one");
    program.ui.with(|_, cx| model.update(cx, |model, cx| model.open(&two, cx)));
    program.sees("\nin two");
    assert!(!program.text().contains("in one"));
    assert_eq!(program.ui.focused(), ["Terminal"]);
}

#[gpui_kit::test]
fn what_is_selected_is_copied(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.run("echo first second");
    program.sees("\nfirst second");

    let from = program.place_of("second");
    let (width, _) = program.cell();
    program.drag(from, from + point(px(width * 5.), px(0.)));
    program.ui.press("ctrl-c");
    until(program.ui.cx, "it is copied", |cx| {
        cx.read_from_clipboard().and_then(|item| item.text()).as_deref() == Some("secon")
    });
    // It is not selected any more, although nothing was typed: now it
    // interrupts.
    let before = program.text();
    program.ui.press("ctrl-c");
    program.waits("a new line", |text| text.len() > before.len() && text.ends_with('>'));
    program.ui.write("rest");
    program.ui.press("ctrl-c");
    program.waits("a new line", |text| text.contains(">rest\n") && text.ends_with('>'));

    // Blanks are nothing to copy.
    program.ui.write("blank");
    program.sees(">blank");
    let after = program.place_of("blank") + point(px(program.cell().0 * 9.), px(0.));
    program.click(after, MouseButton::Left, 2, Modifiers::default());
    program.ui.press("ctrl-c");
    program.waits("it interrupts", |text| text.contains(">blank\n") && text.ends_with('>'));
    assert_eq!(program.copied().as_deref(), Some("secon"));

    let from = program.place_of("first");
    program.click(from, MouseButton::Left, 2, Modifiers::default());
    program.ui.press("ctrl-shift-c");
    assert_eq!(program.copied().as_deref(), Some("first"));

    program.click(from, MouseButton::Left, 3, Modifiers::default());
    program.ui.press("ctrl-shift-c");
    assert_eq!(program.copied().as_deref().map(str::trim_end), Some("first second"));

    let (width, _) = program.cell();
    program.ui.click_at(from);
    let shift = Modifiers { shift: true, ..Modifiers::default() };
    program.click(from + point(px(width * 8.), px(0.)), MouseButton::Left, 1, shift);
    program.ui.press("ctrl-shift-c");
    assert_eq!(program.copied().as_deref(), Some("first se"));

    // The menu does the same.
    program.click(from, MouseButton::Right, 1, Modifiers::default());
    program.ui.click("Select all");
    program.click(from, MouseButton::Right, 1, Modifiers::default());
    program.ui.click("Copy");
    assert!(program.copied().is_some_and(|text| text.contains("echo first second")));
}

#[gpui_kit::test]
fn several_lines_are_pasted_only_when_wanted(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.waits("the shell is there", |text| text.ends_with('>'));

    program.ui.cx.write_to_clipboard(ClipboardItem::new_string("echo one line".into()));
    program.ui.press("ctrl-v");
    program.sees(">echo one line");
    assert!(!program.ui.is_open());
    program.ui.press("enter");
    program.sees("\none line");

    program.ui.cx.write_to_clipboard(ClipboardItem::new_string("echo 1st\necho 2nd\n".into()));
    program.ui.press("ctrl-v");
    assert!(program.ui.is_open() && program.ui.has("Paste 2 lines?"));
    program.ui.press("escape");
    assert!(!program.ui.is_open());
    assert_eq!(program.ui.focused(), ["Terminal"]);
    program.ui.press("ctrl-v");
    assert!(program.ui.has("echo 1st\necho 2nd"), "it says what would run");
    program.ui.press("enter");
    program.sees("\n2nd");
    assert_eq!(program.text().matches("\n1st").count(), 1, "the first time it was not wanted");
}

#[gpui_kit::test]
fn a_program_that_knows_pasted_text_gets_it_without_a_question(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.listen(&path, "\\033[?2004h");
    program.ui.cx.write_to_clipboard(ClipboardItem::new_string("one\r\ntwo".into()));
    program.ui.press("ctrl-v");
    assert!(!program.ui.is_open());
    program.sees("ready ^[[200~one^Mtwo^[[201~");
}

#[gpui_kit::test]
fn the_wheel_and_the_scrollbar_show_what_was_before(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.run("for /l %i in (1,1,300) do @echo line %i.");
    program.sees("line 300.");
    let middle = program.grid().bounds().center();
    program.wheel(middle, 10.);
    assert!(!program.text().contains("line 300."));
    assert!(program.text().contains("line 285."));

    // Typing leads back to the end.
    program.ui.write("x");
    program.sees("line 300.");
    program.ui.press("shift-pageup");
    assert!(!program.text().contains("line 300."));
    program.ui.press("shift-pagedown");
    assert!(program.text().contains("line 300."));

    let bounds = program.grid().bounds();
    let bottom = point(bounds.right() - px(8.), bounds.bottom() - px(20.));
    program.drag(bottom, point(bottom.x, bounds.top()));
    assert!(program.text().contains("Microsoft"), "to the first line:\n{}", program.text());
}

#[gpui_kit::test]
fn the_height_is_remembered(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    let before = program.grid().bounds().size.height;
    let strip = program.ui.find("Resize the terminal").bounds().center();
    program.drag(strip, strip - point(px(0.), px(50.)));
    assert_eq!(program.grid().bounds().size.height, before + px(50.));
    let height =
        |program: &mut Program| program.ui.with(|_, cx| memory::get("gg.terminal.height", cx).unwrap());
    assert_eq!(height(&mut program), 310);

    // Never so high that nothing else is left, never too low to be used.
    let strip = program.ui.find("Resize the terminal").bounds().center();
    program.drag(strip, point(strip.x, px(0.)));
    assert_eq!(height(&mut program), 700 - 260);
    let strip = program.ui.find("Resize the terminal").bounds().center();
    program.drag(strip, point(strip.x, px(699.)));
    assert_eq!(height(&mut program), 120);

    // The keyboard changes it too, once Tab has led there. In the terminal Tab
    // is for the shell, so this begins at the button before it.
    program.ui.with(|window, cx| window.focus_next(cx));
    program.ui.tab_to("Resize the terminal");
    program.ui.press("up");
    program.ui.press("shift-up");
    assert_eq!(height(&mut program), 160);
    program.ui.press("down");
    assert_eq!(height(&mut program), 152);

    let double = ClickOptions::new().with_count(2);
    program.ui.with(|window, cx| window.click_with_options("terminal-resize", double, cx));
    assert_eq!(height(&mut program), 260);
}

#[gpui_kit::test]
fn the_height_is_the_same_in_every_tab(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (one, two) = (place.repo("one"), place.repo("two"));
    let mut program = start(&place, &[&one, &two], cx);
    program.toggle();
    let before = program.grid().bounds().size.height;
    let model = program.model.clone();
    program.ui.with(|_, cx| model.update(cx, |model, cx| model.open(&one, cx)));
    until(program.ui.cx, "the other repository is in front", |cx| {
        let active = model.read_with(cx, |model, _| model.active().cloned());
        active.is_some_and(|repo| repo.read_with(cx, |repo, _| repo.path() == one))
    });
    let strip = program.ui.find("Resize the terminal").bounds().center();
    program.drag(strip, strip - point(px(0.), px(50.)));
    program.ui.with(|_, cx| model.update(cx, |model, cx| model.open(&two, cx)));
    program.ui.with(|_, _| ());
    assert_eq!(program.grid().bounds().size.height, before + px(50.));
}

#[gpui_kit::test]
fn a_smaller_window_limits_the_height_and_a_larger_one_brings_it_back(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    let resize = |program: &mut Program, height: f32| {
        let window = program.ui.cx.windows()[0];
        VisualTestContext::from_window(window, program.ui.cx).simulate_resize(size(px(1000.), px(height)));
        program.ui.with(|_, _| ());
    };
    let panel = |program: &mut Program| {
        let elements = program.ui.elements();
        let panel = elements.iter().find(|element| element.role() == Some(Role::Region));
        f32::from(panel.expect("no panel").bounds().size.height)
    };
    let remembered =
        |program: &mut Program| program.ui.with(|_, cx| memory::get("gg.terminal.height", cx).unwrap());
    program.toggle();
    // Nobody has chosen one yet, and a press does not either.
    resize(&mut program, 500.);
    let strip = program.ui.find("Resize the terminal").bounds().center();
    program.ui.click_at(strip);
    assert_eq!(program.ui.with(|_, cx| memory::get("gg.terminal.height", cx)), None);
    resize(&mut program, 700.);
    let strip = program.ui.find("Resize the terminal").bounds().center();
    program.drag(strip, point(strip.x, px(0.)));
    assert_eq!((panel(&mut program), remembered(&mut program)), (440., 440.into()));

    resize(&mut program, 600.);
    assert_eq!((panel(&mut program), remembered(&mut program)), (340., 440.into()));
    // A press that moves nothing changes nothing, nor does going back to where it
    // began.
    let strip = program.ui.find("Resize the terminal").bounds().center();
    program.ui.click_at(strip);
    program.press_and_drag(strip, strip + point(px(0.), px(40.)));
    assert_eq!(panel(&mut program), 300.);
    program.ui.with(|window, cx| window.pointer_up(strip, MouseButton::Left, cx));
    assert_eq!((panel(&mut program), remembered(&mut program)), (340., 440.into()));
    resize(&mut program, 700.);
    assert_eq!(panel(&mut program), 440.);
    // The first height would not be seen here either.
    resize(&mut program, 500.);
    program.ui.double_click("terminal-resize");
    assert_eq!((panel(&mut program), remembered(&mut program)), (240., 440.into()));
    resize(&mut program, 700.);
    assert_eq!(panel(&mut program), 440.);

    // The keyboard begins at what is seen, and what changes nothing is not kept.
    resize(&mut program, 600.);
    program.ui.with(|window, cx| window.focus_next(cx));
    program.ui.tab_to("Resize the terminal");
    program.ui.press("up");
    assert_eq!((panel(&mut program), remembered(&mut program)), (340., 440.into()));
    program.ui.press("down");
    assert_eq!((panel(&mut program), remembered(&mut program)), (332., 332.into()));

    // So does the mouse.
    let strip = program.ui.find("Resize the terminal").bounds().center();
    program.drag(strip, strip + point(px(0.), px(40.)));
    assert_eq!((panel(&mut program), remembered(&mut program)), (292., 292.into()));
}

/// Reports of buttons and dragging, as text.
const MOUSE: &str = "\\033[?1002h\\033[?1006h";

#[gpui_kit::test]
fn a_program_can_use_the_mouse(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.listen(&path, "\\033[?1000h\\033[?1006h");
    let at = program.place_of("ready");
    program.ui.cx.write_to_clipboard(ClipboardItem::new_string("before".into()));
    program.click(at, MouseButton::Left, 2, Modifiers::default());
    program.ui.press("ctrl-shift-c");
    assert_eq!(program.copied().as_deref(), Some("before"), "nothing is selected");
    program.sees("ready ^[[<0;1;");

    // With Shift the mouse belongs to the terminal.
    let shift = Modifiers { shift: true, ..Modifiers::default() };
    program.click(at, MouseButton::Left, 2, shift);
    program.ui.press("ctrl-shift-c");
    assert!(program.copied().is_some_and(|text| text.starts_with("ready")));
}

#[gpui_kit::test]
fn a_link_is_opened_only_when_wanted(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    // The character in its address would turn around how the rest is shown.
    let link = "\x1b]8;;https://example.com/\u{202e}somewhere\x07harmless\x1b]8;;\x07 text";
    commit(&path, "link.txt", link, "Link");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    // UTF-8, from the next line on.
    program.run("chcp 65001 >nul");
    program.run("type link.txt");
    program.sees("\nharmless text");
    let at = program.place_of("text");
    program.ui.click_at(at);
    assert!(!program.ui.is_open());

    let at = program.place_of("harmless");
    program.ui.click_at(at);
    assert!(program.ui.is_open());
    // It says where it leads, whatever the text is.
    assert!(program.ui.has("Open this address in the browser?"));
    assert!(program.ui.has("https://example.com/<U+202E>somewhere"));
    program.ui.press("escape");
    assert!(!program.ui.is_open());
}

#[gpui_kit::test]
fn selecting_beyond_the_edge_scrolls(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.run("for /l %i in (1,1,300) do @echo line %i.");
    program.sees("line 300.");
    let bounds = program.grid().bounds();
    let above = point(bounds.center().x, bounds.top() - px(60.));
    let ui = &mut program.ui;
    ui.move_to(bounds.center());
    ui.with(|window, cx| window.pointer_down(bounds.center(), MouseButton::Left, cx));
    ui.with(|window, cx| window.pointer_move(above, Some(MouseButton::Left), cx));
    ui.wait(400);
    assert!(!program.text().contains("line 300."), "{}", program.text());
    program.ui.with(|window, cx| window.pointer_up(above, MouseButton::Left, cx));
    let before = program.text();
    program.ui.wait(400);
    assert_eq!(program.text(), before, "it stops with the button");
    program.ui.press("ctrl-c");
    assert!(program.copied().is_some_and(|text| text.lines().count() > 10));
}

#[gpui_kit::test]
fn changing_the_height_leaves_the_keyboard_with_the_shell(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.waits("the shell is there", |text| text.ends_with('>'));

    let strip = program.ui.find("Resize the terminal").bounds().center();
    program.drag(strip, strip - point(px(0.), px(50.)));
    assert_eq!(program.ui.focused(), ["Terminal"]);
    program.run("echo dragged");
    program.sees("\ndragged");

    program.ui.double_click("terminal-resize");
    assert_eq!(program.ui.focused(), ["Terminal"]);
    program.run("echo clicked");
    program.sees("\nclicked");
}

/// The first two numbers of `mode con` are the lines and columns programs have.
fn told_size(program: &mut Program, mark: &str) -> [usize; 2] {
    program.run(&format!("cls & mode con & echo {mark}"));
    program.sees(&format!("\n{mark}"));
    let text = program.text();
    let mut numbers =
        text.split(|letter: char| !letter.is_ascii_digit()).filter_map(|part| part.parse().ok());
    [numbers.next().unwrap(), numbers.next().unwrap()]
}

#[gpui_kit::test]
fn programs_are_told_the_size(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.waits("the shell is there", |text| text.ends_with('>'));
    let before = program.fits();
    assert_eq!(told_size(&mut program, "first"), before);

    let strip = program.ui.find("Resize the terminal").bounds().center();
    program.drag(strip, strip - point(px(0.), px(120.)));
    let after = program.fits();
    assert!(after[0] > before[0]);
    assert_eq!(told_size(&mut program, "second"), after);
}

#[gpui_kit::test]
fn closing_the_tab_ends_its_shell(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (one, two) = (place.repo("one"), place.repo("two"));
    let mut program = start(&place, &[&one, &two], cx);
    program.toggle();
    // Windows keeps a folder as long as a program works in it.
    program.run("mkdir held & cd held & echo in%NUMBER_OF_PROCESSORS:~0,0%side");
    program.sees("\ninside");
    let held = std::path::Path::new(&two).join("held");
    assert!(std::fs::remove_dir(&held).is_err(), "the shell is there");

    let model = program.model.clone();
    program.ui.with(|_, cx| model.update(cx, |model, cx| model.close(&two, cx)));
    until(program.ui.cx, "the shell has ended", |_| std::fs::remove_dir(&held).is_ok());
}

#[gpui_kit::test]
fn a_program_hears_whether_it_has_the_focus(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.listen(&path, "\\033[?1004h");
    let before = program.text();
    program.ui.with(|window, cx| window.focus_next(cx));
    program.waits("it lost the focus", |text| text != before && text.ends_with("^[[O"));
    let grid = program.grid().bounds().center();
    program.ui.click_at(grid);
    program.waits("it has the focus", |text| text.ends_with("^[[O^[[I"));
}

#[gpui_kit::test]
fn a_program_hears_of_a_button_that_goes_up_beside_the_text(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.listen(&path, MOUSE);
    let at = program.place_of("ready");
    let [rows, columns] = program.fits();
    // Far outside of the terminal, and for the last one of the window.
    for (x, y, column, row) in [(0., -300., 1, 1), (700., 0., columns, 0), (0., 500., 1, rows)] {
        let to = at + point(px(x), px(y));
        program.press_and_drag(at, to);
        program.ui.with(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
        let place = if row == 0 { format!("{column};") } else { format!("{column};{row}") };
        program.waits(&format!("it went up at {place}"), |text| {
            let text = text.replace('\n', "");
            let last = text.rsplit("^[[<0;").next().unwrap();
            last.starts_with(&place) && last.ends_with('m') && text.contains(&format!("^[[<32;{place}"))
        });
    }
}

#[gpui_kit::test]
fn a_program_hears_of_two_buttons(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.listen(&path, MOUSE);
    let at = program.place_of("ready");
    let ui = &mut program.ui;
    ui.move_to(at);
    ui.with(|window, cx| window.pointer_down(at, MouseButton::Left, cx));
    ui.with(|window, cx| window.pointer_down(at, MouseButton::Right, cx));
    ui.with(|window, cx| window.pointer_up(at, MouseButton::Right, cx));
    ui.with(|window, cx| window.pointer_up(at, MouseButton::Left, cx));
    program.waits("both went up", |text| {
        let kinds: Vec<_> = text.split("^[[<").skip(1).collect();
        let kinds = kinds.iter().map(|kind| (kind.split(';').next().unwrap(), kind.ends_with('m')));
        kinds.eq([("0", false), ("2", false), ("2", true), ("0", true)])
    });
}

/// The numbers of each report of the mouse, without the first.
fn reports(text: &str) -> Vec<String> {
    let text = text.replace('\n', "");
    text.split("^[[<").skip(1).map(str::to_owned).collect()
}

#[gpui_kit::test]
fn a_program_hears_of_a_button_nobody_saw_going_up(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.listen(&path, MOUSE);
    let at = program.place_of("ready");
    let is = |text: &str, count: usize| {
        let reports = reports(text);
        let is_up = |(at, report): (usize, &String)| {
            report.starts_with("0;") && report.ends_with(if at % 2 == 0 { 'M' } else { 'm' })
        };
        reports.len() == count && reports.iter().enumerate().all(is_up)
    };
    // Beside the window, so that the mouse comes back without it.
    program.ui.move_to(at);
    program.ui.with(|window, cx| window.pointer_down(at, MouseButton::Left, cx));
    program.waits("it went down", |text| is(text, 1));
    program.ui.move_to(at);
    program.waits("it went up beside the window", |text| is(text, 2));

    // While the terminal is hidden.
    program.ui.with(|window, cx| window.pointer_down(at, MouseButton::Left, cx));
    program.waits("it is down again", |text| is(text, 3));
    program.toggle();
    program.toggle();
    program.waits("it went up when the terminal was hidden", |text| is(text, 4));
}

#[gpui_kit::test]
fn a_program_hears_where_the_wheel_turned(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.listen(&path, MOUSE);
    let row = program.text().lines().count();
    let (width, height) = program.cell();
    let at = program.place_of("ready") + point(px(width * 4.), px(height * 2.));
    program.wheel(at, 1.);
    program.waits("where it was", |text| reports(text) == [format!("64;5;{}M", row + 2)]);
}

#[gpui_kit::test]
fn alt_selects_a_block_and_moves_the_cursor(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.run("echo abcdef& echo ghijkl");
    program.sees("\nabcdef\nghijkl");
    program.waits("the shell is there again", |text| text.ends_with('>'));

    let alt = Modifiers { alt: true, ..Modifiers::default() };
    let from = program.place_of("cdef");
    let to = program.place_of("kl");
    let button = MouseButton::Left;
    program.ui.move_to(from);
    program.ui.with(|window, cx| {
        let down =
            MouseDownEvent { button, position: from, modifiers: alt, click_count: 1, first_mouse: false };
        window.dispatch_event(down.to_platform_input(), cx);
    });
    program.ui.with(|window, cx| window.pointer_move(to, Some(button), cx));
    program.ui.with(|window, cx| window.pointer_up(to, button, cx));
    program.ui.press("ctrl-shift-c");
    assert_eq!(program.copied().as_deref(), Some("cd\nij"));

    program.ui.write("echo 13");
    program.sees(">echo 13");
    let three = program.place_of("3");
    program.click(three, button, 1, alt);
    program.ui.write("2");
    program.ui.press("enter");
    program.sees("\n123");
}

#[gpui_kit::test]
fn a_link_that_is_selected_is_not_opened(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let address = format!("https://example.com/{}", "long".repeat(990));
    commit(&path, "link.txt", &format!("\x1b]8;;{address}\x07harmless\x1b]8;;\x07 text"), "Link");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.run("type link.txt");
    program.sees("\nharmless text");
    let at = program.place_of("harmless");
    let (width, _) = program.cell();
    program.drag(at, at + point(px(width * 4.), px(0.)));
    assert!(!program.ui.is_open());
    program.ui.press("ctrl-shift-c");
    assert_eq!(program.copied().as_deref(), Some("harm"));

    // Both answers can be seen, however long the address is.
    program.ui.click_at(at);
    assert!(program.ui.has(&address));
    for answer in ["Open", "Cancel"] {
        let bounds = program.ui.find(answer).bounds();
        assert!(bounds.top() > px(0.) && bounds.bottom() < px(700.), "{answer} is at {bounds:?}");
    }
}

#[gpui_kit::test]
fn the_panel_has_a_name(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    let elements = program.ui.elements();
    let panel = elements.iter().find(|element| element.role() == Some(Role::Region));
    assert_eq!(panel.and_then(|panel| panel.label()), Some("Terminal"));
}

#[gpui_kit::test]
fn the_terminal_keeps_running_behind_a_page(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let mut program = start(&place, &[&path], cx);
    program.toggle();
    program.sees(">");
    program.run("ping -n 2 127.0.0.1 > nul & echo th^ere & echo 1 > done.txt");

    let page = |program: &mut Program, page| {
        let model = program.model.clone();
        program.ui.with(|_, cx| model.update(cx, |model, cx| model.show_page(page, cx)));
    };
    page(&mut program, Page::Settings(SettingsTab::General));
    assert!(!program.is_shown());
    assert_eq!(program.ui.focused(), ["Exit settings"]);
    program.ui.write("not for the shell");
    program.ui.press("ctrl-`");
    let done = std::path::Path::new(&path).join("done.txt");
    until(program.ui.cx, "the shell goes on", |_| done.exists());
    program.ui.press("escape");
    assert!(program.is_shown(), "the shortcut did nothing");
    program.sees("there");
    // What is typed next is for the shell again.
    program.run("echo ag^ain");
    program.sees("again");
    assert!(!program.text().contains("not for"));
    assert_eq!(program.views.borrow().len(), 1, "it is the same one");
}
