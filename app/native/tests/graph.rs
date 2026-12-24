//! The graph in the middle: what is read for it, and what the user does there.

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use common::place::{commit, git, until, write, Place};
use common::Ui;
use gitgud_native::app::{AppModel, RepoState};
use gitgud_native::graph::{Frame, GraphView, Row};
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{point, px, Entity, MouseButton, Pixels, Point, ScrollDelta, TestAppContext};
use gud_ui_core::repo::Scope;

fn open(model: &Entity<AppModel>, path: &str, cx: &mut TestAppContext) -> Entity<RepoState> {
    model.update(cx, |model, cx| model.open(path, cx));
    until(cx, "the repository is read", |cx| {
        model.read_with(cx, |model, cx| {
            model.repo(path).is_some_and(|repo| {
                let repo = repo.read(cx);
                repo.data().graph.is_some() && repo.data().stashes.is_some() && !repo.is_reading_history()
            })
        })
    });
    model.read_with(cx, |model, _| model.repo(path).unwrap().clone())
}

/// Reads it and waits until nothing is on its way.
fn refresh(repo: &Entity<RepoState>, cx: &mut TestAppContext) {
    let done = Rc::new(Cell::new(false));
    let read = repo.update(cx, |repo, cx| repo.refresh(Scope::All, cx));
    let is_done = done.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            read.await;
            is_done.set(true);
        })
        .detach();
    });
    until(cx, "it is read again", |cx| {
        done.get() && repo.read_with(cx, |repo, _| !repo.is_reading_history())
    });
}

/// A line of commits, by `git fast-import`: quicker than one Git for each.
fn many_commits(path: &str, count: usize) {
    use std::io::Write as _;
    use std::process::{Command, Stdio};
    let mut git = Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = git.stdin.take().unwrap();
    for at in 0..count {
        let text = format!("Commit {at}");
        let time = 1_700_000_000 + at;
        writeln!(
            input,
            "commit refs/heads/main\ncommitter A <a@b> {time} +0000\ndata {}\n{text}",
            text.len()
        )
        .unwrap();
    }
    drop(input);
    assert!(git.wait().unwrap().success());
}

// ---- reading ----

#[gpui_kit::test]
fn the_history_is_only_read_again_when_it_has_changed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let path = place.repo("a");
    let repo = open(&model, &path, cx);
    let history =
        |cx: &mut TestAppContext| repo.read_with(cx, |repo, _| repo.data().history.clone().unwrap());
    let before = history(cx);
    let drawn = Rc::new(Cell::new(0));
    let of = drawn.clone();
    let _watching = cx.update(|cx| cx.observe(&repo, move |_, _| of.set(of.get() + 1)));
    refresh(&repo, cx);
    assert!(Arc::ptr_eq(&before, &history(cx)));
    assert_eq!(drawn.get(), 0, "and nothing is drawn");

    commit(&path, "a.txt", "two\n", "Second");
    refresh(&repo, cx);
    assert_eq!(history(cx).len(), 2);
    repo.update(cx, |repo, cx| repo.set_hidden(&["refs/heads/none"], true, cx));
    refresh(&repo, cx);
    assert_eq!(history(cx).len(), 2);
}

#[gpui_kit::test]
fn a_commit_far_down_can_be_selected_and_stays_so(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let path = place.empty_repo("a");
    many_commits(&path, 3000);
    let repo = open(&model, &path, cx);
    let old = git(&path, &["rev-parse", "main~2500"]);
    repo.update(cx, |repo, cx| {
        assert!(repo.commit(&old).is_none() && repo.has_commit(&old), "not one of the newest");
        assert!(repo.go_to_commit(&old, cx));
        assert_eq!(repo.commit(&old).unwrap().subject, "Commit 499");
        assert!(!repo.go_to_commit(&"0".repeat(40), cx));
    });
    // Something new, while the user looks at the old.
    git(&path, &["tag", "new"]);
    repo.update(cx, |repo, _| repo.set_reach(2600));
    refresh(&repo, cx);
    repo.read_with(cx, |repo, _| assert_eq!(repo.view().commit(), Some(old.as_str())));

    // Without it, it cannot be selected.
    git(&path, &["update-ref", "refs/heads/main", "main~2600"]);
    git(&path, &["tag", "-d", "new"]);
    refresh(&repo, cx);
    repo.read_with(cx, |repo, _| {
        assert_eq!(repo.view().commit(), None);
        assert!(repo.commit(&old).is_none());
    });
}

