//! The file in the middle, as a user meets it: with a real core and real
//! repositories. What lines there are is read from what they copy.

mod common;

use std::time::Duration;

use common::place::{commit, git, until, wait, write, Place};
use common::Ui;
use gitgud_native::app::{AppModel, RepoEvent, RepoState};
use gitgud_native::code::{self, CodeView};
use gpui_kit::test::{ElementSnapshot, TestEventExt as _};
use gpui_kit::{
    div, point, prelude::*, px, Bounds, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, Role, ScrollDelta,
    ScrollEvent, TestAppContext, Window,
};
use gud_store::{Session, SessionTab};
use gud_ui_core::changes::{OpenFile, Side};
use gud_ui_core::repo::Scope;

/// A list and the file that it opens.
struct Stage {
    list: FocusHandle,
    code: Option<Entity<CodeView>>,
    width: Pixels,
}

impl Focusable for Stage {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.list.clone()
    }
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let list = div().id("list").track_focus(&self.list).h(px(20.));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(list)
            .child(div().flex_1().min_h_0().w(self.width).children(self.code.clone()))
    }
}

struct Opened<'a> {
    ui: Ui<'a>,
    repo: Entity<RepoState>,
    stage: Entity<Stage>,
}

fn open<'a>(place: &Place, path: &str, cx: &'a mut TestAppContext) -> Opened<'a> {
    let model: Entity<AppModel> = place.model(cx);
    let core = model.read_with(cx, |model, _| model.bridge().core().clone());
    let tab = SessionTab { path: path.into(), alias: None, parent: None };
    let session = Session { tabs: vec![tab], active: Some(path.into()) };
    core.set_session(session, core.list_profiles().unwrap().active).unwrap();
    let (mut ui, stage) = Ui::open(cx, |window, cx| {
        let list = cx.focus_handle();
        window.focus(&list, cx);
        Stage { list, code: None, width: px(1000.) }
    });
    ui.cx.update(code::init);
    ui.with(|_, cx| model.update(cx, |model, cx| model.start(cx)));
    until(ui.cx, "the repository is read", |cx| {
        model.read_with(cx, |model, cx| {
            model.active().is_some_and(|repo| {
                let data = repo.read(cx).data();
                data.stashes.is_some() && data.graph.is_some()
            })
        })
    });
    let repo = model.read_with(ui.cx, |model, _| model.active().unwrap().clone());
    Opened { ui, repo, stage }
}

impl Opened<'_> {
    fn is_shown(&mut self) {
        let (repo, stage) = (self.repo.clone(), self.stage.clone());
        self.ui.with(|window, cx| {
            stage.update(cx, |stage, cx| {
                if stage.code.is_none() {
                    stage.code = Some(cx.new(|cx| CodeView::new(&repo, window, cx)));
                    cx.notify();
                }
            });
        });
    }

    fn changed(&mut self, file: &str, side: Side) {
        let open = OpenFile { path: file.into(), side };
        self.repo.update(self.ui.cx, |repo, cx| repo.open_changed_file(Some(open), cx));
        self.is_shown();
    }

    fn commit(&mut self, oid: &str, file: &str) {
        self.repo.update(self.ui.cx, |repo, cx| {
            repo.select(Some(oid.into()), cx);
            repo.open_commit_file(Some(file.into()), cx);
        });
        self.is_shown();
    }

    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Ui) -> bool) {
        let start = std::time::Instant::now();
        while !done(&mut self.ui) {
            if start.elapsed() > Duration::from_secs(20) {
                panic!("{what} is not among {:?}", self.names());
            }
            wait(self.ui.cx, 5);
        }
    }

    /// Waits for something with this name.
    fn has(&mut self, label: &str) {
        self.until(label, |ui| ui.has(label));
    }

    fn all(&mut self, label: &str) -> Vec<ElementSnapshot> {
        self.ui.elements().into_iter().filter(|element| element.label() == Some(label)).collect()
    }

    fn copied(&mut self, keys: &[&str]) -> String {
        for key in keys {
            self.ui.press(key);
        }
        self.ui.press("ctrl-c");
        let text = self.ui.cx.read_from_clipboard().and_then(|item| item.text());
        text.unwrap_or_default().replace("\r\n", "\n")
    }

    /// The pane with the code of this file, which is where the keys go.
    fn focus(&mut self, file: &str) {
        self.until(file, |ui| {
            let mut all = ui.elements().into_iter();
            all.any(|element| element.role() == Some(Role::Document) && element.label() == Some(file))
        });
        let code = self
            .ui
            .elements()
            .into_iter()
            .find(|element| element.role() == Some(Role::Document) && element.label() == Some(file));
        let bounds = code.expect("the code").bounds();
        self.ui.click_at(point(bounds.left() + px(400.), bounds.bottom() - px(30.)));
    }

    fn click_first(&mut self, label: &str) {
        let at = self.all(label)[0].bounds().center();
        self.ui.click_at(at);
    }

    /// Where the text is.
    fn code(&mut self) -> Bounds<Pixels> {
        let mut elements = self.ui.elements().into_iter();
        let code = elements.rfind(|element| element.role() == Some(Role::Document));
        code.expect("the code").bounds()
    }

    /// The middle of a line in a diff or a file, so many characters from its start.
    fn at(&mut self, left: f32, line: f32, character: f32) -> Point<Pixels> {
        let code = self.code();
        point(code.left() + px(left + 6.6 * character), code.top() + px(6. + 16. * line + 8.))
    }

    fn click_times(&mut self, position: Point<Pixels>, click_count: usize) {
        self.ui.with(|window, cx| {
            let (button, modifiers) = (MouseButton::Left, window.modifiers());
            let down = MouseDownEvent { button, position, modifiers, click_count, first_mouse: false };
            window.dispatch_event(down.to_platform_input(), cx);
            let up = MouseUpEvent { button, position, modifiers, click_count };
            window.dispatch_event(up.to_platform_input(), cx);
        });
    }

    /// Turns the wheel towards the user, by so many notches.
    fn wheel(&mut self, notches: f32, modifiers: Modifiers) {
        let position = self.code().center();
        let delta = ScrollDelta::Lines(point(0., -3. * notches));
        self.ui.with(|window, cx| {
            let event = ScrollEvent { position, delta, modifiers, ..Default::default() };
            window.dispatch_event(event.to_platform_input(), cx);
            window.change_modifiers(Modifiers::default(), cx);
        });
    }

    /// Reads the repository again, as Refresh does.
    fn refresh(&mut self) {
        self.repo.update(self.ui.cx, |repo, cx| drop(repo.refresh(Scope::All, cx)));
    }

    /// As where a folder cannot be watched: nobody tells about changed files.
    fn is_not_watched(&mut self) {
        let (core, path) =
            self.repo.read_with(self.ui.cx, |repo, _| (repo.bridge().core().clone(), repo.path().to_owned()));
        core.close_repo(path).unwrap();
    }

    /// What has the focus: of things within each other the innermost.
    fn focused(ui: &mut Ui) -> String {
        ui.focused().pop().unwrap_or_default()
    }

    fn tab_to(&mut self, label: &str) {
        for _ in 0..30 {
            if Self::focused(&mut self.ui) == label {
                return;
            }
            self.ui.press("tab");
        }
        panic!("Tab does not reach {label}");
    }

    /// The keys go to the text, not to something in it.
    fn is_code_focused(&mut self, file: &str) -> bool {
        self.ui.focused() == [file]
    }

    fn names(&mut self) -> Vec<String> {
        self.ui.elements().iter().filter_map(|element| element.label().map(str::to_owned)).collect()
    }
}

