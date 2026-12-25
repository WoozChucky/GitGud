//! The views with each other, in the whole window: what goes from one into
//! another, and which of them a key is for.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::place::{commit, git, many_commits, until, write, Place};
use common::whole::{is_read, shows, start};
use common::Ui;
use gitgud_native::app::{AppModel, DraggedRef, Grip, RepoState};
use gitgud_native::code::CodeView;
use gitgud_native::graph::{Frame, GraphView, Row};
use gitgud_native::shell::Shell;
use gitgud_native::sidebar::SidebarView;
use gitgud_native::texts;
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    point, px, App, Entity, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PlatformInput, Point, Role, TestAppContext, WeakEntity,
};
use gud_ui_core::changes::{OpenFile, Side};
use gud_ui_core::repo::Scope;

/// The search of the history, that of a file, and the one of the sidebar.
const FIND: &str = "Message, author, branch or SHA";
const FIND_IN_FILE: &str = "Find";
const FILTER: &str = "Filter branches, tags, stashes…";
const SUMMARY: &str = "Commit summary";

/// The window with one repository, and its history to look into.
struct Whole<'a> {
    ui: Ui<'a>,

    repo: Entity<RepoState>,
    graphs: Rc<RefCell<Vec<WeakEntity<GraphView>>>>,
}

impl<'a> Whole<'a> {
    fn open(place: &Place, open: &[&str], cx: &'a mut TestAppContext) -> Self {
        let graphs = Rc::<RefCell<Vec<_>>>::default();
        let made = graphs.clone();
        cx.update(|cx| {
            cx.observe_new::<GraphView>(move |_, _, cx| made.borrow_mut().push(cx.weak_entity())).detach();
        });
        let (mut ui, model) = start(place, open, cx);
        let repo = model.read_with(ui.cx, |model, _| model.active().cloned().unwrap());
        until(ui.cx, "all is read", |cx| {
            repo.read_with(cx, |repo, _| repo.data().graph.is_some() && repo.data().branches.is_some())
        });
        ui.with(|_, _| ());
        Self { ui, repo, graphs }
    }

    fn frame(&mut self) -> Rc<Frame> {
        self.ui.with(|_, _| ());
        let graphs = self.graphs.borrow();
        let graph = graphs.iter().filter_map(WeakEntity::upgrade).next_back().expect("no history");
        graph.read_with(self.ui.cx, |graph, _| graph.frame())
    }

    /// The middle of a label in the history.
    fn label(&mut self, name: &str) -> Point<Pixels> {
        let frame = self.frame();
        let mut found = frame.rows.iter().flat_map(|(row, _)| {
            frame.chips(*row).iter().map(|chip| (chip.name.to_string(), frame.chip_bounds(*row, chip)))
        });
        found.find(|(other, _)| other == name).unwrap_or_else(|| panic!("no label {name}")).1.center()
    }

    /// The message of a commit.
    fn commit(&mut self, subject: &str) -> Point<Pixels> {
        let frame = self.frame();
        let mut rows = frame.rows.iter();
        let row = rows.find(|(_, text)| text.subject.text.as_ref() == subject);
        let bounds = frame.row_bounds(row.unwrap_or_else(|| panic!("no commit {subject}")).0);
        point(bounds.right() - px(100.), bounds.center().y)
    }

    /// The middle of a line of the sidebar.
    fn line(&mut self, id: &str) -> Point<Pixels> {
        let id = id.to_owned();
        self.ui.with(|window, _| window.within("sidebar-sections").find(id)).bounds().center()
    }

    fn selected(&mut self) -> Option<String> {
        self.repo.read_with(self.ui.cx, |repo, _| repo.view().commit().map(str::to_owned))
    }
}

fn take(ui: &mut Ui, from: Point<Pixels>, to: Point<Pixels>) {
    ui.move_to(from);
    ui.with(|window, cx| window.pointer_down(from, MouseButton::Left, cx));
    for part in [0.5, 1.] {
        let at = from + (to - from) * part;
        ui.with(|window, cx| window.pointer_move(at, Some(MouseButton::Left), cx));
    }
}

fn let_go(ui: &mut Ui, at: Point<Pixels>) {
    ui.with(|window, cx| window.pointer_up(at, MouseButton::Left, cx));
}

fn dragged(ui: &mut Ui) -> Option<Grip> {
    ui.with(|_, cx| DraggedRef::current(cx).map(|dragged| dragged.grip().clone()))
}

/// `main` with a commit more than `topic`, which has one of its own.
fn two_branches(place: &Place) -> String {
    two_branches_in(place, "shop")
}

fn two_branches_in(place: &Place, name: &str) -> String {
    let path = place.repo(name);
    git(&path, &["switch", "-q", "-c", "topic"]);
    commit(&path, "b.txt", "b\n", "Of the topic");
    git(&path, &["switch", "-q", "main"]);
    commit(&path, "a.txt", "2\n", "Of main");
    path
}

