//! The sidebar in the whole window, with a real core and a real repository.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use common::place::{commit, git, until, wait, write, Place};
use common::Ui;
use gitgud_native::app::{AppModel, Data, RepoEvent, RepoState};
use gitgud_native::memory;
use gitgud_native::shell::{self, Shell};
use gitgud_native::sidebar::SidebarView;
use gpui_kit::test::{ElementSnapshot, TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{point, px, AppContext as _, Entity, MouseButton, Role, ScrollDelta, TestAppContext};
use gud_git::BranchInfo;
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
    ui.write("v1");
    assert_eq!(shown(&mut ui), ["▾Tags (1)", "v1"], "the shortcut selected what was there");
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
fn a_commit_that_is_not_loaded_is_told(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, repo) = start(&place, &path, cx);
    put(&mut ui, &repo, ["old".to_owned()].into_iter());
    click(&mut ui, "branch:old");
    let said = "That commit is further back than the graph has loaded. Scroll down to load more.";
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

fn put(ui: &mut Ui, repo: &Entity<RepoState>, branches: impl Iterator<Item = String>) {
    let branches = Some(Arc::new(branches.map(branch).collect::<Vec<_>>()));
    ui.with(|_, cx| {
        repo.update(cx, |repo, cx| {
            let data = Data { branches, ..repo.data().clone() };
            repo.set_data(data, cx);
        });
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

    ui.with(|window, cx| {
        window.scroll("sidebar-sections", ScrollDelta::Pixels(point(px(0.), px(-100_000.))), cx);
    });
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
fn it_is_drawn_again_only_when_something_in_it_changed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, repo) = start(&place, &path, cx);
    let view = ui.with(|window, cx| cx.new(|cx| SidebarView::new(&repo, window, cx)));
    wait(ui.cx, 100); // for what it asks the core
    let drawn = Rc::new(Cell::new(0));
    let count = drawn.clone();
    let _changes = ui.cx.update(|cx| cx.observe(&view, move |_, _| count.set(count.get() + 1)));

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
    ui.with(|window, cx| {
        window.scroll("sidebar-sections", ScrollDelta::Pixels(point(px(0.), px(-9000.))), cx);
    });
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
