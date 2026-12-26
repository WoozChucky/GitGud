//! The sidebar in the whole window, with a real core and a real repository.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use common::place::{commit, git, until, wait, write, Place};
use common::Ui;
use gitgud_native::app::{AppModel, Data, DraggedRef, Grip, RepoEvent, RepoState};
use gitgud_native::hosting::pulls::PullsPanel;
use gitgud_native::memory;
use gitgud_native::shell::{self, Shell};
use gitgud_native::sidebar::SidebarView;
use gpui_kit::test::{ElementSnapshot, TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    point, px, App, AppContext as _, Entity, InputEvent as _, KeyDownEvent, Keystroke, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, ScrollDelta,
    TestAppContext, Window,
};
use gud_git::ops::status::StatusEntry;
use gud_git::{BranchInfo, RemoteBranchInfo, RemoteInfo, StatusReport, TagInfo};
use gud_store::{Session, SessionTab};

/// The whole window with this repository in front.
fn start<'a>(place: &Place, path: &str, cx: &'a mut TestAppContext) -> (Ui<'a>, Entity<RepoState>) {
    let model = place.model(cx);
    let core = model.read_with(cx, |model, _| model.bridge().core().clone());
    let session = Session {
        tabs: vec![SessionTab { path: path.into(), alias: None, parent: None }],
        active: Some(path.into()),
    };
    core.set_session(session, core.list_profiles().unwrap().active).unwrap();
    let of = model.clone();
    let (mut ui, _) = Ui::open(cx, |window, cx| Shell::new(&of, window, cx));
    ui.cx.update(shell::init);
    ui.with(|_, cx| model.update(cx, |model, cx| model.start(cx)));
    until(ui.cx, "it is read", |cx| {
        model.read_with(cx, |model, cx| {
            let data = model.active().map(|repo| repo.read(cx).data());
            data.is_some_and(|data| {
                data.submodules.is_some() && data.remotes.is_some() && data.graph.is_some()
            })
        })
    });
    let repo = model.read_with(ui.cx, |model, _| model.active().cloned().unwrap());
    ui.with(|_, _| ());
    // What the core says about the servers comes last.
    for _ in 0..400 {
        if ui.has("Connect Jira or Trello") {
            break;
        }
        wait(ui.cx, 5);
    }
    (ui, repo)
}

/// One of everything, and a folder that serves as the remote.
fn full(place: &Place) -> (String, String) {
    let path = place.repo("shop");
    let first = git(&path, &["rev-parse", "HEAD"]);
    git(&path, &["tag", "light"]);
    git(&path, &["tag", "-a", "v1", "-m", "The first"]);
    commit(&path, "a.txt", "two\n", "Second");
    for branch in ["feat/a", "feat/ui/b", "side"] {
        git(&path, &["branch", branch]);
    }
    let bare = place.path("shop.git");
    git(&path, &["init", "-q", "--bare", "-b", "main", &bare]);
    git(&path, &["remote", "add", "origin", &bare]);
    git(&path, &["push", "-q", "-u", "origin", "main"]);
    git(&path, &["push", "-q", "origin", "feat/a", "side:feat/topic"]);
    write(&path, "a.txt", "stashed\n");
    git(&path, &["stash", "push", "-q", "-m", "my work"]);
    let other = place.path("shop-other");
    git(&path, &["worktree", "add", "-q", "-b", "elsewhere", &other]);
    (path, first)
}

fn lines(ui: &mut Ui) -> Vec<ElementSnapshot> {
    ui.with(|window, _| window.within("sidebar-sections").find_all_by_role(Role::TreeItem))
}

/// Each line as text, as deep as it is.
fn shown(ui: &mut Ui) -> Vec<String> {
    let text = |line: ElementSnapshot| {
        let fold = line.expanded().map_or("", |open| if open { "▾" } else { "▸" });
        let more = line.description().map(|text| format!(" ({text})")).unwrap_or_default();
        format!("{fold}{}{more}", line.label().unwrap())
    };
    lines(ui).into_iter().map(text).collect()
}

fn at(ui: &mut Ui, id: &str) -> gpui_kit::Point<gpui_kit::Pixels> {
    let id = id.to_owned();
    let found = ui.with(|window, _| window.within("sidebar-sections").try_find(id.clone()));
    found.unwrap_or_else(|| panic!("no {id} in {:?}", shown(ui))).bounds().center()
}

fn has(ui: &mut Ui, id: &str) -> bool {
    let id = id.to_owned();
    ui.with(|window, _| window.within("sidebar-sections").try_find(id).is_some())
}

fn click(ui: &mut Ui, id: &str) {
    let at = at(ui, id);
    ui.click_at(at);
}

fn double_click(ui: &mut Ui, id: &str) {
    let id = id.to_owned();
    ui.with(|window, cx| window.within("sidebar-sections").double_click(id, cx));
}

fn right_click(ui: &mut Ui, id: &str) {
    let at = at(ui, id);
    ui.move_to(at);
    ui.with(|window, cx| window.pointer_down(at, MouseButton::Right, cx));
    ui.with(|window, cx| window.pointer_up(at, MouseButton::Right, cx));
}

/// Waits until the lists of the repository say so.
fn wait_for(ui: &mut Ui, repo: &Entity<RepoState>, what: &str, done: impl Fn(&RepoState) -> bool) {
    until(ui.cx, what, |cx| repo.read_with(cx, |repo, _| done(repo)));
    ui.with(|_, _| ());
}

fn current(repo: &RepoState) -> Option<&str> {
    repo.data().branches.as_ref()?.iter().find(|branch| branch.is_current).map(|branch| branch.name.as_str())
}

#[gpui_kit::test]
fn everything_in_a_repository_is_listed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, _) = full(&place);
    let (mut ui, repo) = start(&place, &path, cx);
    assert_eq!(
        shown(&mut ui),
        [
            "▾Branches (5)",
            "elsewhere (local)",
            "main",
            "side (local)",
            "▾feat (0)".trim_end_matches(" (0)"),
            "a (local)",
            "▾ui",
            "b (local)",
            "▾Remotes (3)",
            "▾origin (3)",
            "main",
            "▾feat",
            "a",
            "topic",
            "▾Stashes (1)",
            "my work",
            "▸Tags (2)",
            "▸Worktrees (2)",
            "▸Pull requests",
        ]
    );
    assert_eq!(ui.find("Branches").role(), Some(Role::TreeItem));

    // What is open is remembered for this repository.
    click(&mut ui, "head:tags");
    click(&mut ui, "head:branches");
    click(&mut ui, "head:remote");
    click(&mut ui, "head:worktrees");
    assert_eq!(
        shown(&mut ui),
        [
            "▸Branches (5)",
            "▸Remotes (3)",
            "▾Stashes (1)",
            "my work",
            "▾Tags (2)",
            "light",
            "v1",
            "▾Worktrees (2)",
            "main (main)",
            "elsewhere (shop-other)",
            "▸Pull requests",
        ]
    );
    let path = repo.read_with(ui.cx, |repo, _| repo.path().to_owned());
    let kept = ui.with(|_, cx| memory::get(&format!("gg.sections.{path}"), cx)).unwrap();
    assert_eq!(kept, serde_json::json!(["stashes", "tags", "worktrees"]));
}