// ---- the list ----

const ROW: f64 = 28.;

/// A window with nothing but the graph of a repository.
struct Graph<'a> {
    ui: Ui<'a>,
    view: Entity<GraphView>,
    repo: Entity<RepoState>,
}

impl<'a> Graph<'a> {
    fn open(place: &Place, path: &str, cx: &'a mut TestAppContext) -> Self {
        let model = place.model(cx);
        let repo = open(&model, path, cx);
        let of = repo.clone();
        let (ui, view) = Ui::open(cx, |window, cx| GraphView::new(&of, window, cx));
        Self { ui, view, repo }
    }

    fn frame(&mut self) -> Rc<Frame> {
        self.ui.with(|_, _| ());
        self.view.read_with(self.ui.cx, |view, _| view.frame())
    }

    fn refresh(&mut self) {
        refresh(&self.repo, self.ui.cx);
    }

    fn selected(&self) -> Option<String> {
        self.repo.read_with(self.ui.cx, |repo, _| repo.view().commit().map(str::to_owned))
    }

    /// The subjects of the visible rows.
    fn subjects(&mut self) -> Vec<String> {
        self.frame().rows.iter().map(|(_, text)| text.subject.text.to_string()).collect()
    }

    /// The middle of the message of a row.
    fn at(&mut self, row: Row) -> Point<Pixels> {
        let bounds = self.frame().row_bounds(row);
        point(bounds.right() - px(200.), bounds.center().y)
    }

    fn click(&mut self, row: Row) {
        let at = self.at(row);
        self.ui.click_at(at);
    }

    fn wheel(&mut self, delta: ScrollDelta) {
        self.ui.with(|window, cx| window.scroll("commits", delta, cx));
        for _ in 0..60 {
            self.ui.wait(8);
        }
    }
}