fn lines(range: std::ops::RangeInclusive<u32>, end: &str) -> String {
    range.map(|line| format!("line {line}{end}")).collect()
}

#[gpui_kit::test]
fn one_hunk_of_a_file_with_windows_line_ends_is_staged(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let old = lines(1..=40, "\r\n");
    commit(&path, "b.txt", &old, "Lines");
    let new = old.replace("line 2\r", "second\r").replace("line 39\r", "last but one\r");
    write(&path, "b.txt", &new);
    let mut all = open(&place, &path, cx);
    all.changed("b.txt", Side::Unstaged);
    all.has("Stage this hunk");
    assert_eq!(all.all("Stage this hunk").len(), 2);
    assert!(all.ui.has("Stage file"));

    let second = all.all("Stage this hunk")[1].bounds().center();
    all.ui.click_at(second);
    all.until("one is left", |ui| {
        ui.elements().iter().filter(|element| element.label() == Some("Stage this hunk")).count() == 1
    });
    assert_eq!(git(&path, &["show", ":b.txt"]), old.replace("line 39\r", "last but one\r").trim());
    assert_eq!(std::fs::read_to_string(format!("{path}/b.txt")).unwrap(), new, "the file is as it was");

    all.changed("b.txt", Side::Staged);
    all.has("Unstage this hunk");
    all.ui.click("Unstage this hunk");
    all.until("nothing is staged", |_| git(&path, &["diff", "--cached", "--name-only"]).is_empty());
}

#[gpui_kit::test]
fn opening_a_file_leaves_the_focus_in_the_list(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let oid = commit(&path, "b.txt", "one\n", "Second");
    write(&path, "a.txt", "two\n");
    let mut all = open(&place, &path, cx);
    let list = all.stage.read_with(all.ui.cx, |stage, _| stage.list.clone());
    let is_there = |all: &mut Opened| all.ui.with(|window, _| list.is_focused(window));
    all.changed("a.txt", Side::Unstaged);
    all.has("Stage this hunk");
    assert!(is_there(&mut all));
    all.commit(&oid, "b.txt");
    all.has("Diff");
    all.has("b.txt");
    assert!(is_there(&mut all));
}

#[gpui_kit::test]
fn the_file_chosen_last_is_shown(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    for n in 0..8 {
        commit(&path, &format!("{n}.txt"), "one\n", "More");
        write(&path, &format!("{n}.txt"), &format!("number {n}\n"));
    }
    let mut all = open(&place, &path, cx);
    // Faster than any of them is read.
    for n in 0..8 {
        all.changed(&format!("{n}.txt"), Side::Unstaged);
    }
    all.has("Stage this hunk");
    wait(all.ui.cx, 300);
    all.focus("7.txt");
    let text = all.copied(&["ctrl-a"]);
    assert!(text.contains("+number 7") && !text.contains("number 6"), "{text}");
}

#[gpui_kit::test]
fn files_without_hunks_say_why(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    std::fs::write(format!("{path}/picture.bin"), [0u8, 1, 2, 3]).unwrap();
    git(&path, &["add", "."]);
    git(&path, &["commit", "-qm", "Second"]);
    std::fs::write(format!("{path}/picture.bin"), [0u8, 1, 2, 4]).unwrap();
    write(&path, "new.txt", "new\n");
    // A repository within this one is all one entry.
    std::fs::create_dir(format!("{path}/inner")).unwrap();
    git(&format!("{path}/inner"), &["init", "-q"]);
    let mut all = open(&place, &path, cx);
    all.changed("picture.bin", Side::Unstaged);
    all.has("Binary file — whole-file staging only.");
    all.changed("new.txt", Side::Unstaged);
    all.has("New file — stage the entire file.");
    all.focus("new.txt");
    assert!(all.copied(&["ctrl-a"]).ends_with("+new"));
    assert!(!all.ui.has("Stage this hunk") && all.ui.has("Stage file"));
    all.changed("inner/", Side::Unstaged);
    all.has("Untracked directory — stage the entire directory.");
}