#[gpui_kit::test]
fn a_new_repository_starts_with_what_was_open_before(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    std::fs::create_dir_all(place.path("config")).unwrap();
    let kept = serde_json::json!({ "version": 1, "values": { "gg.sections": ["tags"], "gg.folders.x": [] } });
    std::fs::write(place.path("config/ui-state.json"), kept.to_string()).unwrap();
    let (mut ui, _) = start(&place, &path, cx);
    let shown = shown(&mut ui);
    assert!(shown.contains(&"▸Branches (1)".into()) && shown.contains(&"▾Tags (0)".into()), "{shown:?}");
}

#[gpui_kit::test]
fn folders_close_with_every_click(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, _) = full(&place);
    let (mut ui, _) = start(&place, &path, cx);
    click(&mut ui, "folder::feat");
    let closed = shown(&mut ui);
    assert!(closed.contains(&"▸feat (2)".into()) && !closed.contains(&"a (local)".into()), "{closed:?}");
    assert!(closed.contains(&"▾feat".into()), "that of the remote is another one");
    // The two clicks of a double click are two clicks.
    double_click(&mut ui, "folder::feat");
    assert_eq!(shown(&mut ui), closed);
    click(&mut ui, "remote:origin");
    assert!(shown(&mut ui).contains(&"▸origin (3)".into()));
    assert!(!has(&mut ui, "remote-branch:origin/main"));
}

#[gpui_kit::test]
fn a_filter_finds_in_all_sections(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, _) = full(&place);
    let (mut ui, _) = start(&place, &path, cx);
    let before = shown(&mut ui);
    click(&mut ui, "folder::feat");
    ui.press("ctrl-alt-f");
    assert_eq!(ui.focused(), ["Filter branches, tags, stashes…"]);
    ui.write(" FEAT/");
    assert_eq!(
        shown(&mut ui),
        [
            "▾Branches (2)",
            "▾feat",
            "a (local)",
            "▾ui",
            "b (local)",
            "▾Remotes (2)",
            "▾origin (2)",
            "▾feat",
            "a",
            "topic",
        ]
    );
    click(&mut ui, "folder::feat");
    assert!(shown(&mut ui).contains(&"a (local)".into()), "all that is found shows");

    ui.press("ctrl-alt-f");
    // Not "v1": worktrees are found by their path too, and a temporary folder can
    // have that in its name.
    ui.write("light");
    assert_eq!(shown(&mut ui), ["▾Tags (1)", "light"], "the shortcut selected what was there");
    ui.press("ctrl-alt-f");
    ui.write("nothing like it");
    assert!(shown(&mut ui).is_empty() && ui.has("Filter branches, tags, stashes…"));

    ui.press("escape");
    assert_eq!(ui.focused(), ["Repository"], "the lines have the focus");
    let after = shown(&mut ui);
    assert!(after.contains(&"▸feat (2)".into()), "closed as before: {after:?}");
    click(&mut ui, "folder::feat");
    assert_eq!(shown(&mut ui), before);

    ui.press("ctrl-alt-f");
    ui.write("side");
    ui.click("Clear filter");
    assert_eq!(shown(&mut ui), before);
    assert_eq!(ui.focused(), ["Filter branches, tags, stashes…"]);
    assert!(!ui.has("Clear filter"));
}

#[gpui_kit::test]
fn the_shortcut_of_the_filter_is_heard_once(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, repo) = start(&place, &path, cx);
    let heard = Rc::new(Cell::new(0));
    let count = heard.clone();
    let _hearing = ui.cx.update(|cx| {
        cx.subscribe(&repo, move |_, event: &RepoEvent, _| {
            assert_eq!(*event, RepoEvent::Filter);
            count.set(count.get() + 1);
        })
    });
    ui.press("ctrl-alt-f");
    assert_eq!(heard.take(), 1);
    ui.press("ctrl-alt-f");
    assert_eq!(heard.take(), 1, "also from the filter itself");
    ui.click("Notifications");
    ui.press("ctrl-alt-f");
    assert_eq!(heard.take(), 0, "the list of the bell covers it");
}

#[gpui_kit::test]
fn a_click_shows_where_it_is(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, first) = full(&place);
    let (mut ui, repo) = start(&place, &path, cx);
    let revealed = Rc::new(RefCell::new(Vec::new()));
    let seen = revealed.clone();
    let _events = ui.cx.update(|cx| {
        cx.subscribe(&repo, move |_, event: &RepoEvent, _| {
            if let RepoEvent::Reveal(oid) = event {
                seen.borrow_mut().push(oid.clone());
            }
        })
    });
    click(&mut ui, "head:tags");
    let second = git(&path, &["rev-parse", "HEAD"]);
    for (id, oid) in [("branch:side", &second), ("tag:v1", &first), ("tag:light", &first)] {
        click(&mut ui, id);
        assert_eq!(revealed.borrow_mut().pop().as_ref(), Some(oid), "{id}");
        let selected = repo.read_with(ui.cx, |repo, _| repo.view().commit().map(str::to_owned));
        assert_eq!(selected.as_ref(), Some(oid), "{id}");
    }
    assert!(revealed.borrow().is_empty());
    assert_eq!(repo.read_with(ui.cx, |repo, _| current(repo).map(str::to_owned)).as_deref(), Some("main"));
}

#[gpui_kit::test]
fn a_commit_that_is_not_in_the_graph_is_told(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, _) = full(&place);
    git(&path, &["switch", "-q", "side"]);
    commit(&path, "b.txt", "one\n", "On the side");
    git(&path, &["switch", "-q", "main"]);
    let (mut ui, repo) = start(&place, &path, cx);
    ui.with(|_, cx| repo.update(cx, |repo, cx| repo.set_hidden(&["side"], true, cx)));
    wait_for(&mut ui, &repo, "it is not in the graph", |repo| {
        repo.data().history.as_ref().unwrap().len() == 2
    });
    click(&mut ui, "branch:side");
    let said = "That commit is not in the graph. Its branch may be hidden.";
    // It waits for what is still being read.
    for _ in 0..400 {
        if ui.has(said) {
            break;
        }
        wait(ui.cx, 5);
    }
    assert!(ui.has(said));
    assert_eq!(repo.read_with(ui.cx, |repo, _| repo.view().commit().map(str::to_owned)), None);
}

