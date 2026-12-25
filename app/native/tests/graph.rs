//! The graph in the middle: what is read for it, and what the user does there.

mod common;

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use common::place::{commit, commits, git, many_commits, until, wait, write, Place};
use common::Ui;
use gitgud_native::app::{settings, AppModel, Grip, RepoEvent, RepoState};
use gitgud_native::dates;
use gitgud_native::graph::{Frame, GraphView, Part, Row};
use gitgud_native::memory;
use gitgud_native::shell::Shell;
use gitgud_native::ui::pictures::{self, PictureOf};
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    point, px, AccessibleAction, App, Entity, Focusable as _, Image, ImageFormat, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, Pixels, PlatformInput, Point, ScrollDelta, Task, TestAppContext,
};
use gud_ui_core::changes::{OpenFile, Side};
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
    refresh_once(repo, cx);
    until(cx, "the history is read", |cx| repo.read_with(cx, |repo, _| !repo.is_reading_history()));
}

/// The same, but more of the history may still be on its way.
fn refresh_once(repo: &Entity<RepoState>, cx: &mut TestAppContext) {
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
    until(cx, "it is read again", |_| done.get());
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

/// So many that reading them takes a while. A test that has to be there before
/// the end tries it a few times, as the computer may be busy with others.
const LONG: usize = 60_000;

#[gpui_kit::test]
fn nothing_is_given_up_before_all_is_read(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let path = place.empty_repo("a");
    many_commits(&path, LONG);
    let repo = open(&model, &path, cx);
    let old = git(&path, &["rev-parse", "main~50000"]);
    repo.update(cx, |repo, cx| assert!(repo.go_to_commit(&old, cx)));
    let lost = Rc::new(Cell::new(false));
    // Neither is one that a link leads to.
    let other = git(&path, &["rev-parse", "main~40000"]);
    let (is_lost, of) = (lost.clone(), old.clone());
    let _watching = cx.update(|cx| {
        cx.observe(&repo, move |repo, cx| {
            let repo = repo.read(cx);
            let is_there = repo.view().commit() == Some(&of) && repo.has_commit(&other);
            is_lost.set(is_lost.get() || !is_there);
        })
    });

    is_partly_read(&repo, 40_000, cx);
    // Such as for the focus of the window: nothing is new, but not all is there.
    refresh_once(&repo, cx);
    assert!(!lost.get());
    until(cx, "all is read", |cx| !read(&repo, cx).1);
    assert_eq!(read(&repo, cx).0 as usize, LONG);
    assert!(!lost.get());
    repo.read_with(cx, |repo, _| assert_eq!(repo.commit(&old).unwrap().subject, "Commit 9999"));
}

/// How many commits are there, and whether there are more to come.
fn read(repo: &Entity<RepoState>, cx: &mut TestAppContext) -> (u32, bool) {
    repo.read_with(cx, |repo, _| (repo.data().history.as_ref().unwrap().len(), repo.is_reading_history()))
}

/// Reads all of it again, until fewer than so many commits are there and others
/// are still to come.
fn is_partly_read(repo: &Entity<RepoState>, below: u32, cx: &mut TestAppContext) {
    let path = repo.read_with(cx, |repo, _| repo.path().to_owned());
    let is_there_early = (0..5).any(|time| {
        until(cx, "all is read", |cx| !read(repo, cx).1);
        git(&path, &["tag", &format!("new-{time}")]);
        refresh_once(repo, cx);
        let (len, is_reading) = read(repo, cx);
        is_reading && len < below
    });
    assert!(is_there_early, "without more to come this shows nothing");
}

#[gpui_kit::test]
fn a_commit_that_is_still_to_come_can_be_shown(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.empty_repo("a");
    many_commits(&path, LONG);
    git(&path, &["reset", "-q", "--hard", "main"]);
    let mut graph = Graph::open(&place, &path, cx);
    let repo = graph.repo.clone();
    const FAR: u32 = 50_000;
    let far = git(&path, &["rev-parse", &format!("main~{FAR}")]);
    is_partly_read(&repo, FAR, graph.ui.cx);
    repo.update(graph.ui.cx, |repo, cx| {
        assert!(repo.go_to_commit(&far, cx));
        assert_eq!(repo.commit(&far).unwrap().subject, "Commit 9999", "its details can be shown");
    });
    // The list goes there once, as soon as it can.
    loop {
        let is_reading = read(&repo, graph.ui.cx).1;
        let frame = graph.frame();
        let is_there = frame.selected == Some(Row::Commit(FAR));
        assert_eq!(frame.top, if is_there { middle(&frame, FAR) } else { 0. });
        if !is_reading {
            assert!(is_there);
            break;
        }
        wait(graph.ui.cx, 5);
    }
}

#[gpui_kit::test]
fn a_commit_is_waited_for_while_the_history_is_read_for_the_first_time(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let path = place.empty_repo("a");
    many_commits(&path, LONG);
    let far = git(&path, &["rev-parse", "main~50000"]);
    let selected = |repo: &Entity<RepoState>, cx: &mut TestAppContext| {
        repo.read_with(cx, |repo, _| repo.view().commit().map(str::to_owned))
    };
    // Opens it again until something is there and the commit is not.
    let early = |wanted: &str, cx: &mut TestAppContext| {
        for _ in 0..5 {
            model.update(cx, |model, cx| model.close(&path, cx));
            model.update(cx, |model, cx| model.open(&path, cx));
            until(cx, "some of it is there", |cx| {
                model.read_with(cx, |model, cx| {
                    model.repo(&path).is_some_and(|repo| repo.read(cx).data().history.is_some())
                })
            });
            let repo = model.read_with(cx, |model, _| model.repo(&path).unwrap().clone());
            if !repo.update(cx, |repo, cx| repo.go_to_commit(wanted, cx)) && read(&repo, cx).1 {
                return repo;
            }
        }
        panic!("without more to come this shows nothing");
    };

    let repo = early(&far, cx);
    assert_eq!(selected(&repo, cx), None);
    let revealed = Rc::new(Cell::new(0));
    let of = revealed.clone();
    let _events = cx.update(|cx| {
        cx.subscribe(&repo, move |_, event: &RepoEvent, _| {
            of.set(of.get() + usize::from(matches!(event, RepoEvent::Reveal(_))));
        })
    });
    until(cx, "it is there", |cx| selected(&repo, cx).as_ref() == Some(&far));
    assert!(read(&repo, cx).0 > 50_000);
    until(cx, "all is read", |cx| !read(&repo, cx).1);
    assert_eq!(revealed.get(), 1);

    // Not when the user looks at something else by then.
    let repo = early(&far, cx);
    let newest = git(&path, &["rev-parse", "main"]);
    repo.update(cx, |repo, cx| repo.select(Some(newest.clone()), cx));
    until(cx, "all is read", |cx| !read(&repo, cx).1);
    assert_eq!(selected(&repo, cx), Some(newest));
}

/// Where the list is when this row begins in the middle, as on the web page.
fn middle(frame: &Frame, row: u32) -> f64 {
    f64::from(row) * ROW - frame.extent.height / 2.
}

#[gpui_kit::test]
fn a_view_is_filled_before_it_is_shown_again(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.empty_repo("a");
    many_commits(&path, LONG);
    git(&path, &["reset", "-q", "--hard", "main"]);
    let mut graph = Graph::open(&place, &path, cx);
    // What is there first of a history ends in the middle of the view.
    let first = gud_graph::model::CHUNK as u32 - 10;
    graph.wheel(ScrollDelta::Pixels(point(px(0.), px(-ROW as f32 * first as f32))));
    let commits = graph.frame().commits.clone();
    assert!(commits.start <= first && commits.end > first + 20, "{commits:?}");
    let seen = Rc::new(RefCell::new(Vec::new()));
    let of = seen.clone();
    let _watching = graph.ui.cx.update(|cx| {
        cx.observe(&graph.repo, move |repo, cx| {
            of.borrow_mut().push(repo.read(cx).data().history.as_ref().unwrap().len());
        })
    });
    let is_there_early = (0..5).any(|time| {
        git(&path, &["tag", &format!("new-{time}")]);
        graph.refresh();
        let seen = seen.take();
        assert!(seen.iter().all(|len| *len >= commits.end), "{seen:?}");
        seen.iter().any(|len| *len < LONG as u32)
    });
    assert!(is_there_early, "without more to come this shows nothing");
}

#[gpui_kit::test]
fn more_is_on_its_way_until_it_is_there(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let path = place.empty_repo("a");
    many_commits(&path, 2 * LONG);
    let repo = open(&model, &path, cx);
    let is_still_to_come = (0..5).any(|time| {
        repo.update(cx, |repo, _| repo.read_at_most(LONG as u32));
        git(&path, &["tag", &format!("new-{time}")]);
        refresh(&repo, cx);
        assert_eq!(read(&repo, cx), (LONG as u32, false));
        repo.update(cx, |repo, cx| repo.load_more(cx));
        // Such as for the focus of the window, twice.
        let is_still_to_come = (0..2).all(|_| {
            refresh_once(&repo, cx);
            let (len, is_reading) = read(&repo, cx);
            let is_loading = repo.read_with(cx, |repo, _| repo.is_loading_more());
            assert_eq!(is_loading, is_reading, "{len}");
            is_reading
        });
        until(cx, "all is read", |cx| !read(&repo, cx).1);
        assert_eq!(read(&repo, cx).0 as usize, 2 * LONG);
        assert!(!repo.read_with(cx, |repo, _| repo.is_loading_more()));
        is_still_to_come
    });
    assert!(is_still_to_come, "without more to come this shows nothing");
}

#[gpui_kit::test]
fn a_tab_that_is_closed_reads_no_further(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let path = place.empty_repo("a");
    many_commits(&path, LONG);
    let len = |repo: &Entity<RepoState>, cx: &mut TestAppContext| {
        repo.read_with(cx, |repo, _| repo.data().history.as_ref().map_or(0, |history| history.len()))
    };
    let closed_early = (0..5).find_map(|_| {
        model.update(cx, |model, cx| model.open(&path, cx));
        until(cx, "it has a tab", |cx| model.read_with(cx, |model, _| model.repo(&path).is_some()));
        let repo = model.read_with(cx, |model, _| model.repo(&path).unwrap().clone());
        until(cx, "some of it is read", |cx| len(&repo, cx) > 0);
        model.update(cx, |model, cx| model.close(&path, cx));
        let before = len(&repo, cx);
        ((before as usize) < LONG).then_some((repo, before))
    });
    let (repo, before) = closed_early.expect("without more to come this shows nothing");
    assert!(!repo.read_with(cx, |repo, _| repo.is_reading_history()));
    wait(cx, 1000);
    assert_eq!(len(&repo, cx), before);
}

#[gpui_kit::test]
fn a_history_that_cannot_be_read_says_why(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let path = place.repo("a");
    let first = git(&path, &["rev-parse", "HEAD"]);
    commit(&path, "a.txt", "two\n", "Second");
    let repo = open(&model, &path, cx);
    let error = |cx: &mut TestAppContext| repo.read_with(cx, |repo, _| repo.error().map(|e| e.to_string()));
    assert_eq!(error(cx), None);

    // Everything but the history can still be read.
    let file = Path::new(&path).join(".git/objects").join(&first[..2]).join(&first[2..]);
    let moved = file.with_extension("moved");
    std::fs::rename(&file, &moved).unwrap();
    commit(&path, "a.txt", "three\n", "Third");
    refresh(&repo, cx);
    assert!(error(cx).unwrap().contains(&first), "{:?}", error(cx));
    refresh(&repo, cx);
    assert!(error(cx).is_some(), "it is still so");

    std::fs::rename(&moved, &file).unwrap();
    refresh(&repo, cx);
    assert_eq!(error(cx), None);
    repo.read_with(cx, |repo, _| assert_eq!(repo.data().history.as_ref().unwrap().len(), 3));
}

#[gpui_kit::test]
fn a_commit_that_is_gone_is_not_there(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let path = place.repo("a");
    let gone = commit(&path, "a.txt", "two\n", "Second");
    let repo = open(&model, &path, cx);
    let has = |cx: &mut TestAppContext| {
        repo.update(cx, |repo, cx| {
            (repo.has_commit(&gone), repo.commit(&gone).is_some(), repo.go_to_commit(&gone, cx))
        })
    };
    // It was selected before, or it is until it goes.
    for is_selected in [false, true] {
        assert_eq!(has(cx), (true, true, true));
        if !is_selected {
            repo.update(cx, |repo, cx| repo.select(None, cx));
        }
        git(&path, &["commit", "-q", "--amend", "-m", "Second, but better"]);
        refresh(&repo, cx);
        assert_eq!(has(cx), (false, false, false));
        repo.read_with(cx, |repo, _| assert_eq!(repo.view().commit(), None));
        git(&path, &["reset", "-q", "--hard", &gone]);
        refresh(&repo, cx);
    }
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

/// More than what is shown first of a history.
#[gpui_kit::test]
fn what_is_read_stays_in_place_when_very_many_commits_come(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.empty_repo("a");
    many_commits(&path, 400);
    git(&path, &["reset", "-q", "--hard", "main"]);
    let mut graph = Graph::open(&place, &path, cx);
    graph.wheel(ScrollDelta::Pixels(point(px(0.), px(-2800.))));
    let before = graph.subjects();
    assert_eq!(before[0], "Commit 299");
    let is_moved = Rc::new(Cell::new(false));
    let (moved, there) = (is_moved.clone(), before.clone());
    let _watching = graph.ui.cx.update(|cx| {
        cx.observe(&graph.view, move |view, cx| {
            let frame = view.read(cx).frame();
            let is_there = frame.rows.first().is_some_and(|(_, text)| text.subject.text.as_ref() == there[0]);
            moved.set(moved.get() || !is_there);
        })
    });
    commits(&path, "Fetched", 1500);
    graph.refresh();
    assert_eq!(graph.subjects(), before);
    assert_eq!(graph.frame().top, 2800. + 1500. * ROW);
    // Also when they come again before the user has moved.
    commits(&path, "Fetched later", 3000);
    graph.refresh();
    assert_eq!(graph.subjects(), before);
    assert!(!is_moved.get(), "not for a moment");

    // Nothing of it is left: something else has to be shown.
    git(&path, &["checkout", "-q", "--orphan", "other"]);
    commit(&path, "a.txt", "1", "All there is");
    git(&path, &["branch", "-q", "-D", "main"]);
    graph.refresh();
    assert_eq!(graph.subjects(), ["All there is"]);
}

#[gpui_kit::test]
fn the_space_bar_scrolls_by_a_page(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.empty_repo("a");
    many_commits(&path, 300);
    git(&path, &["reset", "-q", "--hard", "main"]);
    let mut graph = Graph::open(&place, &path, cx);
    graph.click(Row::Commit(2));
    let selected = graph.selected();
    let page = graph.frame().extent.height - ROW;
    for (key, top) in [("space", page), ("space", 2. * page), ("shift-space", page), ("ctrl-space", page)] {
        graph.ui.press(key);
        for _ in 0..60 {
            graph.ui.wait(8);
        }
        assert!((graph.frame().top - top).abs() < 1., "{key}: {}", graph.frame().top);
    }
    assert_eq!(graph.selected(), selected, "that selects nothing");
}

#[gpui_kit::test]
fn a_very_long_history_goes_on_at_its_end(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.empty_repo("a");
    many_commits(&path, 2500);
    git(&path, &["reset", "-q", "--hard", "main"]);
    let mut graph = Graph::open(&place, &path, cx);
    graph.repo.update(graph.ui.cx, |repo, _| repo.read_at_most(1000));
    git(&path, &["tag", "so-that-it-is-read-again"]);
    graph.refresh();
    for expected in [1000, 2000, 2500, 2500] {
        let repo = graph.repo.clone();
        let len = |repo: &RepoState| repo.data().history.as_ref().unwrap().len();
        until(graph.ui.cx, "more is read", |cx| {
            repo.read_with(cx, |repo, _| len(repo) == expected && !repo.is_loading_more())
        });
        assert_eq!(repo.read_with(graph.ui.cx, |repo, _| len(repo)), expected);
        graph.ui.press("end");
        graph.frame();
    }
}

/// What a screen reader gets of the rows: name, whether it is selected, and its
/// place among all.
fn told(graph: &mut Graph) -> Vec<(String, bool, u64, u64)> {
    let rows = graph.ui.told_rows().into_iter();
    rows.map(|row| {
        assert_eq!(row["on_action"], serde_json::json!(["Click", "ScrollIntoView"]));
        let number = |name: &str| row[name].as_u64().unwrap();
        let name = row["label"].as_str().unwrap().to_owned();
        (name, row["selected"] == true, number("position_in_set"), number("size_of_set"))
    })
    .collect()
}

#[gpui_kit::test]
fn screen_readers_are_told_the_rows(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.empty_repo("a");
    many_commits(&path, 300);
    git(&path, &["reset", "-q", "--hard", "main"]);
    git(&path, &["tag", "v1"]);
    git(&path, &["branch", "a-topic"]);
    write(&path, "new.txt", "new");
    let mut graph = Graph::open(&place, &path, cx);
    let date = graph.ui.cx.read(|cx| dates::when(1_700_000_299, cx));
    let rows = told(&mut graph);
    assert_eq!(rows.len(), graph.frame().rows.len());
    assert_eq!(rows[0], ("Uncommitted changes (1)".into(), true, 1, 301));
    assert_eq!(rows[1], (format!("Commit 299, HEAD: main, a-topic, v1, A, {date}"), false, 2, 301));

    // The selected one is told wherever it is.
    graph.wheel(ScrollDelta::Pixels(point(px(0.), px(-2814.))));
    let rows = told(&mut graph);
    assert_eq!(rows.len(), graph.frame().rows.len() + 1);
    assert_eq!(rows[0], ("Uncommitted changes (1)".into(), true, 1, 301));
    assert_eq!(rows[1].2, 101);

    // And where the others are, in pixels of the screen.
    let frame = graph.frame();
    let nodes = graph.ui.cx.read(|cx| graph.view.read(cx).told(2., cx));
    assert_eq!(nodes.last().unwrap().1.bounds(), None, "it is not visible");
    let (top, half) = (f64::from(frame.bounds.top()) * 2., nodes[0].1.bounds().unwrap());
    assert_eq!((half.y0, half.y1), (top, top + ROW), "half of it is above the view");
    let second = nodes[1].1.bounds().unwrap();
    assert_eq!((second.y0, second.y1), (half.y1, half.y1 + 2. * ROW));
    assert_eq!((second.x0, second.x1), (0., f64::from(frame.width()) * 2.));

    // What can be done with them.
    let act = |graph: &mut Graph, oid, action| {
        let view = graph.view.clone();
        graph.ui.with(|window, cx| view.update(cx, |view, cx| view.act(oid, action, window, cx)));
    };
    let half_visible = nodes[0].0;
    act(&mut graph, half_visible, AccessibleAction::ScrollIntoView);
    assert_eq!(graph.frame().top, 2800.);
    assert_eq!(graph.selected(), None);
    act(&mut graph, half_visible, AccessibleAction::Click);
    assert_eq!(graph.selected(), half_visible.map(|oid| oid.to_string()));
    act(&mut graph, None, AccessibleAction::ScrollIntoView);
    assert_eq!(graph.frame().top, 0.);
    act(&mut graph, None, AccessibleAction::Click);
    assert_eq!(graph.selected(), None);

    git(&path, &["checkout", "-q", "--detach"]);
    graph.refresh();
    assert_eq!(told(&mut graph)[1].0, format!("Commit 299, HEAD, a-topic, main, v1, A, {date}"));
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

/// Branches from the first commit of `main`, each with a commit of its own.
fn many_branches(path: &str, count: usize) {
    let first = git(path, &["rev-parse", "main"]);
    let tree = git(path, &["rev-parse", "main^{tree}"]);
    for at in 0..count {
        let own = git(path, &["commit-tree", &tree, "-p", &first, "-m", &format!("Side {at}")]);
        git(path, &["branch", &format!("side-{at}"), &own]);
    }
}

#[gpui_kit::test]
fn lanes_without_room_are_moved_sideways(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    many_branches(&path, 60);
    let mut graph = Graph::open(&place, &path, cx);
    let most = graph.frame().max_pan;
    assert!(most > 0.);
    // Two fingers are never quite straight: the larger part counts.
    graph.wheel(ScrollDelta::Pixels(point(px(-30.), px(-5.))));
    assert_eq!((graph.frame().pan, graph.frame().top), (30., 0.));
    graph.wheel(ScrollDelta::Pixels(point(px(-5.), px(-30.))));
    assert_eq!((graph.frame().pan, graph.frame().top), (30., 30.));
    graph.wheel(ScrollDelta::Pixels(point(px(-1.0e6), px(0.))));
    assert_eq!(graph.frame().pan, most);
    graph.wheel(ScrollDelta::Pixels(point(px(1.0e6), px(0.))));
    assert_eq!(graph.frame().pan, 0.);

    // A commit somebody asks for is not left beside the band.
    let last = git(&path, &["rev-parse", "main"]);
    graph.wheel(ScrollDelta::Pixels(point(px(-1.0e6), px(0.))));
    graph.repo.update(graph.ui.cx, |repo, cx| repo.go_to_commit(&last, cx));
    let frame = graph.frame();
    let row = frame.commits.clone().find(|row| frame.selected == Some(Row::Commit(*row))).unwrap();
    let dot = frame.band.dots.iter().find(|dot| dot.row == row).unwrap();
    assert!((0. ..=frame.columns().band as f32).contains(&dot.center.x), "{}", dot.center.x);
}

#[gpui_kit::test]
fn only_text_that_is_cut_has_a_tooltip(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let long = "A subject that nobody can read to its end, ".repeat(8);
    let long = long.trim();
    git(&path, &["commit", "-q", "--allow-empty", "-m", long]);
    let mut graph = Graph::open(&place, &path, cx);
    let bounds = graph.frame().row_bounds(Row::Commit(1));
    let subject = point(bounds.left() + px(300.), bounds.center().y);
    graph.ui.move_to(subject);
    assert!(graph.frame().cut_text().is_none());
    graph.ui.move_to(subject - point(px(0.), px(ROW as f32)));
    assert_eq!(graph.frame().cut_text().unwrap().1.as_ref(), long);
}

#[gpui_kit::test]
fn every_repository_stays_where_it_was(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (one, other) = (place.empty_repo("one"), place.empty_repo("other"));
    for path in [&one, &other] {
        many_commits(path, 500);
        git(path, &["reset", "-q", "--hard", "main"]);
    }
    let model = place.model(cx);
    for path in [&other, &one] {
        open(&model, path, cx);
    }
    let of = model.clone();
    let (mut ui, _) = Ui::open(cx, |window, cx| Shell::new(&of, window, cx));
    let show = |ui: &mut Ui, path: &str| {
        ui.with(|_, cx| model.update(cx, |model, cx| model.open(path, cx)));
    };
    let click = |ui: &mut Ui, path: &str| {
        let list = ui.with(|window, _| window.find("commits").bounds());
        ui.click_at(list.center());
        let repo = model.read_with(ui.cx, |model, _| model.repo(path).unwrap().clone());
        let id = repo.read_with(ui.cx, |repo, _| repo.view().commit().map(str::to_owned)).unwrap();
        git(path, &["rev-list", "--count", &format!("{id}..main")]).parse::<usize>().unwrap()
    };
    show(&mut ui, &one);
    ui.with(|window, cx| window.scroll("commits", ScrollDelta::Pixels(point(px(0.), px(-5600.))), cx));
    let there = click(&mut ui, &one);
    assert!(there > 200, "{there}");
    show(&mut ui, &other);
    assert!(click(&mut ui, &other) < 20);
    show(&mut ui, &one);
    assert_eq!(click(&mut ui, &one), there);
}

#[gpui_kit::test]
fn a_repository_that_vanishes_does_no_harm(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = two_branches(&place);
    let mut graph = Graph::open(&place, &path, cx);
    let before = graph.subjects();
    std::fs::rename(&path, format!("{path}-gone")).unwrap();
    graph.refresh();
    assert_eq!(graph.subjects(), before);
    graph.ui.press("end");
    assert_eq!(graph.frame().selected, Some(Row::Commit(2)));
    std::fs::rename(format!("{path}-gone"), &path).unwrap();
    commit(&path, "c.txt", "c", "Back again");
    graph.refresh();
    assert_eq!(graph.subjects()[0], "Back again");
}

// ---- what can be done there ----

impl Graph<'_> {
    /// The middle of a label.
    fn label(&mut self, name: &str) -> Point<Pixels> {
        let frame = self.frame();
        let mut found = frame.rows.iter().flat_map(|(row, _)| {
            frame.chips(*row).iter().map(|chip| (chip.name.to_string(), frame.chip_bounds(*row, chip)))
        });
        found.find(|(other, _)| other == name).unwrap_or_else(|| panic!("no label {name}")).1.center()
    }

    fn press_at(&mut self, at: Point<Pixels>, button: MouseButton) {
        self.ui.move_to(at);
        self.ui.with(|window, cx| window.pointer_down(at, button, cx));
        self.ui.with(|window, cx| window.pointer_up(at, button, cx));
    }

    fn take(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.ui.move_to(from);
        self.ui.with(|window, cx| window.pointer_down(from, MouseButton::Left, cx));
        for part in [0.5, 1.] {
            let at = from + (to - from) * part;
            self.ui.with(|window, cx| window.pointer_move(at, Some(MouseButton::Left), cx));
        }
    }

    fn let_go(&mut self, at: Point<Pixels>) {
        self.ui.with(|window, cx| window.pointer_up(at, MouseButton::Left, cx));
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.take(from, to);
        self.let_go(to);
    }
}

/// `main` with a commit more than `topic`, and a tag at the first commit.
fn two_branches(place: &Place) -> String {
    let path = place.repo("a");
    git(&path, &["tag", "v1"]);
    git(&path, &["switch", "-q", "-c", "topic"]);
    commit(&path, "b.txt", "b", "Of the topic");
    git(&path, &["switch", "-q", "main"]);
    commit(&path, "a.txt", "2", "Of main");
    path
}

#[gpui_kit::test]
fn rows_and_labels_have_their_menus(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = two_branches(&place);
    let first = git(&path, &["rev-parse", "v1"]);
    write(&path, "new.txt", "new");
    let mut graph = Graph::open(&place, &path, cx);

    let at = graph.at(Row::Commit(2));
    graph.press_at(at, MouseButton::Right);
    assert_eq!(graph.selected(), Some(first.clone()), "a menu belongs to what is selected");
    assert!(graph.ui.has("Cherry pick commit"));
    graph.ui.press("escape");

    let at = graph.label("topic");
    graph.press_at(at, MouseButton::Right);
    assert!(graph.ui.has("Check out topic"));
    assert_eq!(graph.selected(), Some(first), "a label is not its commit");
    graph.ui.press("escape");
    let at = graph.label("v1");
    graph.press_at(at, MouseButton::Right);
    assert!(graph.ui.has("Push tag"));
    graph.ui.press("escape");

    let at = graph.at(Row::Changes);
    graph.press_at(at, MouseButton::Right);
    assert!(!graph.ui.is_open());

    // And without a mouse.
    graph.click(Row::Commit(1));
    graph.ui.press("f10");
    assert!(!graph.ui.is_open(), "that key alone is not for menus");
    graph.ui.press("shift-f10");
    assert!(graph.ui.has("Cherry pick commit"));
}

#[gpui_kit::test]
fn a_remote_branch_has_its_menu(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    git(&path, &["remote", "add", "origin", "https://example.invalid/a.git"]);
    git(&path, &["update-ref", "refs/remotes/origin/topic/one", "main"]);
    commit(&path, "a.txt", "2", "Second");
    let mut graph = Graph::open(&place, &path, cx);
    let at = graph.label("origin/topic/one");
    graph.press_at(at, MouseButton::Right);
    assert!(graph.ui.has("Check out topic/one"));
    assert!(!graph.ui.has("Cherry pick commit"), "that is the menu of a commit");
}

fn double_click(graph: &mut Graph, at: Point<Pixels>) {
    graph.ui.with(|window, cx| {
        for count in [1, 2] {
            let (button, modifiers) = (MouseButton::Left, Modifiers::default());
            let (click_count, first_mouse, position) = (count, false, at);
            let down = MouseDownEvent { button, position, modifiers, click_count, first_mouse };
            window.dispatch_event(PlatformInput::MouseDown(down), cx);
            let up = MouseUpEvent { button, position, modifiers, click_count };
            window.dispatch_event(PlatformInput::MouseUp(up), cx);
        }
    });
}

#[gpui_kit::test]
fn a_double_click_on_a_label_checks_it_out(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = two_branches(&place);
    let mut graph = Graph::open(&place, &path, cx);
    let started = Rc::new(Cell::new(false));
    let is_started = started.clone();
    let _watching = graph.ui.cx.update(|cx| {
        cx.observe(&graph.repo, move |repo, cx| {
            is_started.set(is_started.get() || repo.read(cx).operations().is_any());
        })
    });
    // What is checked out already stays so without Git.
    let at = graph.label("main");
    double_click(&mut graph, at);
    wait(graph.ui.cx, 50);
    assert!(!started.get());

    let at = graph.label("topic");
    double_click(&mut graph, at);
    assert!(started.get());
    let head = path.clone();
    until(graph.ui.cx, "it is checked out", move |_| git(&head, &["branch", "--show-current"]) == "topic");
}

#[gpui_kit::test]
fn a_label_is_dropped_on_another(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = two_branches(&place);
    let mut graph = Graph::open(&place, &path, cx);
    let (main, topic) = (graph.label("main"), graph.label("topic"));

    // A little is no drag but a press.
    graph.drag(topic, topic + point(px(2.), px(2.)));
    assert!(!graph.ui.is_open());
    let row = graph.frame().under(topic, 3).unwrap().row;
    assert_eq!(graph.frame().selected, Some(row));

    graph.take(topic, main);
    let frame = graph.frame();
    assert_eq!(frame.dragged, Some(Grip::Branch("topic".into())));
    assert_eq!(frame.drop_row, Some(Row::Commit(0)));
    graph.let_go(main);
    assert!(graph.ui.has("Merge topic into main"));
    assert!(graph.frame().dragged.is_none());
    assert_eq!(graph.frame().selected, Some(row), "a drop selects nothing");
    graph.ui.press("escape");

    // On a commit without a branch, only the current one can be moved.
    let bare = graph.at(Row::Commit(2));
    graph.drag(topic, bare);
    assert!(!graph.ui.is_open());
    graph.drag(main, bare);
    assert!(graph.ui.is_open());
    graph.ui.press("escape");

    // Tags stay, Escape ends it, and so does letting go outside of the window.
    let tag = graph.label("v1");
    graph.drag(tag, main);
    assert!(!graph.ui.is_open());
    graph.take(topic, main);
    graph.ui.press("escape");
    assert!(graph.frame().dragged.is_none());
    graph.let_go(main);
    assert!(!graph.ui.is_open());
    graph.take(topic, main);
    graph.ui.move_to(main);
    assert!(graph.frame().dragged.is_none());
}

#[gpui_kit::test]
fn the_ring_is_for_the_keyboard(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = two_branches(&place);
    let mut graph = Graph::open(&place, &path, cx);
    let is_ringed = |graph: &mut Graph| {
        let focus = graph.view.read_with(graph.ui.cx, |view, cx| view.focus_handle(cx));
        graph.ui.with(|window, cx| gitgud_native::ui::is_ringed(&focus, window, cx))
    };
    graph.click(Row::Commit(1));
    assert!(!is_ringed(&mut graph), "the mouse put the focus there");
    graph.ui.press("down");
    assert!(is_ringed(&mut graph));
    let at = graph.at(Row::Commit(0));
    graph.ui.move_to(at);
    assert!(is_ringed(&mut graph), "the mouse only has to press to end it");
    graph.press_at(at, MouseButton::Right);
    assert!(graph.ui.is_open() && !is_ringed(&mut graph));
    graph.ui.press("escape");
    assert!(is_ringed(&mut graph), "a key closed the menu and brought the focus back");
    graph.press_at(at, MouseButton::Right);
    graph.click(Row::Commit(1));
    assert!(!graph.ui.is_open() && !is_ringed(&mut graph));
}

#[gpui_kit::test]
fn all_labels_unfold_under_the_mouse(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let long = "feature/a-name-that-is-far-too-long-for-the-column";
    git(&path, &["branch", long]);
    git(&path, &["tag", "v1"]);
    let mut graph = Graph::open(&place, &path, cx);
    let at = graph.label("main");
    graph.ui.move_to(at);
    let frame = graph.frame();
    let chips = frame.chips(Row::Commit(0)).to_vec();
    assert_eq!(chips.iter().map(|chip| chip.name.to_string()).collect::<Vec<_>>(), ["main", long, "v1"]);
    assert!(chips[2].left > px(frame.columns().refs as f32), "over the graph");
    // The way to the last one does not fold them.
    let last = frame.chip_bounds(Row::Commit(0), &chips[2]).center();
    graph.ui.move_to(last);
    assert_eq!(graph.frame().hover.unwrap().part, Part::Chip(2));
    let text = graph.at(Row::Commit(0));
    graph.ui.move_to(text);
    assert_eq!(graph.frame().chips(Row::Commit(0)).len(), 1);
}

/// However narrow the column is, a label that is cut says so.
#[gpui_kit::test]
fn labels_beside_head_are_cut_with_dots(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    git(&path, &["checkout", "-q", "--detach"]);
    let mut graph = Graph::open(&place, &path, cx);
    graph.ui.tab_to("Resize branch / tag column (arrow keys also work)");
    (0..10).for_each(|_| graph.ui.press("shift-right"));
    let mut seen = Vec::new();
    loop {
        let frame = graph.frame();
        let text = &frame.rows[0].1;
        let refs = px(frame.columns().refs as f32);
        for chip in &text.chips {
            assert_eq!(chip.is_cut, chip.text.text.ends_with('…'), "at {refs:?}");
            let end = chip.text_left() + chip.text.width();
            assert!(end <= chip.right() + px(0.01), "{} is cut hard at {refs:?}", chip.name);
            assert!(chip.right() <= refs - px(7.99), "{} at {refs:?}", chip.name);
        }
        let shown: Vec<_> = text.chips.iter().map(|chip| chip.text.text.to_string()).collect();
        let more = text.more.as_ref().map_or("", |(_, more)| more.text.as_ref()).to_owned();
        assert_eq!(more, if shown.len() == 2 { "" } else { "+1" });
        if seen.last() != Some(&shown) {
            seen.push(shown);
        }
        graph.ui.press("left");
        if px(graph.frame().columns().refs as f32) == refs {
            break;
        }
    }
    assert_eq!(seen[0], ["HEAD", "main"]);
    assert!(seen.contains(&vec!["HEAD".into(), "m…".into()]), "{seen:?}");
}

#[gpui_kit::test]
fn columns_are_made_wider_and_remembered(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let mut graph = Graph::open(&place, &path, cx);
    let name = "Resize branch / tag column (arrow keys also work)";
    let widths = |graph: &mut Graph| {
        let columns = graph.frame().columns();
        (columns.refs, columns.band)
    };
    let saved = |graph: &Graph| graph.ui.cx.read(|cx| memory::get("gg.graph.columns", cx));
    assert_eq!(widths(&mut graph), (140., 96.));
    let edge = graph.ui.find(name).bounds().center();
    graph.take(edge, edge + point(px(40.), px(200.)));
    assert_eq!(widths(&mut graph), (180., 96.));
    assert_eq!(saved(&graph), None, "not before the end");
    graph.let_go(edge + point(px(40.), px(200.)));
    assert_eq!(saved(&graph).unwrap(), serde_json::json!({ "ref": 180., "band": 96. }));

    graph.ui.tab_to(name);
    graph.ui.press("right");
    graph.ui.press("shift-left");
    assert_eq!(widths(&mut graph), (156., 96.));
    graph.ui.double_click("column-refs");
    assert_eq!(widths(&mut graph), (140., 96.));
    assert_eq!(saved(&graph), None);
}

#[gpui_kit::test]
fn commits_are_found(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.empty_repo("a");
    many_commits(&path, 2000);
    git(&path, &["reset", "-q", "--hard", "main"]);
    let id = |back: usize| Some(git(&path, &["rev-parse", &format!("main~{back}")]));
    let mut graph = Graph::open(&place, &path, cx);
    graph.repo.update(graph.ui.cx, |_, cx| cx.emit(RepoEvent::Find));
    graph.ui.wait(0);
    graph.ui.write("COMMIT 100");
    // `Commit 100` and `Commit 1000` to `Commit 1009`.
    graph.ui.wait(200);
    let view = graph.view.clone();
    until(graph.ui.cx, "they are found", move |cx| view.read_with(cx, |view, _| view.frame().top > 0.));
    assert!(graph.ui.has("1/11"));
    assert_eq!(graph.selected(), id(1999 - 1009));
    let row = graph.frame().row_bounds(Row::Commit(1999 - 1009));
    let middle = graph.frame().bounds.center().y;
    assert!((row.center().y - middle).abs() < px(30.), "it is in the middle");

    graph.ui.press("enter");
    assert_eq!(graph.selected(), id(1999 - 1008));
    graph.ui.press("shift-enter");
    graph.ui.press("shift-enter");
    assert!(graph.ui.has("11/11"));
    assert_eq!(graph.selected(), id(1999 - 100));
    graph.ui.click("Next match");
    assert_eq!(graph.selected(), id(1999 - 1009));

    // Another history: the numbers follow.
    commit(&path, "a.txt", "1", "Commit 100 again");
    graph.refresh();
    graph.ui.wait(0);
    assert!(graph.ui.has("2/12"));

    graph.ui.press("escape");
    assert!(!graph.ui.has("2/12"));
    graph.ui.press("home");
    assert_eq!(graph.selected(), id(0), "the keyboard is in the list again");
}

#[gpui_kit::test]
fn a_file_above_the_graph_is_searched_itself(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    write(&path, "a.txt", "changed");
    let mut graph = Graph::open(&place, &path, cx);
    let box_name = "Message, author, branch or SHA";
    let file = OpenFile { path: "a.txt".into(), side: Side::Unstaged };
    for (file, is_open) in [(Some(file), false), (None, true)] {
        graph.repo.update(graph.ui.cx, |repo, cx| repo.open_changed_file(file, cx));
        graph.repo.update(graph.ui.cx, |_, cx| cx.emit(RepoEvent::Find));
        assert_eq!(graph.ui.has(box_name), is_open);
    }
}

#[gpui_kit::test]
fn times_are_those_of_the_settings_and_of_now(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    git(&path, &["commit", "-q", "--allow-empty", "--date", "2001-09-10T12:00:00Z", "-m", "Old"]);
    let mut graph = Graph::open(&place, &path, cx);
    let model = graph.ui.cx.read(AppModel::get);
    // Settings that were not read cannot be changed.
    start(&mut graph);
    let time = |graph: &mut Graph, row: usize| {
        let text = graph.frame().rows[row].1.meta.as_ref().unwrap().1.text.to_string();
        text.strip_prefix("Test · ").unwrap().to_owned()
    };
    let (old, new) = (time(&mut graph, 0), time(&mut graph, 1));
    assert!(old.contains("2001") || old.contains("01"), "{old}");
    assert!(["just now", "1m ago"].contains(&new.as_str()), "{new}");

    // They get old while nobody does anything.
    let drawn = Rc::new(Cell::new(0));
    let of = drawn.clone();
    let _watching = graph.ui.cx.update(|cx| cx.observe(&graph.view, move |_, _| of.set(of.get() + 1)));
    graph.ui.wait(59_000);
    assert_eq!(drawn.get(), 0);
    graph.ui.wait(1500);
    assert_eq!(drawn.get(), 1);
    graph.ui.wait(60_500);
    assert_eq!(drawn.get(), 2);

    let set = |graph: &mut Graph, to: &str| {
        let to = to.to_owned();
        model.update(graph.ui.cx, |model, cx| model.change_settings(|ui| ui.display.author_date = to, cx));
    };
    set(&mut graph, "absolute");
    let whole = time(&mut graph, 0);
    assert!(whole.starts_with(&old) && whole.contains(':'), "{whole}");
    drawn.set(0);
    graph.ui.wait(200_000);
    assert_eq!(drawn.get(), 0, "a date does not get old");
    set(&mut graph, "relative");
    assert_eq!(time(&mut graph, 0), old);
}

#[gpui_kit::test]
fn a_commit_somebody_asks_for_comes_into_view(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.empty_repo("a");
    many_commits(&path, 2000);
    git(&path, &["reset", "-q", "--hard", "main"]);
    let far = git(&path, &["rev-parse", "main~1500"]);
    let mut graph = Graph::open(&place, &path, cx);
    graph.repo.update(graph.ui.cx, |repo, cx| repo.go_to_commit(&far, cx));
    let frame = graph.frame();
    assert_eq!(frame.selected, Some(Row::Commit(1500)));
    let top = middle(&frame, 1500);
    assert_eq!(frame.top, top);
    let near = git(&path, &["rev-parse", "main~1502"]);
    graph.repo.update(graph.ui.cx, |repo, cx| repo.go_to_commit(&near, cx));
    assert_eq!(graph.frame().top, top, "it is there already");
}

// ---- pictures ----

/// A PNG of one pixel.
const PIXEL: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00,
    0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00,
    0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xf8, 0xdf, 0xc0, 0xf0, 0x1f, 0x00, 0x06,
    0x80, 0x02, 0x7f, 0xcf, 0x12, 0x09, 0xf1, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42,
    0x60, 0x82,
];

/// From now on Ada has a picture and nobody else. Answers who was asked for.
fn pictures(cx: &mut TestAppContext) -> Rc<RefCell<Vec<String>>> {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let list = asked.clone();
    cx.update(|cx| {
        let load = move |of: PictureOf, cx: &mut App| {
            let PictureOf::Mail(email) = of else { panic!("{of:?}") };
            let picture =
                Image::from_bytes(ImageFormat::Png, PIXEL.to_vec()).to_image_data(cx.svg_renderer());
            let picture = picture.ok().filter(|_| email == "ada@example.com");
            list.borrow_mut().push(email.to_string());
            Task::ready(picture)
        };
        pictures::start(load, cx);
    });
    asked
}

fn by(path: &str, author: &str, subject: &str) {
    git(path, &["commit", "-q", "--allow-empty", "--author", author, "-m", subject]);
}

/// Reads the settings, which also say whether pictures are wanted.
fn start(graph: &mut Graph) {
    let model = graph.ui.cx.read(AppModel::get);
    model.update(graph.ui.cx, |model, cx| model.start(cx));
}

#[gpui_kit::test]
fn authors_have_their_pictures(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    by(&path, "Ada <Ada@Example.com>", "One");
    by(&path, "Ada <ada@example.com>", "Two");
    by(&path, "Nobody <>", "Three");
    let asked = pictures(cx);
    let mut graph = Graph::open(&place, &path, cx);
    start(&mut graph);
    graph.ui.wait(50);
    assert!(asked.borrow().is_empty(), "not before the list stands still");
    graph.ui.wait(100);
    assert_eq!(*asked.borrow(), ["ada@example.com", "test@example.com"]);
    let shown: Vec<_> = graph.frame().band.dots.iter().map(|dot| dot.picture).collect();
    assert_eq!(shown, [false, true, true, false]);
    by(&path, "Ada <ada@example.com>", "Four");
    graph.refresh();
    graph.ui.wait(200);
    assert_eq!(asked.borrow().len(), 2, "once is enough, also when there is none");
}

#[gpui_kit::test]
fn nobody_is_asked_for_pictures_that_are_not_wanted(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let asked = pictures(cx);
    std::fs::create_dir_all(place.path("config")).unwrap();
    std::fs::write(place.path("config/settings.toml"), "[ui.display]\ngraph_avatars = false\n").unwrap();
    let model = place.model(cx);
    model.update(cx, |model, cx| model.start(cx));
    until(cx, "the settings are read", |cx| cx.read(|cx| !settings(cx).display.graph_avatars));
    let repo = open(&model, &path, cx);
    let of = repo.clone();
    let (mut ui, view) = Ui::open(cx, |window, cx| GraphView::new(&of, window, cx));
    ui.wait(300);
    assert_eq!(view.read_with(ui.cx, |view, _| view.frame().band.dots.len()), 1);
    assert!(asked.borrow().is_empty());
}

/// Commits of so many people, and pictures that take ten seconds. Answers who
/// was asked for.
fn many_people(path: &str, count: usize, cx: &mut TestAppContext) -> Rc<RefCell<Vec<String>>> {
    for at in 0..count {
        by(path, &format!("P{at} <p{at}@example.com>"), "One of many");
    }
    let asked = Rc::new(RefCell::new(Vec::new()));
    let list = asked.clone();
    cx.update(|cx| {
        let load = move |of: PictureOf, cx: &mut App| {
            let PictureOf::Mail(email) = of else { panic!("{of:?}") };
            list.borrow_mut().push(email.to_string());
            let answer = cx.background_executor().timer(Duration::from_secs(10));
            cx.background_executor().spawn(async move {
                answer.await;
                None
            })
        };
        pictures::start(load, cx);
    });
    asked
}

#[gpui_kit::test]
fn only_a_few_pictures_are_asked_for_at_once(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.empty_repo("a");
    let asked = many_people(&path, 13, cx);
    let mut graph = Graph::open(&place, &path, cx);
    start(&mut graph);
    for expected in [6, 12, 13, 13] {
        graph.ui.wait(150);
        assert_eq!(asked.borrow().len(), expected);
        graph.ui.wait(10_000);
    }
}

#[gpui_kit::test]
fn nobody_is_asked_any_more_when_pictures_are_switched_off(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.empty_repo("a");
    let asked = many_people(&path, 13, cx);
    let mut graph = Graph::open(&place, &path, cx);
    let model = graph.ui.cx.read(AppModel::get);
    let set = |graph: &mut Graph, wanted: bool| {
        model.update(graph.ui.cx, |model, cx| {
            model.change_settings(|ui| ui.display.graph_avatars = wanted, cx)
        });
    };
    start(&mut graph);
    // While the list has not stood still for long enough.
    graph.ui.wait(50);
    set(&mut graph, false);
    graph.ui.wait(1000);
    assert_eq!(asked.borrow().len(), 0);
    // While most of them wait for the first.
    set(&mut graph, true);
    graph.ui.wait(150);
    assert_eq!(asked.borrow().len(), 6);
    set(&mut graph, false);
    graph.ui.wait(60_000);
    assert_eq!(asked.borrow().len(), 6);
    set(&mut graph, true);
    graph.ui.wait(150);
    assert_eq!(asked.borrow().len(), 12, "the rest is still to come");

    // Off and on again, such as by two profiles, just before they answer.
    graph.ui.wait(9930);
    set(&mut graph, false);
    set(&mut graph, true);
    graph.ui.wait(90);
    assert_eq!(asked.borrow().len(), 12, "who waited has to be seen again");
    graph.ui.wait(100);
    assert_eq!(asked.borrow().len(), 13);
}

#[gpui_kit::test]
fn nobody_is_asked_before_the_settings_are_read(cx: &mut TestAppContext) {
    use std::os::windows::fs::OpenOptionsExt as _;
    let place = Place::new(cx);
    let path = place.repo("a");
    let asked = pictures(cx);
    std::fs::create_dir_all(place.path("config")).unwrap();
    let file = place.path("config/settings.toml");
    std::fs::write(&file, "[ui]\nlocale = \"en\"\n").unwrap();
    let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
    let mut graph = Graph::open(&place, &path, cx);
    graph.ui.wait(300);
    start(&mut graph);
    graph.ui.wait(300);
    let model = graph.ui.cx.read(AppModel::get);
    assert!(!model.read_with(graph.ui.cx, |model, _| model.has_settings()));
    assert!(asked.borrow().is_empty(), "perhaps the user has forbidden it");

    drop(lock);
    graph.ui.wait(6000);
    until(graph.ui.cx, "the settings are read", |cx| model.read_with(cx, |model, _| model.has_settings()));
    graph.ui.wait(0);
    graph.ui.wait(200);
    assert_eq!(asked.borrow().len(), 1);
}