#[gpui_kit::test]
fn a_branch_goes_from_the_sidebar_into_the_graph_and_back(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = two_branches(&place);
    let mut whole = Whole::open(&place, &[&path], cx);
    let (main, topic) = (whole.line("branch:main"), whole.line("branch:topic"));
    let (main_label, topic_label) = (whole.label("main"), whole.label("topic"));
    let bare = whole.commit("First");
    let marked = |whole: &mut Whole| whole.frame().drop_row;

    // Onto a label, and onto a commit without one.
    take(&mut whole.ui, topic, main_label);
    assert_eq!(dragged(&mut whole.ui), Some(Grip::Branch("topic".into())));
    assert!(marked(&mut whole).is_some());
    let_go(&mut whole.ui, main_label);
    assert_eq!(dragged(&mut whole.ui), None);
    assert_eq!(marked(&mut whole), None);
    assert!(whole.ui.has("Merge topic into main"));
    whole.ui.press("escape");
    take(&mut whole.ui, main, bare);
    assert!(marked(&mut whole).is_some());
    let_go(&mut whole.ui, bare);
    assert!(whole.ui.is_open(), "what is checked out can move there");
    whole.ui.press("escape");
    take(&mut whole.ui, topic, bare);
    assert_eq!(marked(&mut whole), None, "and nothing else can");
    let_go(&mut whole.ui, bare);
    assert!(!whole.ui.is_open());

    // And the other way.
    take(&mut whole.ui, topic_label, main);
    assert_eq!(dragged(&mut whole.ui), Some(Grip::Branch("topic".into())));
    let_go(&mut whole.ui, main);
    assert!(whole.ui.has("Merge topic into main"));
    whole.ui.press("escape");
    take(&mut whole.ui, topic_label, topic);
    let_go(&mut whole.ui, topic);
    assert!(!whole.ui.is_open(), "it is the same branch");
    assert_eq!(whole.selected(), None, "none of that was a click");
}

#[gpui_kit::test]
fn escape_ends_dragging_and_nothing_else(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = two_branches(&place);
    let mut whole = Whole::open(&place, &[&path], cx);
    let (main, topic) = (whole.line("branch:main"), whole.line("branch:topic"));
    let label = whole.label("main");
    for (from, to) in [(topic, main), (topic, label), (label, topic)] {
        take(&mut whole.ui, from, to);
        assert!(dragged(&mut whole.ui).is_some(), "from {from:?} to {to:?}, label {label:?}");
        whole.ui.press("escape");
        assert_eq!(dragged(&mut whole.ui), None);
        let_go(&mut whole.ui, to);
        assert!(!whole.ui.is_open());
        assert_eq!(whole.selected(), None);
    }
    // It is not for what else would hear it, such as the search.
    whole.ui.press("ctrl-f");
    take(&mut whole.ui, topic, main);
    whole.ui.press("escape");
    assert_eq!(dragged(&mut whole.ui), None);
    let_go(&mut whole.ui, main);
    assert!(whole.ui.has(FIND));
    // The next press is a press again, also when the hand shakes a little.
    let near = topic + point(px(3.), px(1.));
    take(&mut whole.ui, topic, near);
    assert_eq!(dragged(&mut whole.ui), None);
    let_go(&mut whole.ui, near);
    assert_eq!(whole.selected(), Some(git(&path, &["rev-parse", "topic"])));

    // The button was let go outside of the window.
    take(&mut whole.ui, topic, label);
    whole.ui.move_to(label);
    assert_eq!(dragged(&mut whole.ui), None);
}

fn is_in_terminal(ui: &mut Ui) -> bool {
    let elements = ui.elements();
    let mut terminals = elements.iter().filter(|element| element.role() == Some(Role::Terminal));
    terminals.any(|element| element.try_focused() == Ok(Some(true)))
}