#[gpui_kit::test]
fn two_clicks_check_out(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, _) = full(&place);
    let (mut ui, repo) = start(&place, &path, cx);
    double_click(&mut ui, "branch:side");
    wait_for(&mut ui, &repo, "side is checked out", |repo| current(repo) == Some("side"));
    assert_eq!(ui.with(|window, _| window.find_by_label("side")).selected(), Some(true));

    double_click(&mut ui, "remote-branch:origin/feat/topic");
    wait_for(&mut ui, &repo, "a branch follows it", |repo| current(repo) == Some("feat/topic"));
    assert_eq!(git(&path, &["rev-parse", "--abbrev-ref", "@{u}"]), "origin/feat/topic");
    assert_eq!(git(&path, &["reflog", "-3", "--format=%gs", "HEAD"]).matches("to side").count(), 1);
}

#[gpui_kit::test]
fn the_menus_work(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, _) = full(&place);
    let (mut ui, repo) = start(&place, &path, cx);

    right_click(&mut ui, "branch:side");
    assert!(ui.has("Check out side") && ui.has("Set upstream"));
    ui.press("escape");
    assert!(!ui.is_open());
    assert_eq!(ui.focused(), ["Repository"], "the focus is back");

    // From the button at the end of the line, which also closes it.
    let row = at(&mut ui, "branch:side");
    ui.move_to(row);
    let more = ui.with(|window, _| window.within("branch:side").find("more")).bounds().center();
    ui.click_at(more);
    assert!(ui.is_open());
    ui.click_at(more);
    assert!(!ui.is_open());

    // Hidden, one and a whole folder, and shown again.
    ui.move_to(row);
    ui.click("Hide in graph");
    let hidden = |ui: &mut Ui| repo.read_with(ui.cx, |repo, _| repo.view().hidden().to_vec());
    assert_eq!(hidden(&mut ui), ["side"]);
    right_click(&mut ui, "folder::feat");
    ui.click("Hide folder in graph");
    let mut all = hidden(&mut ui);
    all.sort();
    assert_eq!(all, ["feat/a", "feat/ui/b", "side"]);
    right_click(&mut ui, "folder::feat");
    ui.click("Show folder in graph");
    assert_eq!(hidden(&mut ui), ["side"]);

    // Something that asks first.
    right_click(&mut ui, "branch:side");
    let delete = labels(&mut ui).into_iter().find(|label| label.starts_with("Delete")).unwrap();
    ui.click(&delete);
    assert!(ui.is_open());
    ui.press("escape");
    assert_eq!(git(&path, &["branch", "--list", "side"]).trim(), "side");

    // Only what Git knows as a remote has a menu.
    right_click(&mut ui, "remote:origin");
    assert!(ui.has("Fetch origin"));
    ui.press("escape");
}

fn labels(ui: &mut Ui) -> Vec<String> {
    ui.elements().iter().filter_map(|element| element.label().map(str::to_owned)).collect()
}

#[gpui_kit::test]
fn a_stash_is_taken_out_with_its_button(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, _) = full(&place);
    let (mut ui, repo) = start(&place, &path, cx);
    let stash = git(&path, &["rev-parse", "stash@{0}"]);
    let row = at(&mut ui, &format!("stash:{stash}"));
    double_click(&mut ui, &format!("stash:{stash}"));
    assert_eq!(git(&path, &["stash", "list"]).lines().count(), 1, "a click does nothing");
    ui.move_to(row);
    ui.click("Pop (apply and delete)");
    wait_for(&mut ui, &repo, "it is gone", |repo| {
        repo.data().stashes.as_ref().is_some_and(|list| list.is_empty())
    });
    assert_eq!(std::fs::read_to_string(place.path("shop/a.txt")).unwrap(), "stashed\n");
    assert!(ui.has("Stashes"));
}

#[gpui_kit::test]
fn another_worktree_opens_in_a_tab(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, _) = full(&place);
    let (mut ui, _) = start(&place, &path, cx);
    click(&mut ui, "head:worktrees");
    let other = lines(&mut ui).into_iter().find(|line| line.description() == Some("shop-other")).unwrap();
    let own = lines(&mut ui).into_iter().find(|line| line.description() == Some("main")).unwrap();
    assert_eq!((own.selected(), other.selected()), (Some(true), None));
    ui.click_at(other.bounds().center());
    ui.press("enter");
    let model = ui.with(|_, cx| AppModel::get(cx));
    until(ui.cx, "it is open", |cx| {
        model.read_with(cx, |model, _| model.tabs().active().is_some_and(|path| path.ends_with("shop-other")))
    });
}

#[gpui_kit::test]
fn the_keyboard_goes_through_all_lines(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, _) = full(&place);
    let (mut ui, repo) = start(&place, &path, cx);
    ui.press("ctrl-alt-f");
    ui.press("down");
    assert_eq!(ui.focused(), ["Repository"]);
    ui.press("space"); // closes Branches
    assert!(shown(&mut ui).starts_with(&["▸Branches (5)".into(), "▾Remotes (3)".into()]));
    ui.press("right"); // and opens it again
    ui.press("right"); // into it
    ui.press("down");
    ui.press("down");
    ui.press("space");
    let side = git(&path, &["rev-parse", "side"]);
    assert_eq!(repo.read_with(ui.cx, |repo, _| repo.view().commit().map(str::to_owned)), Some(side));
    ui.press("enter");
    wait_for(&mut ui, &repo, "side is checked out", |repo| current(repo) == Some("side"));

    // The menu key, and the keyboard is in the same line after it.
    ui.press("down");
    ui.press("menu");
    ui.click("Hide folder in graph");
    assert_eq!(repo.read_with(ui.cx, |repo, _| repo.view().hidden().len()), 2);
    ui.press("left"); // closes the folder it is in
    assert!(shown(&mut ui).contains(&"▸feat (2)".into()));
    ui.press("left"); // to the heading
    ui.press("left");
    assert!(shown(&mut ui).starts_with(&["▸Branches (5)".into()]));

    // Tab goes on to what the line can do, and then away.
    ui.press("tab");
    assert!(ui.focused().contains(&"Create branch".into()));
    ui.press("shift-tab");
    assert_eq!(ui.focused(), ["Repository"]);
    ui.press("end");
    ui.press("enter");
    assert!(shown(&mut ui).contains(&"▾Pull requests".into()));
}