#[gpui_kit::test]
fn pictures_are_shown_as_pictures(cx: &mut TestAppContext) {
    let png = |width: u32| {
        let mut bytes = std::io::Cursor::new(Vec::new());
        let picture = image::RgbaImage::from_pixel(width, 2, image::Rgba([9, 99, 199, 255]));
        picture.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    };
    let place = Place::new(cx);
    let path = place.repo("one");
    std::fs::write(format!("{path}/logo.png"), png(3)).unwrap();
    git(&path, &["add", "."]);
    git(&path, &["commit", "-qm", "Logo"]);
    let added = git(&path, &["rev-parse", "HEAD"]).trim().to_owned();
    let (before, after) = (png(3).len(), png(5).len());
    std::fs::write(format!("{path}/logo.png"), png(5)).unwrap();
    std::fs::write(format!("{path}/new.PNG"), png(4)).unwrap();
    let mut all = open(&place, &path, cx);
    all.changed("logo.png", Side::Unstaged);
    all.has(&format!("Before 3 × 2 · {before} B"));
    all.has(&format!("After 5 × 2 · {after} B"));
    all.changed("new.PNG", Side::Unstaged);
    all.has(&format!("Added image 4 × 2 · {} B", png(4).len()));
    all.commit(&added, "logo.png");
    all.has(&format!("Added image 3 × 2 · {before} B"));
    assert!(!all.ui.has("Inline") && !all.ui.has("Side by side"));
    all.ui.click("File");
    all.has(&format!("File 3 × 2 · {before} B"));
}

#[gpui_kit::test]
fn changes_on_the_disk_are_followed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    write(&path, "a.txt", "two\n");
    let mut all = open(&place, &path, cx);
    all.changed("a.txt", Side::Unstaged);
    all.has("Stage this hunk");
    write(&path, "a.txt", "three\n");
    // Git says the same about the file as before.
    let model = all.ui.with(|_, cx| AppModel::get(cx));
    let events = model.read_with(all.ui.cx, |model, _| model.bridge().core().events().clone());
    let last = std::time::Instant::now();
    events.send(gud_app::Event::FsChanged { path: path.clone(), only_files: true, last });
    all.focus("a.txt");
    let mut text = String::new();
    for _ in 0..400 {
        text = all.copied(&["ctrl-a"]);
        if text.contains("+three") {
            return;
        }
        wait(all.ui.cx, 5);
    }
    panic!("{text}");
}

#[gpui_kit::test]
fn a_diff_hides_what_is_equal_and_copies_what_is_selected(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let old = lines(1..=60, "\n");
    commit(&path, "b.txt", &old, "Lines");
    let new = old.replace("line 30\n", "thirty\nand more\n");
    let oid = commit(&path, "b.txt", &new, "Change");
    let mut all = open(&place, &path, cx);
    all.commit(&oid, "b.txt");
    all.has("Show these lines: 26 hidden lines");
    all.has("Show these lines: 28 hidden lines");
    all.focus("b.txt");
    // Hidden lines belong to what is selected, removed ones do not.
    assert_eq!(all.copied(&["ctrl-a"]), new);

    all.ui.press("ctrl-home");
    let sheet = all.copied(&["f7", "shift-down"]);
    assert_eq!(sheet, "line 30\n", "removed lines alone are copied");
    assert_eq!(all.copied(&["shift-down", "shift-down"]), "thirty\nand more\n", "and with others left out");

    // The first line was hidden when the caret went there.
    all.ui.click("Show these lines: 25 hidden lines");
    assert!(!all.ui.has("Show these lines: 25 hidden lines"));
    all.ui.press("ctrl-home");
    assert_eq!(all.copied(&["shift-end"]), "line 1");
    all.ui.click("Hide these lines again");
    assert!(all.ui.has("Show these lines: 26 hidden lines"));
}

#[gpui_kit::test]
fn text_is_found_also_where_it_is_hidden(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let old = lines(1..=60, "\n");
    commit(&path, "b.txt", &old, "Lines");
    let oid = commit(&path, "b.txt", &old.replace("line 30\n", "thirty\n"), "Change");
    let mut all = open(&place, &path, cx);
    all.commit(&oid, "b.txt");
    all.focus("b.txt");
    all.ui.press("ctrl-home");
    all.repo.update(all.ui.cx, |_, cx| cx.emit(RepoEvent::Find));
    all.has("Find");
    all.ui.press("ctrl-a");
    all.ui.write("line 5");
    all.has("1 of 11");
    all.ui.press("enter");
    all.has("2 of 11");
    all.ui.press("shift-enter");
    all.ui.press("shift-enter");
    all.has("11 of 11");
    all.ui.press("alt-w");
    all.has("1 of 1");
    all.ui.press("escape");
    assert!(!all.ui.has("1 of 1"));
    assert_eq!(all.copied(&[]), "line 5", "what was found is selected");

    // The removed line is found too, in its place.
    all.ui.press("ctrl-f");
    all.ui.press("alt-w");
    all.ui.write("line 30");
    all.has("1 of 1");
    all.ui.press("escape");
    assert_eq!(all.copied(&[]), "line 30");
    all.ui.press("ctrl-g");
    all.ui.write("58");
    all.ui.press("enter");
    assert_eq!(all.copied(&["shift-end"]), "line 58");
}

#[gpui_kit::test]
fn the_search_goes_on_when_the_layout_changes(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let old = lines(1..=60, "\n");
    commit(&path, "b.txt", &old, "Lines");
    let oid = commit(&path, "b.txt", &old.replace("line 30\n", "line thirty\n"), "Change");
    write(&path, "c.txt", "line\n");
    let mut all = open(&place, &path, cx);
    all.commit(&oid, "b.txt");
    all.focus("b.txt");
    all.ui.press("ctrl-home");
    all.ui.press("ctrl-f");
    // It looks for the word at the caret already.
    all.has("? of 61");
    all.ui.press("enter");
    all.has("1 of 61");
    all.ui.click("Inline");
    all.has("1 of 60");
    all.ui.click("Next match");
    all.ui.click("Next match");
    assert!(all.ui.has("3 of 60"), "{:?}", all.names());
    all.ui.click("Side by side");
    all.has("3 of 61");
    all.ui.click("Next match");
    all.ui.press("f3");
    assert!(all.ui.has("5 of 61"), "{:?}", all.names());
    // Two sides are chosen, but a file on the disk has none.
    all.ui.click("Inline");
    all.has("5 of 60");
    all.repo.update(all.ui.cx, |repo, cx| repo.select(None, cx));
    all.changed("c.txt", Side::Unstaged);
    all.has("? of 1");
    all.ui.click("Next match");
    assert!(all.ui.has("1 of 1"));
    all.ui.press("escape");
    assert_eq!(all.copied(&[]), "line");
}

