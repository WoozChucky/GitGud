//! The views with each other, in the whole window: what goes from one into
//! another, and which of them a key is for.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::place::{commit, git, until, write, Place};
use common::whole::{shows, start};
use common::Ui;
use gitgud_native::app::{DraggedRef, Grip, RepoState};
use gitgud_native::graph::{Frame, GraphView};
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{point, px, Entity, MouseButton, Pixels, Point, Role, TestAppContext, WeakEntity};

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
    let path = place.repo("shop");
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
    let is_in_terminal = |ui: &mut Ui| {
        let elements = ui.elements();
        let mut terminals = elements.iter().filter(|element| element.role() == Some(Role::Terminal));
        terminals.any(|element| element.try_focused() == Ok(Some(true)))
    };
    shows(ui, "the terminal", is_in_terminal);
    ui.press("ctrl-f");
    assert_eq!(looks(ui), [false, false]);
    assert!(is_in_terminal(ui));
    filters(ui);
    ui.press("ctrl-f");
    assert_eq!(ui.focused(), [FIND], "outside of it, it is that of the history again");
}