#[gpui_kit::test]
fn a_branch_is_dropped_on_another(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, _) = full(&place);
    let (mut ui, repo) = start(&place, &path, cx);
    let (main, side) = (at(&mut ui, "branch:main"), at(&mut ui, "branch:side"));
    ui.with(|window, cx| window.drag(side, main, cx));
    assert!(ui.is_open(), "it asks what to do");
    let labels = labels(&mut ui);
    assert!(labels.iter().any(|label| label.contains("side into main")), "{labels:?}");
    ui.press("escape");
    let commit = repo.read_with(ui.cx, |repo, _| repo.view().commit().map(str::to_owned));
    assert_eq!(commit, None, "that was no click");
    // Nothing can be done with a branch and itself.
    ui.with(|window, cx| window.drag(side, side + point(px(20.), px(4.)), cx));
    assert!(!ui.is_open());
}

fn branch(name: String) -> BranchInfo {
    BranchInfo {
        name,
        oid: "1".repeat(40),
        upstream: None,
        ahead: 0,
        behind: 0,
        is_current: false,
        subject: String::new(),
    }
}

/// Changes some of the lists, as if the repository had been read again.
fn change(repo: &Entity<RepoState>, cx: &mut App, change: impl FnOnce(&mut Data)) {
    repo.update(cx, |repo, cx| {
        let mut data = repo.data().clone();
        change(&mut data);
        repo.set_data(data, cx);
    });
}

fn branches(names: impl Iterator<Item = String>) -> Option<Arc<Vec<BranchInfo>>> {
    Some(Arc::new(names.map(branch).collect()))
}

fn put(ui: &mut Ui, repo: &Entity<RepoState>, names: impl Iterator<Item = String>) {
    let branches = branches(names);
    ui.with(|_, cx| change(repo, cx, |data| data.branches = branches));
}

fn tag(name: &str) -> TagInfo {
    TagInfo {
        name: name.into(),
        annotated: false,
        oid: "1".repeat(40),
        subject: String::new(),
        date: String::new(),
    }
}

/// How many times something has changed in it.
fn count_changes(ui: &mut Ui, view: &Entity<SidebarView>) -> (Rc<Cell<usize>>, gpui_kit::Subscription) {
    let changes = Rc::new(Cell::new(0));
    let count = changes.clone();
    let counting = ui.cx.update(|cx| cx.observe(view, move |_, _| count.set(count.get() + 1)));
    (changes, counting)
}

/// Turns the wheel over the lines.
fn scroll(ui: &mut Ui, y: f32) {
    ui.with(|window, cx| {
        window.scroll("sidebar-sections", ScrollDelta::Pixels(point(px(0.), px(y))), cx);
    });
}

#[gpui_kit::test]
fn of_very_many_branches_only_those_in_view_are_made(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, repo) = start(&place, &path, cx);
    put(&mut ui, &repo, (0..10_000).map(|at| format!("team-{}/b-{at:05}", at / 100)));
    let made = lines(&mut ui).len();
    assert!((20..60).contains(&made), "{made}");

    scroll(&mut ui, -100_000.);
    let there = lines(&mut ui);
    assert!(there.len() < 60);
    let list = ui.with(|window, _| window.find("sidebar-sections")).bounds();
    let head = there.iter().find(|line| line.label() == Some("Branches")).expect("the heading stays");
    assert_eq!(head.bounds().top(), list.top());

    // Something new above does not move what is looked at.
    let line = there.iter().find(|line| line.bounds().top() > list.center().y).unwrap();
    let (name, y) = (line.label().unwrap().to_owned(), line.bounds().top());
    put(
        &mut ui,
        &repo,
        (0..10_050_usize).map(|at| match at.checked_sub(50) {
            Some(at) => format!("team-{}/b-{at:05}", at / 100),
            None => format!("new-{at}"),
        }),
    );
    assert_eq!(ui.find(&name).bounds().top(), y);

    // Closed from where it stays, the heading is still under the mouse.
    ui.click("Branches");
    assert_eq!(ui.find("Branches").bounds().top(), list.top());
    assert!(ui.has("Remotes"));
    ui.press("right");
    ui.press("end");
    assert!(ui.has("Pull requests"));
    ui.press("home");
    assert_eq!(ui.find("Branches").bounds().top(), list.top());
    assert!(ui.has("new-3"));
}

#[gpui_kit::test]
fn of_very_many_upstreams_only_those_in_view_are_made(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    git(&path, &["branch", "side"]);
    let (mut ui, repo) = start(&place, &path, cx);
    let upstream = |at: usize| RemoteBranchInfo {
        name: format!("b-{at:05}"),
        oid: "1".repeat(40),
        remote: "origin".into(),
        subject: String::new(),
    };
    let list = Some(Arc::new((0..10_000).map(upstream).collect::<Vec<_>>()));
    ui.with(|_, cx| change(&repo, cx, |data| data.remote_branches = list));
    right_click(&mut ui, "branch:side");
    let more = ui.find("Set upstream").bounds().center();
    ui.move_to(more);
    let mut made = || ui.with(|window, _| window.within("flyout").find_all_by_role(Role::MenuItem));
    let first = made();
    assert!((10..40).contains(&first.len()), "{}", first.len());
    assert_eq!(first[0].label(), Some("origin/b-00000"));
    ui.press("right");
    ui.press("up");
    let mut made = || ui.with(|window, _| window.within("flyout").find_all_by_role(Role::MenuItem));
    let last = made();
    assert!((10..40).contains(&last.len()), "{}", last.len());
    assert_eq!(last.last().unwrap().label(), Some("origin/b-09999"));
}

#[gpui_kit::test]
fn it_is_drawn_again_only_when_something_in_it_changed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, repo) = start(&place, &path, cx);
    let view = ui.with(|window, cx| cx.new(|cx| SidebarView::new(&repo, window, cx)));
    // It is drawn again when the core has said so, however long that takes.
    until(ui.cx, "it knows the servers", |cx| view.read_with(cx, |view, _| view.knows_servers()));
    let (drawn, _counting) = count_changes(&mut ui, &view);

    ui.with(|_, cx| {
        repo.update(cx, |repo, cx| {
            let commit = repo.data().graph.as_ref().unwrap().rows[0].oid.clone();
            repo.select(Some(commit), cx);
            let data = Data { conflicts: Arc::default(), graph: None, ..repo.data().clone() };
            repo.set_data(data, cx);
        });
    });
    assert_eq!(drawn.get(), 0, "the graph is none of its business");
    put(&mut ui, &repo, ["new".to_owned()].into_iter());
    assert_eq!(drawn.get(), 1);

    // Only whether something changed in the folder counts, not what.
    let mut files = |names: &[&str]| {
        let entries = names.iter().map(|path| StatusEntry::Untracked { path: path.to_string() }).collect();
        ui.with(|_, cx| {
            change(&repo, cx, |data| {
                let status = StatusReport { entries, ..data.status.as_deref().unwrap().clone() };
                data.status = Some(Arc::new(status));
            });
        });
        drawn.take()
    };
    assert_eq!(files(&["a"]), 2, "one of before");
    assert_eq!(files(&["a", "b"]), 0);
    assert_eq!(files(&["c"]), 0);
    assert_eq!(files(&[]), 1);
}