#[gpui_kit::test]
fn two_sides_stand_next_to_each_other(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let old = lines(1..=20, "\n");
    commit(&path, "b.txt", &old, "Lines");
    let new = old.replace("line 10\n", "ten\n");
    let oid = commit(&path, "b.txt", &new, "Change");
    let mut all = open(&place, &path, cx);
    all.commit(&oid, "b.txt");
    all.focus("b.txt");
    all.ui.click("Inline");
    assert!(all.ui.has("Side by side"));
    let bounds = all.all("b.txt").into_iter().find(|element| element.role() == Some(Role::Document));
    let bounds = bounds.unwrap().bounds();
    let left = point(bounds.left() + px(200.), bounds.bottom() - px(30.));
    all.ui.click_at(left);
    assert_eq!(all.copied(&["ctrl-a"]), old);
    all.ui.click_at(point(bounds.right() - px(200.), bounds.bottom() - px(30.)));
    assert_eq!(all.copied(&["ctrl-a"]), new);
}

#[gpui_kit::test]
fn a_file_is_shown_whole_and_with_its_commits(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let first = commit(&path, "b.txt", "one\ntwo\n", "Lines");
    let oid = commit(&path, "b.txt", "one\nTWO\n", "Change");
    let mut all = open(&place, &path, cx);
    all.commit(&oid, "b.txt");
    all.has("File");
    all.ui.click("File");
    all.focus("b.txt");
    assert_eq!(all.copied(&["ctrl-a"]), "one\nTWO\n");
    all.ui.click("Blame");
    let name = format!("{} Lines", &first[..7]);
    all.has(&name);
    all.ui.click(&name);
    let commit = all.repo.read_with(all.ui.cx, |repo, _| repo.view().commit().map(str::to_owned));
    assert_eq!(commit, Some(first));
}

#[gpui_kit::test]
fn the_keyboard_reaches_every_hunk(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let old = lines(1..=2000, "\n");
    commit(&path, "b.txt", &old, "Lines");
    let new: String = (1..=2000)
        .map(|line| if line % 100 == 50 { format!("new {line}\n") } else { format!("line {line}\n") })
        .collect();
    write(&path, "b.txt", &new);
    let mut all = open(&place, &path, cx);
    all.changed("b.txt", Side::Unstaged);
    all.focus("b.txt");
    let seen = all.all("Stage this hunk").len();
    assert!(seen < 12, "only those near what is seen are made: {seen}");
    // One after the other, although they begin out of sight.
    for n in 0..15 {
        all.ui.press("tab");
        all.ui.with(|_, _| ()); // it comes into view
        assert!(all.ui.focused().contains(&"Stage this hunk".to_owned()), "{n} {:?}", all.names());
    }
    all.ui.press("enter");
    all.until("it is staged", |_| git(&path, &["diff", "--cached"]).contains("+new 1450"));
}