/// Which of the searches is open, by what has the keyboard then.
#[gpui_kit::test]
fn a_search_is_for_what_is_in_front(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = two_branches(&place);
    write(&path, "a.txt", "changed\n");
    let mut whole = Whole::open(&place, &[&path], cx);
    let head = git(&path, &["rev-parse", "main"]);
    let topic = whole.line("branch:topic");
    let repo = whole.repo.clone();
    let looks = |ui: &mut Ui| [FIND, FIND_IN_FILE].map(|name| ui.has(name));
    let filters = |ui: &mut Ui| {
        ui.press("ctrl-alt-f");
        assert_eq!(ui.focused(), [FILTER]);
    };

    // The history, from wherever the keyboard is.
    let ui = &mut whole.ui;
    for from in [SUMMARY, FILTER] {
        ui.click(from);
        ui.press("ctrl-f");
        assert_eq!((ui.focused(), looks(ui)), (vec![FIND.to_owned()], [true, false]), "{from}");
        filters(ui);
        ui.click(FIND);
        ui.press("escape");
        assert_eq!(ui.focused(), ["Commits"]);
    }
    ui.click_at(topic);
    ui.press("ctrl-f");
    assert_eq!(ui.focused(), [FIND], "from a line of the sidebar");
    ui.press("escape");

    // A file that covers it: one of a commit, and a changed one.
    ui.with(|_, cx| repo.update(cx, |repo, cx| repo.select(Some(head), cx)));
    shows(ui, "the files of the commit", |ui| ui.has("M a.txt"));
    for of in ["a commit", "the folder"] {
        ui.click("M a.txt");
        shows(ui, "the file", |ui| ui.has("Back to the graph"));
        filters(ui);
        ui.press("ctrl-f");
        // At once, or when the file is there.
        shows(ui, "the search of the file", |ui| {
            ui.focused().last().is_some_and(|name| name == FIND_IN_FILE)
        });
        assert_eq!(looks(ui), [false, true], "of {of}");
        ui.press("escape");
        assert_eq!(looks(ui), [false, false]);
        assert!(ui.has("Back to the graph"), "Escape was only for the search");
        assert!(!ui.focused().is_empty(), "the keyboard is in the file");
        ui.with(|_, cx| repo.update(cx, |repo, cx| repo.select(None, cx)));
        shows(ui, "the changes", |ui| ui.has(SUMMARY));
    }

    // In the terminal Ctrl+F is for the shell.
    ui.with(|_, cx| repo.update(cx, |repo, cx| repo.open_changed_file(None, cx)));
    ui.press("ctrl-`");
    shows(ui, "the terminal", is_in_terminal);
    ui.press("ctrl-f");
    assert_eq!(looks(ui), [false, false]);
    assert!(is_in_terminal(ui));
    filters(ui);
    ui.press("ctrl-f");
    assert_eq!(ui.focused(), [FIND], "outside of it, it is that of the history again");
}

/// After something was done from outside.
fn refresh(whole: &mut Whole) {
    let done = whole.repo.update(whole.ui.cx, |repo, cx| repo.refresh(Scope::All, cx));
    whole.ui.cx.foreground_executor().spawn(done).detach();
}

fn press_right(ui: &mut Ui, at: Point<Pixels>) {
    ui.move_to(at);
    ui.with(|window, cx| window.pointer_down(at, MouseButton::Right, cx));
    ui.with(|window, cx| window.pointer_up(at, MouseButton::Right, cx));
}

fn press_twice(ui: &mut Ui, at: Point<Pixels>) {
    ui.move_to(at);
    ui.with(|window, cx| {
        for click_count in [1, 2] {
            let (button, modifiers, position) = (MouseButton::Left, Modifiers::default(), at);
            let down = MouseDownEvent { button, position, modifiers, click_count, first_mouse: false };
            window.dispatch_event(PlatformInput::MouseDown(down), cx);
            let up = MouseUpEvent { button, position, modifiers, click_count };
            window.dispatch_event(PlatformInput::MouseUp(up), cx);
        }
    });
}

impl Whole<'_> {
    /// Waits for what was started, and until the lists show it.
    fn quiet(&mut self, what: &str, done: impl Fn(&RepoState) -> bool) {
        let repo = self.repo.clone();
        until(self.ui.cx, what, |cx| {
            repo.read_with(cx, |repo, _| !repo.is_committing() && !repo.operations().is_any() && done(repo))
        });
        self.ui.with(|_, _| ());
    }

    /// Waits until a branch is checked out.
    fn is_on(&mut self, branch: &str) {
        self.quiet(branch, |repo| repo.facts().current == Some(branch));
    }

    /// Where the keyboard is, innermost.
    fn has_keyboard(&mut self, name: &str, when: &str) {
        assert_eq!(self.ui.focused().last().map(String::as_str), Some(name), "{when}");
    }
}