#[gpui_kit::test]
fn the_end_can_be_seen(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, _) = full(&place);
    let (mut ui, _) = start(&place, &path, cx);
    for id in ["head:tags", "head:pulls", "head:worktrees"] {
        click(&mut ui, id);
    }
    let list = ui.with(|window, _| window.find("sidebar-sections")).bounds();
    ui.move_to(list.center());
    scroll(&mut ui, -9000.);
    let last = ui.find("Connect Jira or Trello").bounds();
    assert_eq!(list.bottom() - last.bottom(), px(8. + 12.));
    assert_eq!(last.size.height, px(26.), "as high as on the web page");
}

#[gpui_kit::test]
fn sections_for_servers_depend_on_where_the_repository_is(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    git(&path, &["remote", "add", "origin", "https://github.com/example/shop.git"]);
    let (mut ui, repo) = start(&place, &path, cx);
    assert!(ui.has("GitHub issues") && !ui.has("Jira"));
    assert!(shown(&mut ui).contains(&"▾origin (0)".into()), "a remote without branches is there");
    click(&mut ui, "head:issues");
    assert!(shown(&mut ui).contains(&"▾GitHub issues".into()));

    // Another address, another server.
    git(&path, &["remote", "set-url", "origin", "https://bitbucket.org/example/shop.git"]);
    let model = ui.with(|_, cx| AppModel::get(cx));
    ui.with(|_, cx| model.update(cx, |model, cx| model.refresh_active(cx)));
    wait_for(&mut ui, &repo, "the address is read", |repo| {
        repo.data()
            .remotes
            .as_ref()
            .is_some_and(|list| list.iter().all(|remote| remote.url.contains("bitbucket")))
    });
    for _ in 0..400 {
        if !ui.has("GitHub issues") {
            return;
        }
        wait(ui.cx, 5);
    }
    panic!("Bitbucket has no issues");
}

#[gpui_kit::test]
fn a_submodule_opens_in_a_tab(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, lib) = (place.repo("shop"), place.repo("lib"));
    git(&path, &["-c", "protocol.file.allow=always", "submodule", "add", "-q", &lib, "libs/tool"]);
    git(&path, &["commit", "-q", "-m", "Add it"]);
    let (mut ui, _) = start(&place, &path, cx);
    assert!(shown(&mut ui).contains(&"▸Submodules (1)".into()));
    click(&mut ui, "head:submodules");
    double_click(&mut ui, "submodule:libs/tool");
    let model = ui.with(|_, cx| AppModel::get(cx));
    until(ui.cx, "it is open", |cx| {
        let active = |model: &AppModel, _: &_| model.tabs().active().map(|path| path.replace('\\', "/"));
        model.read_with(cx, active).is_some_and(|path| path.ends_with("libs/tool"))
    });
}

#[gpui_kit::test]
fn two_changes_before_a_picture_move_nothing(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, repo) = start(&place, &path, cx);
    let many = |new: usize| {
        let new = (0..new).map(|at| format!("a-new-{at:03}"));
        branches(new.chain((0..500).map(|at| format!("b-{at:05}"))))
    };
    ui.with(|_, cx| change(&repo, cx, |data| data.branches = many(0)));
    scroll(&mut ui, -6000.);
    let list = ui.with(|window, _| window.find("sidebar-sections")).bounds();
    let there = lines(&mut ui);
    let line = there.iter().find(|line| line.bounds().top() > list.center().y).unwrap();
    let (name, y) = (line.label().unwrap().to_owned(), line.bounds().top());

    // As after a fetch: first the branches, then the rest.
    let (new, of) = (many(50), repo.clone());
    ui.with(|_, cx| {
        change(&repo, cx, |data| data.branches = new);
        cx.defer(move |cx| change(&of, cx, |data| data.tags = Some(Arc::new(vec![tag("v2")]))));
    });
    assert!(ui.has(&name), "{:?}", shown(&mut ui));
    assert_eq!(ui.find(&name).bounds().top(), y);

    // Where the keyboard goes to is not lost either.
    click(&mut ui, &format!("branch:{name}"));
    let end = KeyDownEvent {
        keystroke: Keystroke::parse("end").unwrap(),
        is_held: false,
        prefer_character_input: false,
    };
    ui.with(|window, cx| {
        window.dispatch_event(end.to_platform_input(), cx);
        change(&repo, cx, |data| data.tags = Some(Arc::new(vec![tag("v2"), tag("v3")])));
    });
    assert!(ui.has("Pull requests"), "{:?}", shown(&mut ui));
}

#[gpui_kit::test]
fn a_change_leaves_a_heading_half_out_of_view(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, repo) = start(&place, &path, cx);
    put(&mut ui, &repo, (0..500).map(|at| format!("b-{at:05}")));
    scroll(&mut ui, -10.);
    let y = ui.find("b-00003").bounds().top();
    put(&mut ui, &repo, (0..501).map(|at| format!("b-{at:05}")));
    assert_eq!(ui.find("b-00003").bounds().top(), y);
}

/// The mouse as it comes, without a new picture that nobody asked for.
fn mouse_onto(ui: &mut Ui, position: Point<Pixels>) {
    let window = ui.cx.windows()[0];
    let moved = MouseMoveEvent { position, pressed_button: None, modifiers: Modifiers::default() };
    let moved = moved.to_platform_input();
    ui.cx.update_window(window, |_, window, cx| window.dispatch_event(moved, cx)).unwrap();
    ui.cx.run_until_parked();
}

/// Whether the button with the three dots is there, in the picture there is.
fn has_more(ui: &mut Ui, id: &str) -> bool {
    let window = ui.cx.windows()[0];
    let id = id.to_owned();
    let found = |window: &mut gpui_kit::Window| {
        window.within("sidebar-sections").within(id).try_find("more").is_some_and(|more| more.visible())
    };
    ui.cx.update_window(window, |_, window, _| found(window)).unwrap()
}