#[gpui_kit::test]
fn the_mouse_selects_and_pulls(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let old = lines(1..=200, "\n");
    commit(&path, "b.txt", &old, "Lines");
    let oid = commit(&path, "b.txt", &old.replace("line 100\n", "hundred\n"), "Change");
    let mut all = open(&place, &path, cx);
    all.commit(&oid, "b.txt");
    let bar = "Show these lines: 96 hidden lines";
    all.has(bar);
    let bounds = all.ui.find(bar).bounds();
    // Its lower edge is six pixels high.
    let edge = point(bounds.right() + px(200.), bounds.bottom() + px(2.));
    all.ui.click_at(edge);
    let bar = "Show these lines: 76 hidden lines";
    assert!(all.ui.has(bar), "{:?}", all.names());
    // Pulled down by four lines, which hides them again.
    let from = all.ui.find(bar).bounds();
    let edge = point(from.right() + px(200.), from.bottom() + px(2.));
    let to = edge + point(px(0.), px(64.));
    all.ui.with(|window, cx| window.pointer_move(edge, None, cx));
    all.ui.with(|window, cx| window.pointer_down(edge, MouseButton::Left, cx));
    all.ui.with(|window, cx| window.pointer_move(to, Some(MouseButton::Left), cx));
    all.ui.with(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
    assert!(all.ui.has("Show these lines: 80 hidden lines"), "{:?}", all.names());

    all.ui.click("File");
    all.focus("b.txt");
    let code = all.ui.elements().into_iter().find(|element| element.role() == Some(Role::Document));
    let code = code.unwrap().bounds();
    let at = |line: f32| point(code.left() + px(120.), code.top() + px(6. + 16. * line + 8.));
    all.ui.with(|window, cx| window.pointer_down(at(1.), MouseButton::Left, cx));
    all.ui.with(|window, cx| window.pointer_move(at(3.), Some(MouseButton::Left), cx));
    all.ui.with(|window, cx| window.pointer_up(at(3.), MouseButton::Left, cx));
    assert_eq!(all.copied(&[]), "\nline 3\nline 4", "from behind the end of the second line");
    // Pressing a number selects its line.
    all.ui.click_at(point(code.left() + px(20.), at(4.).y));
    assert_eq!(all.copied(&[]), "line 5\n");
}

/// A file with a change every ten lines, so many in all.
fn changed_often(path: &str, changes: u32) {
    commit(path, "b.txt", &lines(1..=changes * 10, "\n"), "Lines");
    let line = |n: u32| if n % 10 == 5 { format!("new {n}\n") } else { format!("line {n}\n") };
    write(path, "b.txt", &(1..=changes * 10).map(line).collect::<String>());
}

#[gpui_kit::test]
fn work_for_a_file_ends_when_another_is_chosen(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    commit(&path, "slow.dat", "one\n", "Slow");
    let oid = commit(&path, "b.txt", "one\n", "More");
    write(&path, "slow.dat", "two\n");
    write(&path, "b.txt", "two\n");
    // Git waits for a program of the user, which shows that it is still there.
    write(&path, ".git/info/attributes", "*.dat diff=slow");
    let work = "n=0; while [ $n -lt 300 ]; do echo . >> .git/ticks; sleep 0.1; n=$((n+1)); done; cat";
    git(&path, &["config", "diff.slow.textconv", work]);
    let ticks = format!("{path}/.git/ticks");
    let count = || std::fs::metadata(&ticks).map_or(0, |file| file.len());

    let mut all = open(&place, &path, cx);
    for step in ["another file", "another view of it", "nothing"] {
        let _ = std::fs::remove_file(&ticks);
        if step == "another file" {
            all.changed("slow.dat", Side::Unstaged);
        } else {
            all.commit(&oid, "slow.dat");
            all.has("Blame");
            all.ui.click("Blame");
        }
        all.until("Git works", |_| count() > 2);
        match step {
            "another file" => {
                all.changed("b.txt", Side::Unstaged);
                all.has("Stage this hunk");
            }
            "another view of it" => all.ui.click("File"),
            _ => all.stage.update(all.ui.cx, |stage, cx| {
                stage.code = None;
                cx.notify();
            }),
        }
        // It may take a moment to end it, and then nothing more comes.
        let mut before = u64::MAX;
        all.until(&format!("the end of Git after {step} was chosen"), |ui| {
            let is_over = before == count();
            before = count();
            wait(ui.cx, 700);
            is_over
        });
        assert!(count() < 100, "it did not run to its end");
    }
}

#[gpui_kit::test]
fn each_staged_hunk_goes_although_the_state_of_the_file_stays_the_same(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    changed_often(&path, 4);
    let mut all = open(&place, &path, cx);
    all.is_not_watched();
    all.changed("b.txt", Side::Unstaged);
    all.has("Stage this hunk");
    for left in (1..4).rev() {
        let second = all.all("Stage this hunk")[if left == 1 { 1 } else { 0 }].bounds().center();
        all.ui.click_at(second);
        all.until("one less", |ui| {
            let buttons = ui.elements().into_iter().filter(|it| it.label() == Some("Stage this hunk"));
            let active = buttons.filter(|button| button.disabled() != Some(true)).count();
            assert!(active <= left, "what is being staged can be pressed again");
            active == left && !ui.elements().iter().any(|it| it.disabled() == Some(true))
        });
    }
    let staged = git(&path, &["diff", "--cached"]);
    assert!(staged.contains("+new 5") && staged.contains("+new 35") && !staged.contains("+new 25"));

    // Taken back, one of three.
    all.changed("b.txt", Side::Staged);
    all.has("Unstage this hunk");
    all.click_first("Unstage this hunk");
    all.until("two are left", |ui| {
        ui.elements().iter().filter(|it| it.label() == Some("Unstage this hunk")).count() == 2
    });
}

#[gpui_kit::test]
fn a_refused_hunk_is_read_again(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    changed_often(&path, 3);
    let mut all = open(&place, &path, cx);
    all.is_not_watched();
    all.changed("b.txt", Side::Unstaged);
    all.has("Stage this hunk");
    let text = std::fs::read_to_string(format!("{path}/b.txt")).unwrap();
    write(&path, "b.txt", &text.replace("new 5\n", "newer 5\n"));
    all.click_first("Stage this hunk");
    all.has("The diff changed; refresh and try again.");
    all.focus("b.txt");
    let mut text = String::new();
    all.until("the new text", |ui| {
        ui.press("ctrl-a");
        ui.press("ctrl-c");
        text = ui.cx.read_from_clipboard().and_then(|item| item.text()).unwrap();
        text.contains("+newer 5")
    });
    assert_eq!(git(&path, &["diff", "--cached"]), "");
    // And now it works.
    all.click_first("Stage this hunk");
    all.until("it is staged", |_| git(&path, &["diff", "--cached"]).contains("+newer 5"));
}

#[gpui_kit::test]
fn a_hunk_that_git_could_not_stage_can_be_pressed_again(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    changed_often(&path, 2);
    let mut all = open(&place, &path, cx);
    all.is_not_watched();
    all.changed("b.txt", Side::Unstaged);
    all.has("Stage this hunk");
    // As while another program works with the repository. The hunks stay the same.
    write(&path, ".git/index.lock", "");
    all.click_first("Stage this hunk");
    all.until("what Git says", |ui| {
        let mut elements = ui.elements().into_iter();
        elements.any(|element| element.label().is_some_and(|label| label.contains("index.lock")))
    });
    assert_eq!(git(&path, &["diff", "--cached"]), "");
    std::fs::remove_file(format!("{path}/.git/index.lock")).unwrap();
    all.until("both buttons", |ui| {
        let buttons = ui.elements().into_iter().filter(|it| it.label() == Some("Stage this hunk"));
        buttons.filter(|button| button.disabled() != Some(true)).count() == 2
    });
    all.click_first("Stage this hunk");
    all.until("it is staged", |_| git(&path, &["diff", "--cached"]).contains("+new 5"));
}

#[gpui_kit::test]
fn what_changes_while_the_hunks_are_read_is_shown_too(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    commit(&path, "b.dat", "one\n", "More");
    write(&path, "b.dat", "two\n");
    // Git has read the file and then takes its time, as with a large one.
    write(&path, ".git/info/attributes", "*.dat diff=slow");
    let work = "f() { cp \"$1\" .git/read; if grep -q held .git/read; then echo . >> .git/ticks; n=0; \
                while [ -e .git/hold ] && [ $n -lt 300 ]; do sleep 0.05; n=$((n+1)); done; fi; cat .git/read; }; f";
    git(&path, &["config", "diff.slow.textconv", work]);
    let ticks = format!("{path}/.git/ticks");
    let count = || std::fs::read_to_string(&ticks).map_or(0, |ticks| ticks.lines().count());

    let mut all = open(&place, &path, cx);
    all.is_not_watched();
    let refreshed = std::rc::Rc::new(std::cell::Cell::new(0));
    let _events = all.ui.cx.update(|cx| {
        let refreshed = refreshed.clone();
        cx.subscribe(&all.repo, move |_, event: &RepoEvent, _| {
            if matches!(event, RepoEvent::Refreshed) {
                refreshed.set(refreshed.get() + 1);
            }
        })
    });
    all.changed("b.dat", Side::Unstaged);
    all.has("Stage this hunk");
    write(&path, ".git/hold", "");
    write(&path, "b.dat", "held\n");
    all.refresh();
    all.until("Git has read it", |_| count() == 1);
    for text in ["third\n", "fourth\n", "last\n"] {
        write(&path, "b.dat", text);
        let before = refreshed.get();
        all.refresh();
        all.until("the refresh", |_| refreshed.get() > before);
    }
    assert_eq!(count(), 1, "what is being read goes on");
    std::fs::remove_file(format!("{path}/.git/hold")).unwrap();
    all.focus("b.dat");
    let mut text = String::new();
    all.until("the last text", |ui| {
        ui.press("ctrl-a");
        ui.press("ctrl-c");
        text = ui.cx.read_from_clipboard().and_then(|item| item.text()).unwrap();
        text.contains("+last")
    });
    assert!(!text.contains("held"), "{text}");
}

#[gpui_kit::test]
fn only_blame_is_explained(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let oid = commit(&path, "b.txt", "one\n", "Lines");
    let mut all = open(&place, &path, cx);
    all.commit(&oid, "b.txt");
    all.has("Blame");
    for (label, is_explained) in [("Diff", false), ("File", false), ("Blame", true)] {
        let at = all.ui.find(label).bounds().center();
        all.ui.move_to(at);
        all.ui.wait(600);
        assert_eq!(all.ui.tooltips().len(), usize::from(is_explained), "{label}");
    }
}

#[gpui_kit::test]
fn a_refresh_reads_the_hunks_and_keeps_the_place(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    changed_often(&path, 40);
    let mut all = open(&place, &path, cx);
    all.is_not_watched();
    all.changed("b.txt", Side::Unstaged);
    all.focus("b.txt");
    all.wheel(12., Modifiers::default());
    let tops = |all: &mut Opened| -> Vec<_> {
        all.all("Stage this hunk").iter().map(|button| button.bounds().top()).collect()
    };
    let before = tops(&mut all);
    assert!(before[0] < px(0.), "it is scrolled: {before:?}");
    let text = all.copied(&["ctrl-a"]);
    assert!(text.contains("+new 395\n"));

    // Something else changed: what is selected stays.
    write(&path, "a.txt", "other\n");
    all.refresh();
    let repo = all.repo.clone();
    all.until("the other file", |ui| {
        let count = |repo: &RepoState| repo.data().status.as_ref().map_or(0, |status| status.entries.len());
        repo.read_with(ui.cx, |repo, _| count(repo)) == 2
    });
    wait(all.ui.cx, 400);
    all.ui.cx.write_to_clipboard(ClipboardItem::new_string("nothing".into()));
    assert_eq!(all.copied(&[]), text, "it is still selected");

    // This file changed, further below.
    let file = std::fs::read_to_string(format!("{path}/b.txt")).unwrap();
    write(&path, "b.txt", &file.replace("new 395\n", "newer 395\n"));
    all.refresh();
    let mut text = String::new();
    all.until("the new text", |ui| {
        ui.press("ctrl-a");
        ui.press("ctrl-c");
        text = ui.cx.read_from_clipboard().and_then(|item| item.text()).unwrap();
        text.contains("+newer 395")
    });
    assert_eq!(tops(&mut all), before, "at the same place");
}

#[gpui_kit::test]
fn staging_with_the_keyboard_goes_on_with_the_next_hunk(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    changed_often(&path, 12);
    let mut all = open(&place, &path, cx);
    all.changed("b.txt", Side::Unstaged);
    all.focus("b.txt");
    let staged = || git(&path, &["diff", "--cached"]).matches("\n+new ").count();
    // To the third, then each one that takes its place.
    for _ in 0..3 {
        all.ui.press("tab");
        all.ui.with(|_, _| ());
    }
    for count in 1..=3 {
        all.ui.press("enter");
        all.until("it is staged and the next has the focus", |ui| {
            staged() == count && Opened::focused(ui) == "Stage this hunk"
        });
    }
    let text = git(&path, &["diff", "--cached"]);
    assert!(["+new 25", "+new 35", "+new 45"].iter().all(|line| text.contains(line)), "{text}");
    all.ui.press("tab");
    all.ui.with(|_, _| ());
    all.ui.press("enter");
    all.until("the one after it", |_| git(&path, &["diff", "--cached"]).contains("+new 65"));
    // The last one has none after it: then it is the one before.
    let count = git(&path, &["diff"]).matches("\n+new ").count();
    all.until("the next one", |ui| Opened::focused(ui) == "Stage this hunk");
    for _ in 0..count {
        all.ui.press("tab");
        all.ui.with(|_, _| ());
        if Opened::focused(&mut all.ui) != "Stage this hunk" {
            all.ui.press("shift-tab");
            all.ui.with(|_, _| ());
            break;
        }
    }
    all.ui.press("enter");
    all.until("the last one", |ui| {
        git(&path, &["diff", "--cached"]).contains("+new 115") && Opened::focused(ui) == "Stage this hunk"
    });

    // After the mouse the keys go to the text.
    let code = all.code();
    let seen = all.all("Stage this hunk").into_iter().map(|button| button.bounds().center());
    let button = seen.into_iter().find(|at| code.contains(at)).unwrap();
    all.ui.click_at(button);
    assert!(all.is_code_focused("b.txt"));
    all.until("it is staged", |_| staged() == 6);
    wait(all.ui.cx, 200);
    assert!(all.is_code_focused("b.txt"));
}

#[gpui_kit::test]
fn the_choice_of_two_sides_is_remembered_and_needs_room(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let old = lines(1..=20, "\n");
    commit(&path, "b.txt", &old, "Lines");
    let new = old.replace("line 10\n", "ten\n");
    let oid = commit(&path, "b.txt", &new, "Change");
    let mut all = open(&place, &path, cx);
    all.commit(&oid, "b.txt");
    all.focus("b.txt");
    all.ui.click("Inline");
    all.stage.update(all.ui.cx, |stage, _| stage.code = None);
    all.is_shown();
    all.focus("b.txt");
    assert!(all.ui.has("Side by side"));
    let left = |all: &mut Opened| {
        let code = all.code();
        all.ui.click_at(point(code.left() + px(150.), code.bottom() - px(30.)));
        all.copied(&["ctrl-a"])
    };
    assert_eq!(left(&mut all), old, "the old file is on the left");
    for (width, text) in [(599., &new), (600., &old)] {
        all.stage.update(all.ui.cx, |stage, cx| {
            stage.width = px(width);
            cx.notify();
        });
        all.ui.with(|_, _| ());
        assert_eq!(&left(&mut all), text, "{width}");
    }
}

#[gpui_kit::test]
fn the_line_between_the_sides_is_moved(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    commit(&path, "b.txt", "one\n", "Lines");
    let oid = commit(&path, "b.txt", "two\n", "Change");
    let mut all = open(&place, &path, cx);
    all.commit(&oid, "b.txt");
    all.focus("b.txt");
    all.ui.click("Inline");
    let line = "Resize the two sides";
    let at = |all: &mut Opened| f32::from(all.ui.find(line).bounds().center().x);
    assert_eq!(at(&mut all), 500.);
    let (from, to) = (all.ui.find(line).bounds().center(), point(px(300.), px(300.)));
    all.ui.with(|window, cx| window.pointer_move(from, None, cx));
    all.ui.with(|window, cx| window.pointer_down(from, MouseButton::Left, cx));
    all.ui.with(|window, cx| window.pointer_move(to, Some(MouseButton::Left), cx));
    all.ui.with(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
    assert_eq!(at(&mut all), 300.);
    let there = all.ui.find(line).bounds().center();
    all.click_times(there, 2);
    assert_eq!(at(&mut all), 500., "pressing it twice puts it back");
    let code = all.code();
    all.ui.click_at(point(code.left() + px(100.), code.bottom() - px(30.)));
    all.tab_to(line);
    all.ui.press("left");
    assert_eq!(at(&mut all), 480.);
    all.ui.press("shift-right");
    assert_eq!(at(&mut all), 560.);
}

#[gpui_kit::test]
fn what_is_not_seen_in_the_lines_is_said_above_them(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    commit(&path, "b.txt", "one\ntwo\n", "Lines");
    let ends = commit(&path, "b.txt", "one\r\ntwo\r\n", "Ends");
    let many =
        |word: &str| (0..30_000).map(|n| format!("{word} {}\n", n * 7919 % 30_011)).collect::<String>();
    commit(&path, "c.txt", &many("some"), "Many");
    let all_new = commit(&path, "c.txt", &many("other"), "All of them");
    let mut all = open(&place, &path, cx);
    all.commit(&ends, "b.txt");
    all.has("Only the line ends differ.");
    all.ui.click("File");
    all.focus("b.txt");
    assert!(!all.ui.has("Only the line ends differ."));
    all.commit(&all_new, "c.txt");
    all.has("This comparison took too long, so it is less exact than usual.");
}

#[gpui_kit::test]
fn a_commit_that_is_not_read_is_said(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let first = commit(&path, "b.txt", "one\ntwo\n", "Lines");
    let oid = commit(&path, "b.txt", "one\nTWO\n", "Change");
    let mut all = open(&place, &path, cx);
    // As if the history were longer than what is read of it.
    let hide = |all: &mut Opened, name: &str| {
        all.repo.update(all.ui.cx, |repo, cx| {
            repo.read_at_most(1);
            repo.set_hidden(&[name], true, cx);
        });
    };
    hide(&mut all, "refs/heads/none");
    let repo = all.repo.clone();
    until(all.ui.cx, "only the newest commit is there", |cx| {
        repo.read_with(cx, |repo, _| repo.data().history.as_ref().unwrap().len() == 1)
    });
    all.commit(&oid, "b.txt");
    all.has("Blame");
    all.ui.click("Blame");
    let name = format!("{} Lines", &first[..7]);
    all.has(&name);
    all.ui.click(&name);
    all.has("That commit is further back than the graph has loaded.");
    let commit = all.repo.read_with(all.ui.cx, |repo, _| repo.view().commit().map(str::to_owned));
    assert_eq!(commit, Some(oid));
}

#[gpui_kit::test]
fn keys_in_the_text_go_to_matches_and_changes(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let old = lines(1..=60, "\n");
    commit(&path, "b.txt", &old, "Lines");
    let new = [20, 30, 40]
        .iter()
        .fold(old.clone(), |text, n| text.replace(&format!("line {n}\n"), &format!("line {n} a\n")));
    let oid = commit(&path, "b.txt", &new, "Change");
    let mut all = open(&place, &path, cx);
    all.commit(&oid, "b.txt");
    all.focus("b.txt");
    all.ui.press("ctrl-home");
    all.ui.press("ctrl-f");
    all.ui.write("ne 5");
    all.has("1 of 11");
    all.ui.press("escape");
    let line = |all: &mut Opened, key: &str| {
        all.ui.press(key);
        all.ui.press("home");
        all.copied(&["shift-end"])
    };
    assert_eq!(line(&mut all, "f3"), "line 50");
    assert_eq!(line(&mut all, "f3"), "line 50", "Home put the caret before it");
    all.ui.press("end");
    assert_eq!(line(&mut all, "f3"), "line 51");
    assert_eq!(line(&mut all, "shift-f3"), "line 50");

    all.ui.press("ctrl-home");
    assert_eq!(line(&mut all, "f7"), "line 20", "the removed line comes first");
    assert_eq!(line(&mut all, "f7"), "line 30");
    assert_eq!(line(&mut all, "f7"), "line 40");
    assert_eq!(line(&mut all, "shift-f7"), "line 30");
    assert_eq!(line(&mut all, "shift-f7"), "line 20");
    assert_eq!(line(&mut all, "shift-f7"), "line 40", "before the first comes the last");
}

#[gpui_kit::test]
fn the_wheel_scrolls_as_on_the_web(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let long = format!("{}\n", "x".repeat(500));
    let oid = commit(&path, "b.txt", &(lines(1..=300, "\n") + &long), "Lines");
    let mut all = open(&place, &path, cx);
    all.commit(&oid, "b.txt");
    all.has("File");
    all.ui.click("File");
    all.focus("b.txt");
    let line = |all: &mut Opened| {
        // The second row as it stands now.
        let at = all.at(80., 1., 0.);
        all.ui.click_at(at);
        let text = all.copied(&["home", "shift-end"]);
        text.trim_start_matches("line ").parse::<u32>().unwrap()
    };
    let (none, alt) = (Modifiers::default(), Modifiers { alt: true, ..Default::default() });
    let shift = Modifiers { shift: true, ..Default::default() };
    assert_eq!(line(&mut all), 2);
    all.wheel(8., none);
    assert_eq!(line(&mut all), 2 + 25, "50 pixels a notch");
    all.wheel(8., alt);
    assert_eq!(line(&mut all), 27 + 125, "five times as fast");
    all.wheel(-8., alt);
    all.wheel(-8., none);
    assert_eq!(line(&mut all), 2);
    // Sideways: the same place has a later character.
    all.wheel(100., alt);
    all.wheel(4., shift);
    let code = all.code();
    all.ui.click_at(point(code.left() + px(70.), code.bottom() - px(26.)));
    let before = all.copied(&["shift-home"]).len();
    assert!((28..=32).contains(&before), "200 pixels are 30 characters: {before}");
}

#[gpui_kit::test]
fn clicks_select_words_and_lines_and_the_text_comes_to_the_mouse(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let oid = commit(&path, "b.txt", &lines(1..=300, " of them\n"), "Lines");
    let mut all = open(&place, &path, cx);
    all.commit(&oid, "b.txt");
    all.has("File");
    all.ui.click("File");
    all.focus("b.txt");
    let word = all.at(59., 2., 8.6);
    all.click_times(word, 2);
    assert_eq!(all.copied(&[]), "of");
    all.click_times(word, 3);
    assert_eq!(all.copied(&[]), "line 3 of them\n");

    let below = all.code().bottom() + px(8.);
    all.ui.with(|window, cx| window.pointer_down(word, MouseButton::Left, cx));
    all.ui.with(|window, cx| window.pointer_move(point(word.x, below), Some(MouseButton::Left), cx));
    for _ in 0..120 {
        all.ui.with(|_, _| ());
    }
    all.ui.with(|window, cx| window.pointer_up(point(word.x, below), MouseButton::Left, cx));
    let count = all.copied(&[]).lines().count();
    assert!(count > 50, "more than what was seen is selected: {count}");
}

#[gpui_kit::test]
fn the_keyboard_and_screen_readers_have_the_edges_of_a_bar(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    let old = lines(1..=200, "\n");
    commit(&path, "b.txt", &old, "Lines");
    let oid = commit(&path, "b.txt", &old.replace("line 100\n", "hundred\n"), "Change");
    let mut all = open(&place, &path, cx);
    all.commit(&oid, "b.txt");
    all.focus("b.txt");
    assert!(all.ui.has("Show 20 more lines at the top") && all.ui.has("Show 20 more lines at the bottom"));
    assert!(all.ui.has("96 hidden lines"), "the words have a name too");
    all.tab_to("Show these lines: 96 hidden lines");
    all.ui.press("up");
    assert_eq!(Opened::focused(&mut all.ui), "Show these lines: 76 hidden lines");
    all.ui.press("down");
    assert_eq!(Opened::focused(&mut all.ui), "Show these lines: 56 hidden lines");
    for _ in 0..3 {
        all.ui.press("down");
    }
    assert!(all.is_code_focused("b.txt"), "nothing is hidden any more: {:?}", all.names());
    all.ui.press("ctrl-home");
    assert_eq!(all.copied(&["shift-end"]), "line 1");
}

#[gpui_kit::test]
fn messages_and_the_path_can_be_copied(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    // A repository within this one is all one entry, without any lines.
    std::fs::create_dir(format!("{path}/inner")).unwrap();
    git(&format!("{path}/inner"), &["init", "-q"]);
    let mut all = open(&place, &path, cx);
    all.changed("inner/", Side::Unstaged);
    all.focus("inner/");
    let text = "Untracked directory — stage the entire directory.";
    assert_eq!(all.copied(&["ctrl-a"]).trim(), text);
    // One word of it.
    let code = all.code();
    all.click_times(point(code.left() + px(16. + 6.6 * 4.), code.top() + px(18.)), 2);
    assert_eq!(all.copied(&[]), "Untracked");

    let name = all.ui.elements().into_iter().filter(|element| element.label() == Some("inner/"));
    let name = name.min_by_key(|element| f32::from(element.bounds().top()) as i32).unwrap().bounds();
    all.ui.with(|window, cx| window.pointer_down(name.center(), MouseButton::Right, cx));
    all.has("Copy path");
    all.ui.click("Copy path");
    let text = all.ui.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(text.as_deref(), Some("inner/"));
}

#[gpui_kit::test]
fn boxes_above_the_text_close(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("one");
    commit(&path, "b.txt", "one\ntwo\n", "Lines");
    let oid = commit(&path, "b.txt", "one\nTWO\n", "Change");
    write(&path, "a.txt", "one\nmore\n");
    let mut all = open(&place, &path, cx);
    all.commit(&oid, "b.txt");
    all.focus("b.txt");
    all.ui.press("ctrl-g");
    assert!(all.ui.has("Go to line…"));
    all.commit(&oid, "a.txt");
    all.focus("a.txt");
    assert!(!all.ui.has("Go to line…"), "it belongs to one file");
    all.ui.press("ctrl-f");
    all.ui.write("one");
    all.repo.update(all.ui.cx, |repo, cx| repo.select(None, cx));
    all.changed("a.txt", Side::Unstaged);
    all.has("? of 1");
    all.focus("a.txt");
    assert!(all.ui.has("Find"), "the search stays for the next file");
    all.ui.press("escape");
    assert!(!all.ui.has("Find"));
}