/// With the keyboard where possible, and it is never lost on the way.
#[gpui_kit::test]
fn files_commits_and_blame_with_the_keyboard(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = two_branches(&place);
    for name in ["c.txt", "d.txt", "e.txt"] {
        write(&path, name, "new\n");
    }
    write(&path, "a.txt", "3\n");
    let mut whole = Whole::open(&place, &[&path], cx);
    let last = || git(&path, &["log", "-1", "--format=%s"]);

    whole.ui.click("M a.txt");
    whole.ui.press("space");
    whole.quiet("it is staged", |_| true);
    whole.has_keyboard("Changes", "after staging");
    whole.ui.press("down");
    whole.ui.press("space");
    whole.quiet("it is staged too", |_| true);
    whole.ui.click(SUMMARY);
    whole.ui.write("Third");
    whole.ui.press("ctrl-enter");
    until(whole.ui.cx, "it is committed", |_| last() == "Third");
    whole.quiet("it is seen", |_| true);
    whole.has_keyboard(SUMMARY, "after a commit");
    assert_eq!(git(&path, &["show", "--name-only", "--format=", "HEAD"]).lines().count(), 2);

    whole.ui.click("Amend last commit");
    let drafted = path.clone();
    until(whole.ui.cx, "the message is there", |cx| {
        cx.update(|cx| !gitgud_native::app::drafts(cx).read(cx).get(&drafted).summary.is_empty())
    });
    whole.ui.click(SUMMARY);
    whole.ui.press("ctrl-a");
    whole.ui.write("Better");
    whole.ui.press("ctrl-enter");
    whole.ui.press("enter");
    until(whole.ui.cx, "it is amended", |_| last() == "Better");
    whole.quiet("it is seen", |_| true);
    whole.has_keyboard(SUMMARY, "after amending");
    let better = git(&path, &["rev-parse", "HEAD"]);
    whole.quiet("it is in the history", |repo| repo.has_commit(&better));

    // It went when its last change was committed. This one covers the history.
    assert!(!whole.ui.has("Back to the graph"));
    whole.ui.click("+ e.txt");
    whole.ui.click("Back to the graph");
    whole.has_keyboard("Commits", "after closing a file");
    let at = whole.commit("Better");
    whole.ui.click_at(at);
    assert_eq!(whole.selected().as_ref(), Some(&better));
    whole.ui.press("down");
    assert_eq!(whole.selected(), Some(git(&path, &["rev-parse", "HEAD~1"])));
    whole.ui.press("up");
    shows(&mut whole.ui, "its files", |ui| ui.has("M a.txt"));
    whole.ui.click("M a.txt");
    shows(&mut whole.ui, "the file", |ui| ui.has("Blame"));
    whole.ui.click("Blame");
    let line = format!("{} Better", &better[..7]);
    shows(&mut whole.ui, "who wrote it", |ui| ui.has(&line));
    whole.ui.click(&line);
    assert!(!whole.ui.has("Blame"), "the history is there again");
    whole.has_keyboard("Commits", "after going to the commit of a line");
    whole.ui.press("down");
    assert_ne!(whole.selected(), Some(better));
    whole.ui.click("Back to changes");
    assert_eq!(whole.selected(), None);
    whole.has_keyboard("Commits", "after going back to the changes");
}

#[gpui_kit::test]
fn branches_stashes_and_a_merge(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = two_branches(&place);
    let bare = place.path("bare.git");
    git(&path, &["clone", "-q", "--bare", ".", &bare]);
    git(&path, &["remote", "add", "origin", &bare]);
    git(&path, &["fetch", "-q"]);
    git(&path, &["branch", "-q", "-u", "origin/main", "main"]);
    let mut whole = Whole::open(&place, &[&path], cx);
    let at = whole.line("branch:topic");
    press_twice(&mut whole.ui, at);
    whole.is_on("topic");
    whole.has_keyboard("Repository", "after a checkout in the sidebar");
    let at = whole.label("main");
    press_twice(&mut whole.ui, at);
    whole.is_on("main");
    whole.has_keyboard("Commits", "after a checkout in the history");

    whole.ui.click("Create branch");
    whole.ui.write("new one");
    whole.ui.press("enter");
    whole.is_on("new-one");
    let at = whole.line("branch:new-one");
    press_right(&mut whole.ui, at);
    whole.ui.click("Rename…");
    whole.ui.press("ctrl-a");
    whole.ui.write("other");
    whole.ui.press("enter");
    whole.is_on("other");
    let at = whole.line("branch:main");
    press_twice(&mut whole.ui, at);
    whole.is_on("main");
    let at = whole.line("branch:other");
    press_right(&mut whole.ui, at);
    whole.ui.click("Delete…");
    whole.ui.press("enter");
    let has_other = |repo: &RepoState| {
        let branches = repo.data().branches.as_ref().unwrap();
        branches.iter().any(|branch| branch.name == "other")
    };
    whole.quiet("it is deleted", |repo| !has_other(repo));
    whole.has_keyboard("Repository", "after the line under it has gone");

    let changes = |repo: &RepoState| repo.data().status.as_ref().map(|status| status.entries.len());
    let stashes = |repo: &RepoState| repo.data().stashes.as_ref().map(|stashes| stashes.len());
    let ahead = |repo: &RepoState| repo.data().status.as_ref().map(|status| status.ahead);
    write(&path, "a.txt", "mine\n");
    refresh(&mut whole);
    whole.quiet("the change is seen", |repo| changes(repo) == Some(1));
    whole.ui.click("Stash");
    whole.ui.press("enter");
    whole.quiet("it is stashed", |repo| stashes(repo) == Some(1) && changes(repo) == Some(0));
    whole.ui.click("Pop");
    whole.quiet("it is back", |repo| stashes(repo) == Some(0) && changes(repo) == Some(1));

    git(&path, &["commit", "-qam", "Mine"]);
    refresh(&mut whole);
    whole.quiet("there is something to push", |repo| ahead(repo) == Some(1));
    whole.ui.click("Push");
    whole.quiet("it is pushed", |repo| ahead(repo) == Some(0));
    assert_eq!(git(&bare, &["log", "-1", "--format=%s", "main"]), "Mine");
    whole.ui.click("Fetch");
    whole.quiet("it is fetched", |_| true);

    git(&path, &["switch", "-q", "topic"]);
    let theirs = commit(&path, "a.txt", "theirs\n", "Theirs");
    git(&path, &["switch", "-q", "main"]);
    refresh(&mut whole);
    whole.quiet("both are seen", |repo| repo.has_commit(&theirs) && repo.facts().current == Some("main"));
    let (from, to) = (whole.line("branch:topic"), whole.line("branch:main"));
    take(&mut whole.ui, from, to);
    let_go(&mut whole.ui, to);
    whole.ui.click("Merge topic into main");
    whole.quiet("it stops", |repo| repo.data().conflicts.len() == 1);
    whole.ui.click("Theirs");
    whole.quiet("it is solved", |repo| repo.data().conflicts.is_empty());
    whole.ui.click("Back to changes"); // a press on a branch shows its commit
    whole.ui.click(SUMMARY);
    whole.ui.write("Merged");
    whole.ui.press("ctrl-enter");
    let merges = || git(&path, &["rev-list", "--count", "--merges", "HEAD"]);
    until(whole.ui.cx, "it is merged", |_| merges() == "1");
    whole.quiet("it is seen", |_| true);
    whole.has_keyboard(SUMMARY, "after a merge");
    assert_eq!(git(&path, &["show", "HEAD:a.txt"]), "theirs");
}