#[gpui_kit::test]
fn the_mouse_brings_the_buttons_of_every_line(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, _) = full(&place);
    let (mut ui, _) = start(&place, &path, cx);
    click(&mut ui, "head:worktrees");
    let own = lines(&mut ui).into_iter().find(|line| line.description() == Some("main")).unwrap();
    let away = point(px(900.), px(300.));
    for id in ["branch:side", "branch:main", "remote:origin"] {
        let line = at(&mut ui, id);
        ui.move_to(away);
        assert!(!has_more(&mut ui, id), "{id}");
        mouse_onto(&mut ui, line);
        assert!(has_more(&mut ui, id), "{id}");
        mouse_onto(&mut ui, away);
        assert!(!has_more(&mut ui, id), "{id}");
    }
    mouse_onto(&mut ui, own.bounds().center());
    let id = own.path().last().unwrap().to_string();
    assert!(has_more(&mut ui, &id), "{id}");
}

#[gpui_kit::test]
fn the_line_that_was_clicked_can_be_told(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, _) = full(&place);
    let (mut ui, _) = start(&place, &path, cx);
    let (side, elsewhere) = (at(&mut ui, "branch:side"), at(&mut ui, "branch:elsewhere"));
    click(&mut ui, "branch:side");
    ui.move_to(elsewhere);
    assert!(has_more(&mut ui, "branch:side") && has_more(&mut ui, "branch:elsewhere"));

    // Pressed is enough, or the one before would be marked until the button is up.
    ui.press("ctrl-alt-f");
    assert!(!has_more(&mut ui, "branch:side"), "the focus is somewhere else");
    ui.move_to(elsewhere);
    ui.with(|window, cx| window.pointer_down(elsewhere, MouseButton::Left, cx));
    assert!(has_more(&mut ui, "branch:elsewhere") && !has_more(&mut ui, "branch:side"));
    ui.with(|window, cx| window.pointer_up(elsewhere, MouseButton::Left, cx));

    // After one of its buttons the keyboard goes on from that line.
    ui.move_to(side);
    let hide = ui.with(|window, _| window.within("branch:side").find_by_label("Hide in graph"));
    ui.click_at(hide.bounds().center());
    assert_eq!(ui.focused(), ["Repository"]);
    ui.press("up");
    ui.press("up");
    ui.move_to(point(px(900.), px(300.)));
    assert!(has_more(&mut ui, "branch:elsewhere") && !has_more(&mut ui, "branch:side"));
}

#[gpui_kit::test]
fn an_answer_that_was_overtaken_does_not_count(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (github, bitbucket) =
        ("https://github.com/example/shop.git", "https://bitbucket.org/example/shop.git");
    git(&path, &["remote", "add", "origin", bitbucket]);
    let (mut ui, repo) = start(&place, &path, cx);
    let view = ui.with(|window, cx| cx.new(|cx| SidebarView::new(&repo, window, cx)));
    let (changes, _counting) = count_changes(&mut ui, &view);
    // Until it knows where the repository is, unless it was very quick.
    for _ in 0..400 {
        if changes.take() > 0 {
            break;
        }
        wait(ui.cx, 5);
    }
    for url in [github, bitbucket] {
        git(&path, &["remote", "set-url", "origin", url]);
        ui.cx.update(|cx| {
            let remote = RemoteInfo { name: "origin".into(), url: url.into() };
            change(&repo, cx, |data| data.remotes = Some(Arc::new(vec![remote])));
        });
        // The core finds its answer, but nobody takes it yet.
        std::thread::sleep(std::time::Duration::from_millis(1000));
    }
    wait(ui.cx, 100);
    assert_eq!(changes.get(), 2, "one for each list, none for the answer about GitHub");
}

#[gpui_kit::test]
fn a_hidden_branch_can_be_shown_again(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, _) = full(&place);
    let (mut ui, repo) = start(&place, &path, cx);
    let hidden = |ui: &mut Ui| {
        let mut names = repo.read_with(ui.cx, |repo, _| repo.view().hidden().to_vec());
        names.sort();
        names
    };
    let side = at(&mut ui, "branch:side");
    ui.move_to(side);
    ui.click("Hide in graph");
    assert_eq!(hidden(&mut ui), ["side"]);
    assert!(!ui.has("Hide in graph"));
    ui.click("Show in graph");
    assert!(hidden(&mut ui).is_empty());
    assert!(ui.has("Hide in graph"));

    // The whole folder, also what the filter does not find.
    ui.press("ctrl-alt-f");
    ui.write("feat/ui");
    assert!(!has(&mut ui, "branch:feat/a"));
    right_click(&mut ui, "folder::feat");
    ui.click("Hide folder in graph");
    assert_eq!(hidden(&mut ui), ["feat/a", "feat/ui/b"]);
}

/// A button of the mouse goes down and up, in the picture there is.
fn press_at(at: Point<Pixels>, button: MouseButton, click_count: usize, window: &mut Window, cx: &mut App) {
    let modifiers = Modifiers::default();
    let down = MouseDownEvent { button, position: at, modifiers, click_count, first_mouse: false };
    window.dispatch_event(down.to_platform_input(), cx);
    let up = MouseUpEvent { button, position: at, modifiers, click_count };
    window.dispatch_event(up.to_platform_input(), cx);
}

/// Leaves out a branch, and lets the mouse do something before there is a
/// picture without it.
fn without(
    ui: &mut Ui,
    repo: &Entity<RepoState>,
    name: &'static str,
    mouse: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let window = ui.cx.windows()[0];
    ui.with(|_, cx| {
        change(repo, cx, |data| {
            let mut branches = data.branches.as_deref().unwrap().clone();
            branches.retain(|branch| branch.name != name);
            data.branches = Some(Arc::new(branches));
        });
        cx.defer(move |cx| window.update(cx, |_, window, cx| mouse(window, cx)).unwrap());
    });
}

#[gpui_kit::test]
fn the_mouse_means_the_line_it_saw(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    for branch in ["a", "b", "c", "d", "side", "u/one", "v/two", "zeta"] {
        git(&path, &["branch", branch]);
    }
    let (mut ui, repo) = start(&place, &path, cx);

    let folder = at(&mut ui, "folder::u");
    without(&mut ui, &repo, "a", move |window, cx| press_at(folder, MouseButton::Left, 1, window, cx));
    let now = shown(&mut ui);
    assert!(now.contains(&"▸u (1)".into()) && now.contains(&"▾v".into()), "{now:?}");

    let side = at(&mut ui, "branch:side");
    without(&mut ui, &repo, "b", move |window, cx| press_at(side, MouseButton::Right, 1, window, cx));
    assert!(ui.has("Check out side"), "{:?}", labels(&mut ui));
    ui.press("escape");

    // What is gone does nothing, and neither does what took its place.
    let gone = at(&mut ui, "branch:c");
    let twice = |at| {
        move |window: &mut Window, cx: &mut App| {
            press_at(at, MouseButton::Left, 1, window, cx);
            press_at(at, MouseButton::Left, 2, window, cx);
        }
    };
    without(&mut ui, &repo, "c", twice(gone));
    let gone = at(&mut ui, "branch:d");
    without(&mut ui, &repo, "d", move |window, cx| press_at(gone, MouseButton::Right, 1, window, cx));
    assert!(!ui.is_open(), "{:?}", labels(&mut ui));

    let side = at(&mut ui, "branch:side");
    without(&mut ui, &repo, "main", twice(side));
    wait_for(&mut ui, &repo, "side is checked out", |repo| current(repo) == Some("side"));
    assert_eq!(git(&path, &["reflog", "--format=%gs", "HEAD"]).matches("moving").count(), 1);
}