#[gpui_kit::test]
fn all_that_is_visible_is_shown_and_nothing_else(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.empty_repo("a");
    many_commits(&path, 3000);
    git(&path, &["checkout", "-q", "main"]);
    git(&path, &["tag", "v1"]);
    let mut graph = Graph::open(&place, &path, cx);
    let frame = graph.frame();
    assert!(!frame.has_changes && frame.rows.len() < 30, "{}", frame.rows.len());
    assert_eq!(graph.subjects()[..3], ["Commit 2999", "Commit 2998", "Commit 2997"]);
    let names: Vec<_> = frame.rows[0].1.chips.iter().map(|chip| chip.name.to_string()).collect();
    assert_eq!(names, ["main"]);
    assert_eq!(frame.rows[0].1.more.as_ref().unwrap().1.text.as_ref(), "+1");
    assert!(frame.rows[1].1.chips.is_empty());

    // The wheel, the end, and the scrollbar.
    graph.wheel(ScrollDelta::Lines(point(0., -3.)));
    assert!((graph.frame().top - 100.).abs() < 1., "{}", graph.frame().top);
    graph.wheel(ScrollDelta::Pixels(point(px(0.), px(-1.0e9))));
    assert_eq!(graph.subjects().last().unwrap(), "Commit 0");
    let frame = graph.frame();
    let from = point(frame.bounds.right() - px(5.), frame.bounds.bottom() - px(5.));
    graph.ui.with(|window, cx| window.pointer_down(from, MouseButton::Left, cx));
    let to = point(from.x, frame.bounds.center().y);
    graph.ui.with(|window, cx| window.pointer_move(to, Some(MouseButton::Left), cx));
    graph.ui.with(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
    let middle = graph.frame().top / frame.extent.max();
    assert!((0.4..0.6).contains(&middle), "{middle}");
    assert_eq!(graph.selected(), None, "that was no click on a row");
}

#[gpui_kit::test]
fn a_click_and_the_arrows_select(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.empty_repo("a");
    many_commits(&path, 300);
    git(&path, &["checkout", "-q", "main"]);
    let id = |back: usize| git(&path, &["rev-parse", &format!("main~{back}")]);
    let mut graph = Graph::open(&place, &path, cx);
    graph.click(Row::Commit(4));
    assert_eq!(graph.selected(), Some(id(4)));
    assert_eq!(graph.frame().selected, Some(Row::Commit(4)));
    for (key, back) in [("down", 5), ("up", 4), ("home", 0), ("up", 0), ("end", 299), ("down", 299)] {
        graph.ui.press(key);
        assert_eq!(graph.selected(), Some(id(back)), "{key}");
        let frame = graph.frame();
        let row = frame.row_bounds(Row::Commit(back as u32));
        assert!(row.top() >= frame.bounds.top() && row.bottom() <= frame.bounds.bottom(), "{key}");
    }
    graph.ui.press("pageup");
    let page = (graph.frame().extent.height / ROW).floor() as usize - 1;
    assert_eq!(graph.selected(), Some(id(299 - page)));
    graph.ui.press("ctrl-home");
    assert_eq!(graph.selected(), Some(id(299 - page)), "that is for others");
}

#[gpui_kit::test]
fn changes_are_a_row_of_their_own(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let second = commit(&path, "a.txt", "two\n", "Second");
    let mut graph = Graph::open(&place, &path, cx);
    assert_eq!(graph.frame().selected, None);
    graph.ui.press("down");
    assert_ne!(graph.selected(), Some(second.clone()), "as on the web page, the newest one is passed");

    write(&path, "b.txt", "new");
    graph.refresh();
    assert_eq!(graph.subjects(), ["Uncommitted changes (1)", "Second", "First"]);
    graph.ui.press("home");
    assert_eq!((graph.selected(), graph.frame().selected), (None, Some(Row::Changes)));
    graph.ui.press("down");
    assert_eq!(graph.selected(), Some(second));
    graph.click(Row::Changes);
    assert_eq!(graph.selected(), None);
}

#[gpui_kit::test]
fn what_is_read_stays_in_place_when_commits_come(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.empty_repo("a");
    many_commits(&path, 2000);
    git(&path, &["reset", "-q", "--hard", "main"]);
    let mut graph = Graph::open(&place, &path, cx);
    // At the top the new one is seen.
    commit(&path, "a.txt", "1", "New one");
    graph.refresh();
    assert_eq!(graph.subjects()[..2], ["New one", "Commit 1999"]);

    graph.wheel(ScrollDelta::Pixels(point(px(0.), px(-10_010.))));
    let (before, top) = (graph.subjects(), graph.frame().top);
    commit(&path, "a.txt", "2", "New two");
    write(&path, "b.txt", "and a row for changes");
    graph.refresh();
    assert_eq!(graph.subjects(), before);
    assert_eq!(graph.frame().top, top + 2. * ROW);
    graph.ui.press("home");
    assert_eq!(graph.subjects()[..3], ["Uncommitted changes (1)", "New two", "New one"]);
}

#[gpui_kit::test]
fn no_commit_and_no_branch_can_be_shown(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.empty_repo("empty");
    let detached = place.repo("detached");
    git(&detached, &["checkout", "-q", "--detach"]);
    {
        let mut graph = Graph::open(&place, &path, cx);
        assert!(graph.subjects().is_empty());
        graph.ui.press("down");
        write(&path, "a.txt", "new");
        graph.refresh();
        assert_eq!(graph.subjects(), ["Uncommitted changes (1)"]);
    }
    let mut graph = Graph::open(&place, &detached, cx);
    let names: Vec<_> = graph.frame().rows[0].1.chips.iter().map(|chip| chip.name.to_string()).collect();
    assert_eq!(names, ["HEAD", "main"]);
}

#[gpui_kit::test]
fn nothing_is_drawn_again_for_what_is_not_shown(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let mut graph = Graph::open(&place, &path, cx);
    let drawn = Rc::new(Cell::new(0));
    let of = drawn.clone();
    let _watching = graph.ui.cx.update(|cx| cx.observe(&graph.view, move |_, _| of.set(of.get() + 1)));
    graph.refresh();
    git(&path, &["config", "branch.main.description", "nothing of the graph"]);
    graph.repo.update(graph.ui.cx, |repo, cx| repo.set_tree(true, cx));
    graph.ui.wait(100);
    assert_eq!(drawn.get(), 0);
}