/// What is half done in a tab waits there, also until the next start.
#[gpui_kit::test]
fn tabs_keep_what_is_half_done(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (one, two) = (two_branches(&place), place.repo("two"));
    write(&one, "a.txt", "changed\n");
    write(&two, "z.txt", "new\n");
    let (mut ui, model) = start(&place, &[&one, &two], cx);
    ui.click("shop");
    is_read(&mut ui, &model);
    ui.click("M a.txt");
    shows(&mut ui, "the file", |ui| ui.has("Back to the graph"));
    ui.click(SUMMARY);
    ui.write("Half a mess");
    // Everything is read again while the tabs change, more than once.
    for _ in 0..3 {
        ui.with(|_, cx| model.update(cx, |model, cx| model.refresh_active(cx)));
        ui.press("ctrl-tab");
        assert!(ui.has("+ z.txt") || !ui.has("M a.txt"), "nothing of the other repository");
        assert!(!ui.has("Back to the graph"));
        ui.with(|_, cx| model.update(cx, |model, cx| model.refresh_active(cx)));
        ui.press("ctrl-tab");
        assert!(ui.has("Back to the graph") && ui.has("M a.txt"));
    }
    ui.click(SUMMARY);
    ui.write("age");
    ui.press("ctrl-tab");
    is_read(&mut ui, &model);
    assert!(ui.has("+ z.txt") && !ui.has("M a.txt"));
    ui.click(SUMMARY);
    ui.write("Of two");
    ui.press("ctrl-tab");
    let texts = |ui: &mut Ui| {
        ui.with(|_, cx| {
            let drafts = gitgud_native::app::drafts(cx).read(cx);
            [&one, &two].map(|path| drafts.get(path).summary.clone())
        })
    };
    assert_eq!(texts(&mut ui), ["Half a message", "Of two"]);

    // The end of the program, and its next start.
    ui.with(|_, cx| model.update(cx, |model, _| model.save_rest()));
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    futures::executor::block_on(core.run_ordered(|_| Ok(()))).unwrap();
    let session = core.get_settings().unwrap().session.unwrap();
    assert_eq!(session.tabs.iter().map(|tab| tab.path.as_str()).collect::<Vec<_>>(), [&one, &two]);
    assert_eq!(session.active.as_deref(), Some(one.as_str()));
}