#[gpui_kit::test]
fn two_clicks_on_two_lines_are_not_a_double_click(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    for branch in ["a", "side", "zeta"] {
        git(&path, &["branch", branch]);
    }
    let (mut ui, repo) = start(&place, &path, cx);
    let place = at(&mut ui, "branch:side");
    ui.with(|window, cx| press_at(place, MouseButton::Left, 1, window, cx));
    // Now another branch is there, and can be seen.
    without(&mut ui, &repo, "a", |_, _| ());
    assert_eq!(at(&mut ui, "branch:zeta"), place);
    ui.with(|window, cx| press_at(place, MouseButton::Left, 2, window, cx));

    double_click(&mut ui, "branch:side");
    wait_for(&mut ui, &repo, "side is checked out", |repo| current(repo) == Some("side"));
    let log = git(&path, &["reflog", "--format=%gs", "HEAD"]);
    assert_eq!(log.matches("moving").count(), 1, "{log}");
}

#[gpui_kit::test]
fn a_menu_opens_at_the_line_whose_button_was_pressed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, repo) = start(&place, &path, cx);
    put(&mut ui, &repo, (0..20).map(|at| format!("b-{at:05}")));
    let lower = ["branch:b-00003", "branch:b-00004"].map(|id| at(&mut ui, id));
    let mut below = |mouse: Point<Pixels>| {
        click(&mut ui, "branch:b-00002");
        ui.press("tab");
        ui.press("tab");
        ui.move_to(mouse);
        let more = ui.with(|window, _| window.within("branch:b-00002").find("more"));
        assert_eq!(more.try_focused(), Ok(Some(true)));
        ui.press("enter");
        let entry = ui.find("Check out b-00002").bounds();
        ui.press("escape");
        entry.top() - more.bounds().bottom()
    };
    let away = below(point(px(900.), px(300.)));
    assert!((px(0.)..px(20.)).contains(&away), "{away:?}");
    for mouse in lower {
        assert_eq!(below(mouse), away, "with the mouse at {mouse:?}");
    }
}

#[gpui_kit::test]
fn a_line_below_the_heading_that_stays_is_not_under_the_mouse(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, repo) = start(&place, &path, cx);
    put(&mut ui, &repo, (0..500).map(|at| format!("b-{at:05}")));
    scroll(&mut ui, -300.);
    let head = ui.find("Branches").bounds();
    ui.move_to(head.center());
    let covered: Vec<_> =
        lines(&mut ui).into_iter().filter(|line| line.bounds().contains(&head.center())).collect();
    assert_eq!(covered.len(), 2, "the heading and what is below it");
    for line in covered.iter().filter(|line| line.label() != Some("Branches")) {
        let id = format!("branch:{}", line.label().unwrap());
        let more = ui.with(|window, _| window.within("sidebar-sections").within(id).try_find("more"));
        assert!(more.is_none());
    }
}

#[gpui_kit::test]
fn a_pull_request_starts_with_a_push(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, _) = full(&place);
    commit(&path, "a.txt", "three\n", "Third");
    let (mut ui, repo) = start(&place, &path, cx);
    let button = "Push main and start a pull request";
    let can = |ui: &mut Ui, label: &str| {
        let button =
            ui.with(|window, _| window.within("sidebar-sections").within("head:pulls").find_by_label(label));
        button.disabled() != Some(true)
    };
    assert!(can(&mut ui, button));
    let data = repo.read_with(ui.cx, |repo, _| repo.data().clone());
    ui.with(|_, cx| change(&repo, cx, |data| data.remotes = Some(Arc::default())));
    assert!(!can(&mut ui, button), "there is nowhere to push to");
    let mut detached = data.clone();
    let mut list = detached.branches.as_deref().unwrap().clone();
    list.iter_mut().for_each(|branch| branch.is_current = false);
    detached.branches = Some(Arc::new(list));
    ui.with(|_, cx| change(&repo, cx, |data| *data = detached));
    assert!(!can(&mut ui, "Start a pull request"), "there is nothing to push");

    ui.with(|_, cx| change(&repo, cx, |now| *now = data));
    ui.click(button);
    let head = git(&path, &["rev-parse", "HEAD"]);
    // The remote is a folder, so no browser opens afterwards.
    let said = "This remote has no web page GitGud knows about.";
    until(ui.cx, "it is pushed", |_| git(&place.path("shop.git"), &["rev-parse", "main"]) == head);
    for _ in 0..400 {
        if ui.has(said) {
            return;
        }
        wait(ui.cx, 5);
    }
    panic!("{:?}", labels(&mut ui));
}

#[gpui_kit::test]
fn the_buttons_of_headings_offer_what_is_possible(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, repo) = start(&place, &path, cx);
    let push_tags = "git push --tags — push all local tags to the remote";
    let mut can = |remote: bool, tags: &[&str], files: &[&str]| {
        let remote = remote.then(|| RemoteInfo { name: "origin".into(), url: String::new() });
        let tags = tags.iter().map(|name| tag(name)).collect();
        let entries = files.iter().map(|path| StatusEntry::Untracked { path: path.to_string() }).collect();
        ui.with(|_, cx| {
            change(&repo, cx, |data| {
                data.remotes = Some(Arc::new(remote.into_iter().collect()));
                data.tags = Some(Arc::new(tags));
                let status = StatusReport { entries, ..data.status.as_deref().unwrap().clone() };
                data.status = Some(Arc::new(status));
            });
        });
        let mut can = |id: &'static str, label: &str| {
            let button =
                ui.with(|window, _| window.within("sidebar-sections").within(id).find_by_label(label));
            button.disabled() != Some(true)
        };
        [can("head:stashes", "Stash changes"), can("head:tags", push_tags), can("head:tags", "Create tag")]
    };
    assert_eq!(can(false, &[], &[]), [false, false, true]);
    assert_eq!(can(true, &[], &["a"]), [true, false, true]);
    assert_eq!(can(false, &["v1"], &[]), [false, false, true]);
    assert_eq!(can(true, &["v1"], &["a", "b"]), [true, true, true]);
}