/// Whatever had the keyboard is not drawn any more after the change, and all
/// shortcuts would be gone with it.
#[gpui_kit::test]
fn the_keyboard_works_after_every_change_of_tabs(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (one, two) = (two_branches(&place), place.repo("two"));
    write(&one, "a.txt", "changed\n");
    let mut whole = Whole::open(&place, &[&two, &one], cx);
    let model = whole.ui.cx.update(|cx| AppModel::get(cx));
    let (graph, repo) = (whole.graphs.borrow().last().unwrap().clone(), whole.repo.clone());
    let changes = |whole: &mut Whole| {
        let frame = graph.upgrade().unwrap().read_with(whole.ui.cx, |graph, _| graph.frame());
        let bounds = frame.row_bounds(frame.rows.iter().find(|(row, _)| *row == Row::Changes).unwrap().0);
        point(bounds.right() - px(100.), bounds.center().y)
    };
    let (uncommitted, of_main, topic) =
        (changes(&mut whole), whole.commit("Of main"), whole.line("branch:topic"));
    let ui = &mut whole.ui;
    let file = |ui: &mut Ui| {
        ui.click("M a.txt");
        shows(ui, "the file", |ui| ui.has("Back to the graph"));
    };
    type Go<'a> = &'a dyn Fn(&mut Ui);
    let places: [(&str, Go); 12] = [
        ("nothing", &|_| ()),
        ("the changes after a commit", &|ui| {
            ui.click_at(of_main);
            ui.click_at(uncommitted);
        }),
        ("a commit", &|ui| ui.click_at(of_main)),
        ("the changes after the button", &|ui| {
            ui.click_at(of_main);
            ui.click("Back to changes");
        }),
        ("the search", &|ui| ui.press("ctrl-f")),
        ("the sidebar", &|ui| ui.click_at(topic)),
        ("the filter", &|ui| ui.press("ctrl-alt-f")),
        ("the message", &|ui| ui.click(SUMMARY)),
        ("a file", &|ui| file(ui)),
        ("the history after a file", &|ui| {
            file(ui);
            ui.click("Back to the graph");
        }),
        ("a dialog", &|ui| ui.click("Create branch")),
        ("the terminal", &|ui| {
            ui.press("ctrl-`");
            shows(ui, "the terminal", is_in_terminal);
        }),
    ];
    let is_front =
        |ui: &mut Ui, path: &str| model.read_with(ui.cx, |model, _| model.tabs().active() == Some(path));
    let mut wrong = Vec::new();
    for (name, go) in places {
        for how in ["ctrl-tab", "two", "from outside"] {
            ui.with(|_, cx| {
                repo.update(cx, |repo, cx| {
                    repo.select(None, cx);
                    repo.open_changed_file(None, cx);
                });
            });
            ui.click(SUMMARY);
            ui.with(|window, cx| window.blur(cx));
            go(ui);
            let has_terminal = is_in_terminal(ui);
            match how {
                // Ctrl+Tab is for the shell.
                key if has_terminal && key != "two" => ui.click("two"),
                _ if ui.is_open() || how == "from outside" => {
                    ui.with(|_, cx| model.update(cx, |model, cx| model.open(&two, cx)));
                    if ui.is_open() {
                        ui.press("escape");
                    }
                }
                "two" => ui.click("two"),
                key => ui.press(key),
            }
            assert!(is_front(ui, &two), "{name}, {how}");
            if has_terminal {
                shows(ui, "the other terminal", is_in_terminal);
                ui.press("ctrl-`");
            }
            let mut works = !ui.focused().is_empty() || ui.with(|window, cx| window.focused(cx).is_some());
            ui.press("ctrl-tab");
            works &= is_front(ui, &one);
            ui.press("ctrl-tab");
            works &= is_front(ui, &two);
            if !works {
                wrong.push(format!("{name}, {how}"));
            }
            // A press gives it to something that is there, whatever happened.
            ui.click(SUMMARY);
            ui.with(|_, cx| {
                model.update(cx, |model, cx| {
                    model.show_terminal(false, cx);
                    model.open(&one, cx);
                });
            });
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

/// In a terminal they scroll it.
#[gpui_kit::test]
fn the_keys_that_move_a_tab_work_everywhere_but_in_a_terminal(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (one, two) = (place.repo("one"), place.repo("two"));
    write(&two, "a.txt", "changed\n");
    let mut whole = Whole::open(&place, &[&one, &two], cx);
    let main = whole.line("branch:main");
    let ui = &mut whole.ui;
    let model = ui.cx.update(|cx| AppModel::get(cx));
    let is_first = |ui: &mut Ui| model.read_with(ui.cx, |model, _| model.tabs().tabs()[0].path == two);
    type Go<'a> = &'a dyn Fn(&mut Ui);
    let places: [(&str, Go); 5] = [
        ("the search", &|ui| ui.press("ctrl-f")),
        ("the message", &|ui| ui.click(SUMMARY)),
        ("the list of files", &|ui| ui.click("M a.txt")),
        ("a file", &|ui| {
            shows(ui, "the file", |ui| ui.has("Back to the graph"));
            let at = ui.with(|window, _| window.viewport_size());
            ui.click_at(point(at.width * 0.45, at.height * 0.5));
        }),
        ("the sidebar", &|ui| ui.click_at(main)),
    ];
    for (name, go) in places {
        go(ui);
        ui.press("ctrl-shift-pageup");
        assert!(is_first(ui), "{name}");
        ui.press("ctrl-shift-pagedown");
        assert!(!is_first(ui), "{name}");
    }
    ui.press("ctrl-`");
    shows(ui, "the terminal", is_in_terminal);
    ui.press("ctrl-shift-pageup");
    assert!(!is_first(ui));
}

/// The user has pressed Ctrl+F while the file was read, and has gone on since.
#[gpui_kit::test]
fn a_search_that_comes_late_takes_no_keyboard(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (one, two) = (two_branches(&place), place.repo("two"));
    commit(&one, "b.slow", "one\n", "Slow");
    // Git compares the file as soon as there is `.git/go`, or after a while.
    let hold = "n=0; while [ ! -e .git/go ] && [ $n -lt 400 ]; do sleep 0.05; n=$((n+1)); done; cat";
    write(&one, ".git/slow.sh", hold);
    git(&one, &["config", "filter.slow.clean", "sh .git/slow.sh"]);
    write(&one, ".git/info/attributes", "*.slow filter=slow\n");
    write(&one, "b.slow", "changed\n");
    let mut whole = Whole::open(&place, &[&two, &one], cx);
    let model = whole.ui.cx.update(|cx| AppModel::get(cx));
    let (ui, repo) = (&mut whole.ui, &whole.repo);
    let go = std::path::Path::new(&one).join(".git/go");
    let search = |ui: &mut Ui, before: &dyn Fn(&mut Ui)| {
        let _ = std::fs::remove_file(&go);
        ui.with(|_, cx| repo.update(cx, |repo, cx| repo.open_changed_file(None, cx)));
        before(ui);
        let file = OpenFile { path: "b.slow".into(), side: Side::Unstaged };
        ui.with(|_, cx| repo.update(cx, |repo, cx| repo.open_changed_file(Some(file), cx)));
        ui.press("ctrl-f");
        assert!(!ui.has(FIND_IN_FILE), "it is not there yet");
    };
    let comes = |ui: &mut Ui| {
        std::fs::write(&go, "").unwrap();
        shows(ui, "the file", |ui| ui.has("Stage this hunk"));
        ui.wait(300);
    };
    search(ui, &|_| ());
    comes(ui);
    assert_eq!(ui.focused().last().map(String::as_str), Some(FIND_IN_FILE));

    search(ui, &|_| ());
    ui.click(SUMMARY);
    comes(ui);
    assert!(!ui.has(FIND_IN_FILE));
    assert_eq!(ui.focused().last().map(String::as_str), Some(SUMMARY));

    // Nothing has the keyboard but the window, before and after.
    search(ui, &|ui| ui.with(|window, cx| window.blur(cx)));
    ui.press("ctrl-tab");
    std::fs::write(&go, "").unwrap();
    ui.wait(1500);
    ui.press("ctrl-tab");
    let active = model.read_with(ui.cx, |model, _| model.tabs().active().map(str::to_owned));
    assert_eq!(active, Some(one), "the shortcuts still work");
    comes(ui);
    assert!(!ui.has(FIND_IN_FILE));
}

/// Both have a branch of the same name, but it is not the same branch.
#[gpui_kit::test]
fn a_branch_is_not_dropped_into_another_repository(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (one, two) = (two_branches(&place), two_branches_in(&place, "two"));
    let mut whole = Whole::open(&place, &[&two, &one], cx);
    let model = whole.ui.cx.update(|cx| AppModel::get(cx));
    whole.ui.press("ctrl-tab");
    is_read(&mut whole.ui, &model);
    until(whole.ui.cx, "its history is there", |cx| {
        model.read_with(cx, |model, cx| model.active().unwrap().read(cx).data().history.is_some())
    });
    let (label, line) = (whole.label("main"), whole.line("branch:main"));
    whole.ui.press("ctrl-tab");
    let topic = whole.line("branch:topic");
    for to in [label, line] {
        take(&mut whole.ui, topic, topic + point(px(30.), px(30.)));
        assert!(dragged(&mut whole.ui).is_some());
        whole.ui.press("ctrl-tab");
        assert!(model.read_with(whole.ui.cx, |model, _| model.tabs().active() == Some(&two)));
        whole.ui.with(|window, cx| window.pointer_move(to, Some(MouseButton::Left), cx));
        assert_eq!(whole.frame().drop_row, None);
        let_go(&mut whole.ui, to);
        assert!(!whole.ui.is_open());
        whole.ui.press("ctrl-tab");
    }
}

/// Each view is drawn for its own changes only: a letter in the message is
/// nothing to the others.
#[gpui_kit::test]
fn a_letter_in_the_message_draws_no_other_view(cx: &mut TestAppContext) {
    let drawn = Rc::<RefCell<Vec<&str>>>::default();
    fn count<V: 'static>(name: &'static str, drawn: &Rc<RefCell<Vec<&'static str>>>, cx: &mut App) {
        let drawn = drawn.clone();
        cx.observe_new::<V>(move |_, _, cx| {
            let drawn = drawn.clone();
            cx.observe_self(move |_, _| drawn.borrow_mut().push(name)).detach();
        })
        .detach();
    }
    cx.update(|cx| {
        count::<GraphView>("history", &drawn, cx);
        count::<SidebarView>("sidebar", &drawn, cx);
        count::<CodeView>("file", &drawn, cx);
        count::<Shell>("window", &drawn, cx);
        count::<RepoState>("repository", &drawn, cx);
        count::<AppModel>("program", &drawn, cx);
    });
    let place = Place::new(cx);
    let path = two_branches(&place);
    write(&path, "a.txt", "changed\n");
    let mut whole = Whole::open(&place, &[&path], cx);
    whole.ui.click("M a.txt");
    shows(&mut whole.ui, "the file", |ui| ui.has("Back to the graph"));
    whole.ui.click(SUMMARY);
    whole.ui.wait(500);
    common::place::wait(whole.ui.cx, 300);
    assert!(drawn.take().contains(&"history"), "they are counted");
    whole.ui.write("A message");
    whole.ui.press("backspace");
    assert_eq!(drawn.take(), [""; 0]);
}

/// In the smallest window of each language every button can be pressed.
#[gpui_kit::test]
fn everything_fits_in_each_language(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = two_branches(&place);
    write(&path, "a.txt", "changed\n");
    let mut whole = Whole::open(&place, &[&path], cx);
    whole.ui.click("M a.txt");
    for language in ["en", "es", "pt-PT"] {
        for width in [1000., 900.] {
            whole.ui.resize(width, 600.);
            whole.ui.with(|window, cx| {
                texts::init(Some(language), cx);
                window.refresh();
            });
            let elements = whole.ui.elements();
            let buttons = elements.iter().filter(|element| element.role() == Some(Role::Button));
            let buttons: Vec<_> = buttons
                .map(|button| (button.label().unwrap_or_default(), button.bounds()))
                .filter(|(_, bounds)| bounds.size.width > px(0.) && bounds.size.height > px(0.))
                .collect();
            for (at, (name, bounds)) in buttons.iter().enumerate() {
                assert!(bounds.left() >= px(0.) && bounds.right() <= px(width), "{language} {width}: {name}");
                // One lies in another, or they have nothing in common.
                for (other, beside) in &buttons[..at] {
                    let shared = bounds.intersect(beside).size;
                    let is_beside = shared.width <= px(1.) || shared.height <= px(1.);
                    let is_inside = shared == bounds.size || shared == beside.size;
                    assert!(
                        is_beside || is_inside,
                        "{language} {width}: {name} {bounds:?} on {other} {beside:?}"
                    );
                }
            }
        }
    }
}

/// `cargo test --release -p gitgud-native --test together -- --ignored --nocapture`
#[gpui_kit::test]
#[ignore = "only prints how long it takes"]
fn measure_dragging(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    for (name, count, branches) in [("small", 100, 10), ("large", 100_000, 10_000)] {
        println!("{count} commits and {branches} branches");
        drag_in(&place, name, count, branches, &mut cx.clone());
    }
}

fn drag_in(place: &Place, name: &str, count: usize, branches: usize, cx: &mut TestAppContext) {
    let path = place.empty_repo(name);
    many_commits(&path, count);
    let commits = git(&path, &["rev-list", "-n", &branches.to_string(), "main"]);
    let refs = commits.lines().enumerate();
    let refs: Vec<_> = refs.map(|(at, oid)| format!("{oid} refs/heads/team-{}/{at}", at % 40)).collect();
    write(
        &path,
        ".git/packed-refs",
        &format!("# pack-refs with: peeled fully-peeled \n{}\n", refs.join("\n")),
    );
    let mut whole = Whole::open(place, &[&path], cx);
    whole.ui.resize(1600., 1000.);
    let from = whole.line("branch:main");
    // Not with `Ui::with`, which draws everything after each move.
    let times = |ui: &mut Ui, what: &str, pressed_button: Option<MouseButton>| {
        let mut times: Vec<_> = (0..200u16)
            .map(|at| {
                let position = from + point(px(f32::from(at) * 5.), px(f32::from(at) * 3.));
                let to = MouseMoveEvent { position, pressed_button, modifiers: Modifiers::default() };
                let start = std::time::Instant::now();
                ui.send(PlatformInput::MouseMove(to), 0);
                start.elapsed()
            })
            .collect();
        times.sort_unstable();
        println!("{what}: {:?} in the middle, {:?} at most", times[100], times[199]);
    };
    times(&mut whole.ui, "the mouse alone", None);
    whole.ui.with(|window, cx| window.pointer_down(from, MouseButton::Left, cx));
    times(&mut whole.ui, "with a branch", Some(MouseButton::Left));
    assert!(dragged(&mut whole.ui).is_some());
}