#[gpui_kit::test]
fn a_branch_of_another_repository_fits_nowhere(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (one, two) = (place.repo("one"), place.repo("two"));
    let (mut ui, repo) = start(&place, &one, cx);
    let model = ui.with(|_, cx| AppModel::get(cx));
    ui.with(|_, cx| model.update(cx, |model, cx| model.open(&two, cx)));
    let read = |cx: &mut TestAppContext| {
        model.read_with(cx, |model, cx| {
            let other = model.active().filter(|other| **other != repo)?;
            other.read(cx).data().branches.is_some().then(|| other.clone())
        })
    };
    until(ui.cx, "the other one is read", |cx| read(cx).is_some());
    let other = read(ui.cx).unwrap();
    let (side, main) = (Grip::Branch("side".into()), Grip::Branch("main".into()));
    let dragged = DraggedRef::new(&repo, side);
    let fits = |ui: &mut Ui, onto: &Entity<RepoState>| {
        ui.with(|_, cx| dragged.fits(onto, &main, &"2".repeat(40), cx))
    };
    assert!(fits(&mut ui, &repo));
    assert!(!fits(&mut ui, &other));
}

#[gpui_kit::test]
fn the_menu_key_brings_its_line_into_view(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, repo) = start(&place, &path, cx);
    put(&mut ui, &repo, (0..500).map(|at| format!("b-{at:05}")));
    click(&mut ui, "branch:b-00003");
    for away in [-6000., 6000.] {
        scroll(&mut ui, away);
        if away > 0. {
            click(&mut ui, "branch:b-00009");
            scroll(&mut ui, -6000.);
        }
        assert!(!has(&mut ui, "branch:b-00003"));
        ui.press("menu");
        let name = if away > 0. { "b-00009" } else { "b-00003" };
        let line = ui.with(|window, _| window.within("sidebar-sections").find_by_label(name)).bounds();
        let entry = ui.find(&format!("Check out {name}")).bounds();
        let below = entry.top() - line.bottom();
        assert!((px(0.)..px(20.)).contains(&below), "{below:?}");
        ui.press("escape");
    }
}

#[gpui_kit::test]
fn a_button_that_takes_its_line_away_leaves_the_keyboard_to_the_others(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, _) = full(&place);
    let (mut ui, repo) = start(&place, &path, cx);
    let stash = format!("stash:{}", git(&path, &["rev-parse", "stash@{0}"]));
    click(&mut ui, &stash);
    ui.press("tab");
    assert!(ui.focused().contains(&"Pop (apply and delete)".into()));
    ui.press("enter");
    wait_for(&mut ui, &repo, "it is gone", |repo| {
        repo.data().stashes.as_ref().is_some_and(|list| list.is_empty())
    });
    assert_eq!(ui.focused(), ["Repository"]);

    ui.press("left");
    assert!(shown(&mut ui).contains(&"▸Stashes (0)".into()), "it goes on from there");
}

#[gpui_kit::test]
fn a_button_that_goes_leaves_the_keyboard_to_the_lines(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, repo) = start(&place, &path, cx);
    // Out of view.
    put(&mut ui, &repo, (0..500).map(|at| format!("b-{at:05}")));
    click(&mut ui, "branch:b-00003");
    ui.press("tab");
    assert!(ui.focused().contains(&"Hide in graph".into()));
    scroll(&mut ui, -6000.);
    assert!(!has(&mut ui, "branch:b-00003"));
    assert_eq!(ui.focused(), ["Repository"]);
    ui.press("down");
    assert!(has(&mut ui, "branch:b-00004"), "it goes on from there");

    // With its line, whoever took that away.
    ui.press("tab");
    assert!(ui.focused().contains(&"Hide in graph".into()));
    put(&mut ui, &repo, (0..4).map(|at| format!("b-{at:05}")));
    assert_eq!(ui.focused(), ["Repository"]);
}

#[gpui_kit::test]
fn a_menu_that_closes_leaves_the_mark_of_the_next_one(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    for branch in ["a", "side", "zeta"] {
        git(&path, &["branch", branch]);
    }
    let (mut ui, repo) = start(&place, &path, cx);
    let line = at(&mut ui, "branch:side");
    ui.move_to(line);
    let more = ui.with(|window, _| window.within("branch:side").find("more")).bounds().center();
    let away = point(px(900.), px(300.));

    // A right press on the button of an open menu opens another one there, and
    // that is when the first one closes.
    ui.click_at(more);
    assert!(ui.has("Check out side"));
    ui.with(|window, cx| press_at(more, MouseButton::Right, 1, window, cx));
    ui.move_to(away);
    assert!(ui.has("Check out side") && has_more(&mut ui, "branch:side"));
    ui.press("escape");
    ui.press("ctrl-alt-f");
    assert!(!has_more(&mut ui, "branch:side"), "no menu, no mark");

    // The same with another line in that place.
    ui.move_to(line);
    ui.click_at(more);
    without(&mut ui, &repo, "a", |_, _| ());
    ui.with(|window, cx| press_at(more, MouseButton::Right, 1, window, cx));
    ui.move_to(away);
    assert!(ui.has("Check out zeta"), "{:?}", labels(&mut ui));
    assert!(has_more(&mut ui, "branch:zeta") && !has_more(&mut ui, "branch:side"));
}

// ---- what comes from servers ----

/// Waits for what a section says, which has asked the core before.
fn says(ui: &mut Ui, what: &str) {
    for _ in 0..2000 {
        if ui.has(what) {
            return;
        }
        wait(ui.cx, 5);
    }
    panic!("nothing says {what}");
}

#[gpui_kit::test]
fn a_section_of_a_server_is_made_when_it_is_first_opened(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    git(&path, &["remote", "add", "origin", "https://github.com/example/shop.git"]);
    let made = Rc::new(Cell::new(0));
    let of = made.clone();
    let _watching = cx.update(|cx| cx.observe_new::<PullsPanel>(move |_, _, _| of.set(of.get() + 1)));
    let (mut ui, _) = start(&place, &path, cx);
    assert_eq!(made.get(), 0);
    click(&mut ui, "head:pulls");
    says(&mut ui, "Connect GitHub");
    click(&mut ui, "head:pulls");
    assert!(!ui.has("Connect GitHub"));
    click(&mut ui, "head:pulls");
    assert!(ui.has("Connect GitHub"), "it knows it still");
    assert_eq!(made.get(), 1);

    // Another address, another answer.
    git(&path, &["remote", "set-url", "origin", "C:/somewhere/else.git"]);
    let model = ui.with(|_, cx| AppModel::get(cx));
    ui.with(|_, cx| model.update(cx, |model, cx| model.refresh_active(cx)));
    says(&mut ui, "No hosting remote");
}
