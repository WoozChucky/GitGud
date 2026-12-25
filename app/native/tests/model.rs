//! What the interface knows, with a real core and real repositories.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use common::host::Host;
use common::place::{commit, commits, git, many_commits, runtime, until, wait, write, Place};
use common::Ui;
use gitgud_native::app::{self, actions, flow, AppModel, RepoEvent, RepoState};
use gpui_kit::{
    div, App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Subscription, TestAppContext,
    Window,
};
use gud_app::Event;
use gud_integrations::PullRequest;
use gud_store::{ProfileDraft, Session, SessionTab, UiSettings};
use gud_ui_core::history::Step;
use gud_ui_core::hosting::Jump;
use gud_ui_core::menus::{Action, Start};
use gud_ui_core::notices::{Facts, Notice};
use gud_ui_core::repo::{Operation, Scope};
use serde_json::{json, Value};

fn open(model: &Entity<AppModel>, path: &str, cx: &mut TestAppContext) -> Entity<RepoState> {
    model.update(cx, |model, cx| model.open(path, cx));
    until(cx, "the repository is read", |cx| {
        model.read_with(cx, |model, cx| {
            model.tabs().active() == Some(path)
                && model.repo(path).is_some_and(|repo| {
                    let data = repo.read(cx).data();
                    data.graph.is_some() && data.stashes.is_some()
                })
        })
    });
    model.read_with(cx, |model, _| model.repo(path).unwrap().clone())
}

fn tab(path: &str) -> SessionTab {
    SessionTab { path: path.into(), alias: None, parent: None }
}

fn save_session(model: &Entity<AppModel>, session: Session, cx: &mut TestAppContext) {
    let core = model.read_with(cx, |model, _| model.bridge().core().clone());
    let profile = core.list_profiles().unwrap().active;
    core.set_session(session, profile).unwrap();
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
    until(cx, "it is read again", |_| done.get());
}

#[gpui_kit::test]
fn the_tabs_of_the_last_time_are_there_at_once(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let (a, b, gone) = (place.repo("a"), place.repo("b"), place.path("gone"));
    write(&a, "new.txt", "x");
    let tabs = vec![tab(&a), tab(&gone), tab(&b)];
    save_session(&model, Session { tabs, active: Some(b.clone()) }, cx);

    model.update(cx, |model, cx| {
        assert!(!model.is_ready());
        model.start(cx);
        assert!(model.is_ready());
        assert_eq!(model.tabs().tabs().len(), 3, "before any of them is read");
        assert_eq!(model.active().unwrap().read(cx).name(), "b");
    });
    until(cx, "all are opened", |cx| {
        model.read_with(cx, |model, cx| {
            let is_read = model.active().unwrap().read(cx).data().graph.is_some();
            is_read && model.changes(&a) == 1 && model.tabs().is_missing(&gone)
        })
    });
    model.read_with(cx, |model, cx| {
        let behind = model.repo(&a).unwrap().read(cx);
        assert!(behind.data().graph.is_none(), "only what its tab shows is read");
        assert!(model.repo(&gone).unwrap().read(cx).error().is_some());
        assert_eq!(model.tabs().tabs().len(), 3, "a missing one keeps its place");
        assert!(model.library().recent.is_empty(), "restoring is not opening");
    });

    // The folder is there again, such as on a drive that was not connected.
    place.repo("gone");
    model.update(cx, |model, cx| model.open(&gone, cx));
    until(cx, "it is open", |cx| {
        model.read_with(cx, |model, cx| {
            !model.tabs().is_missing(&gone) && model.active().unwrap().read(cx).data().graph.is_some()
        })
    });
}

#[gpui_kit::test]
fn the_tabs_are_remembered(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    model.update(cx, |model, cx| model.start(cx));
    let (a, b) = (place.repo("a"), place.repo("b"));
    open(&model, &a, cx);
    open(&model, &b, cx);
    let core = model.read_with(cx, |model, _| model.bridge().core().clone());
    let saved = || core.get_settings().unwrap().session.unwrap_or_default();
    until(cx, "a moment later", |_| saved().tabs.len() == 2);
    assert_eq!(saved().active.as_deref(), Some(b.as_str()));

    // At the end nothing waits for that moment.
    model.update(cx, |model, cx| {
        model.set_alias(&a, "Other", cx);
        model.close(&b, cx);
        model.save_rest();
    });
    let last = core.run_ordered(|_| Ok(()));
    futures::executor::block_on(last).unwrap();
    let session = saved();
    assert_eq!((session.tabs.len(), session.active.as_deref()), (1, Some(a.as_str())));
    assert_eq!(session.tabs[0].alias.as_deref(), Some("Other"));
}

#[gpui_kit::test]
fn a_change_of_files_is_seen_and_repeats_draw_nothing(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let (a, b) = (place.repo("a"), place.repo("b"));
    let behind = open(&model, &a, cx);
    let front = open(&model, &b, cx);
    let events = model.read_with(cx, |model, _| model.bridge().core().events().clone());

    commit(&a, "b.txt", "b\n", "Second");
    write(&a, "a.txt", "two\n");
    events.send(Event::FsChanged { path: a.clone(), only_files: false, last: Instant::now() });
    until(cx, "the tab shows it", |cx| model.read_with(cx, |model, _| model.changes(&a) == 1));
    let rows = |cx: &mut TestAppContext| {
        behind.read_with(cx, |repo, _| repo.data().graph.as_ref().unwrap().rows.len())
    };
    assert_eq!(rows(cx), 1, "more is only read when it comes to the front");
    open(&model, &a, cx);
    until(cx, "all of it is read", |cx| rows(cx) == 2);
    open(&model, &b, cx);

    refresh(&front, cx);
    let drawn = Rc::new(Cell::new(0));
    let _watching = cx.update(|cx| {
        [&front, &behind].map(|repo| {
            let drawn = drawn.clone();
            cx.observe(repo, move |_, _| drawn.set(drawn.get() + 1))
        })
    });
    let before = front.read_with(cx, |repo, _| repo.data().clone());
    refresh(&front, cx);
    refresh(&behind, cx);
    assert_eq!(drawn.get(), 0, "nothing changed");
    front.read_with(cx, |repo, _| {
        assert!(std::sync::Arc::ptr_eq(before.graph.as_ref().unwrap(), repo.data().graph.as_ref().unwrap()));
    });
}

/// How often a repository was read, told that something has changed.
struct Reads {
    path: String,
    model: Entity<AppModel>,
    count: Rc<Cell<usize>>,
    _hearing: Subscription,
}

impl Reads {
    fn of(repo: &Entity<RepoState>, model: &Entity<AppModel>, cx: &mut TestAppContext) -> Self {
        let count = Rc::new(Cell::new(0));
        let of = count.clone();
        let _hearing = cx.update(|cx| {
            cx.subscribe(repo, move |_, event: &RepoEvent, _| {
                if *event == RepoEvent::Refreshed {
                    of.set(of.get() + 1);
                }
            })
        });
        let path = repo.read_with(cx, |repo, _| repo.path().to_owned());
        Self { path, model: model.clone(), count, _hearing }
    }

    /// Tells it and checks that it is read so often.
    #[track_caller]
    fn told(&self, only_files: bool, last: Instant, wanted: usize, what: &str, cx: &mut TestAppContext) {
        self.count.take();
        let events = self.model.read_with(cx, |model, _| model.bridge().core().events().clone());
        events.send(Event::FsChanged { path: self.path.clone(), only_files, last });
        if wanted > 0 {
            until(cx, what, |_| self.count.get() >= wanted);
        }
        wait(cx, 1000);
        assert_eq!(self.count.take(), wanted, "{what}");
    }
}

/// A command of GitGud is followed by a refresh, and then the file watcher
/// tells of it as well.
#[gpui_kit::test]
fn what_was_read_already_is_not_read_again(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let repo = open(&model, &place.repo("a"), cx);
    let reads = Reads::of(&repo, &model, cx);
    let before = Instant::now();
    refresh(&repo, cx);
    reads.told(true, before, 0, "the files were read", cx);
    reads.told(false, before, 0, "all was read", cx);
    reads.told(true, Instant::now(), 1, "that came later", cx);
    reads.told(false, before, 0, "all but the files is as before", cx);
}

#[cfg(windows)]
#[gpui_kit::test]
fn what_could_not_be_read_is_read_again(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let git = place.failing_git();
    let model = place.model(cx);
    let a = place.empty_repo("a");
    many_commits(&a, 10);
    write(&a, ".gitmodules", "");
    let repo = open(&model, &a, cx);
    // Only this test tells what has changed.
    let core = model.read_with(cx, |model, _| model.bridge().core().clone());
    core.close_repo(a.clone()).unwrap();
    let reads = Reads::of(&repo, &model, cx);
    let read = |scope, cx: &mut TestAppContext| {
        let done = repo.update(cx, |repo, cx| repo.refresh(scope, cx));
        let is_done = Rc::new(Cell::new(false));
        let of = is_done.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                done.await;
                of.set(true);
            })
            .detach()
        });
        until(cx, "it is read", |cx| {
            is_done.get() && !repo.read_with(cx, |repo, _| repo.is_reading_history())
        });
        wait(cx, 300);
    };

    let before = Instant::now();
    for (scope, command) in [
        (Scope::Files, "status"),
        (Scope::All, "status"),
        (Scope::All, "for-each-ref"),
        (Scope::All, "worktree"),
        (Scope::All, "submodule"),
        (Scope::All, "log"),
        (Scope::All, "log-late"), // it has begun to show the history
    ] {
        // Another history, or none would be read.
        commits(&a, command, 1);
        git.fails(command);
        read(scope, cx);
        git.fails("");
        let only_files = scope == Scope::Files;
        reads.told(only_files, before, 1, &format!("{scope:?} without {command}"), cx);
        reads.told(only_files, before, 0, &format!("{scope:?} with {command}"), cx);
        assert_eq!(repo.read_with(cx, |repo, _| repo.error().map(|e| e.to_string())), None, "{command}");
    }

    // Status and branches are there, but not what stops a rebase.
    git.fails("rev-parse --absolute-git-dir");
    read(Scope::All, cx);
    repo.read_with(cx, |repo, _| assert!(repo.data().rebase.is_none() && repo.error().is_none()));
    git.fails("");
    reads.told(false, before, 1, "without what stops a rebase", cx);

    // A change of files is as good a reason, when something is missing.
    git.fails("worktree");
    read(Scope::All, cx);
    let worktrees = |cx: &mut TestAppContext| {
        repo.read_with(cx, |repo, _| repo.data().worktrees.as_ref().map(|worktrees| worktrees.len()))
    };
    assert_eq!(worktrees(cx), Some(0));
    git.fails("");
    reads.told(true, Instant::now(), 1, "without worktrees", cx);
    assert_eq!(worktrees(cx), Some(1));

    // But not each time, when it can never be read.
    git.fails("worktree");
    read(Scope::All, cx);
    reads.told(true, Instant::now(), 1, "one more try", cx);
    git.fails("");
    reads.told(true, Instant::now(), 1, "only the files", cx);
    assert_eq!(worktrees(cx), Some(0));
    reads.told(false, Instant::now(), 1, "not only files", cx);
    assert_eq!(worktrees(cx), Some(1));
}

/// Older commits are a question of their own, that takes the place of one that
/// a refresh waits for.
#[cfg(windows)]
#[gpui_kit::test]
fn a_history_that_fails_while_more_is_loaded_is_read_again(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let git = place.failing_git();
    let model = place.model(cx);
    let a = place.empty_repo("a");
    many_commits(&a, 1100);
    let repo = open(&model, &a, cx);
    let core = model.read_with(cx, |model, _| model.bridge().core().clone());
    core.close_repo(a.clone()).unwrap();
    let reads = Reads::of(&repo, &model, cx);
    let before = Instant::now();
    let rests = |cx: &mut TestAppContext| {
        until(cx, "it is over", |cx| {
            repo.read_with(cx, |repo, _| !repo.is_loading_more() && !repo.is_reading_history())
        });
        wait(cx, 1000);
    };
    for with_refresh in [false, true] {
        commits(&a, "Another", 1);
        repo.update(cx, |repo, _| repo.read_at_most(500));
        refresh(&repo, cx);
        rests(cx);
        reads.told(false, before, 0, "all is there", cx);
        commits(&a, "Another", 1);
        git.fails("log");
        repo.update(cx, |repo, cx| {
            if with_refresh {
                drop(repo.refresh(Scope::All, cx));
            }
            repo.load_more(cx);
            assert!(repo.is_loading_more());
        });
        rests(cx);
        git.fails("");
        reads.told(false, before, 1, &format!("it has failed, {with_refresh}"), cx);
        reads.told(false, before, 0, &format!("it was read, {with_refresh}"), cx);
    }
}

#[gpui_kit::test]
fn every_state_of_a_repository_can_be_read(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let empty = open(&model, &place.empty_repo("empty"), cx);
    empty.read_with(cx, |repo, _| {
        assert!(repo.error().is_none(), "{:?}", repo.error());
        assert!(repo.data().graph.as_ref().unwrap().rows.is_empty());
        assert_eq!(repo.facts().current, Some("main"));
    });

    let path = place.repo("detached");
    git(&path, &["checkout", "-q", "--detach"]);
    let detached = open(&model, &path, cx);
    detached.read_with(cx, |repo, _| {
        assert_eq!(repo.facts().current, None);
        assert_eq!(repo.data().graph.as_ref().unwrap().rows.len(), 1);
    });

    // Deleted while it is open: what was read stays, and it says why.
    let path = place.repo("deleted");
    let deleted = open(&model, &path, cx);
    std::fs::rename(place.path("deleted/.git"), place.path("deleted/was")).unwrap();
    refresh(&deleted, cx);
    deleted.read_with(cx, |repo, _| {
        assert!(repo.error().is_some());
        assert_eq!(repo.data().graph.as_ref().unwrap().rows.len(), 1);
    });
    std::fs::rename(place.path("deleted/was"), place.path("deleted/.git")).unwrap();
    refresh(&deleted, cx);
    deleted.read_with(cx, |repo, _| assert!(repo.error().is_none()));
}

#[gpui_kit::test]
fn back_and_forward_lead_through_places(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    model.update(cx, |model, cx| model.start(cx));
    let a = place.repo("a");
    let second = commit(&a, "a.txt", "two\n", "Second");
    let repo = open(&model, &a, cx);
    wait(cx, 500); // places right after each other are one
    repo.update(cx, |repo, cx| assert!(repo.go_to_commit(&second, cx)));
    let selected = |cx: &mut TestAppContext| {
        model.read_with(cx, |model, cx| {
            model.active().map(|repo| repo.read(cx).view().commit().map(str::to_owned))
        })
    };
    assert_eq!(selected(cx), Some(Some(second.clone())));
    wait(cx, 500);
    model.update(cx, |model, cx| model.go(Step::Back, cx));
    cx.run_until_parked();
    assert_eq!(selected(cx), Some(None));
    model.update(cx, |model, cx| model.go(Step::Back, cx));
    cx.run_until_parked();
    assert_eq!(selected(cx), None, "the start page");
    for _ in 0..2 {
        model.update(cx, |model, cx| model.go(Step::Forward, cx));
        cx.run_until_parked();
    }
    assert_eq!(selected(cx), Some(Some(second)));
}

// ---- operations ----

/// A window with nothing in it.
struct Empty(FocusHandle);

impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Focusable for Empty {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

/// `until` for what the window shows.
fn shows(ui: &mut Ui, label: &str) {
    let start = Instant::now();
    while !ui.has(label) {
        assert!(start.elapsed() < Duration::from_secs(60), "{label} does not appear");
        wait(ui.cx, 5);
    }
}

#[gpui_kit::test]
fn a_checkout_in_the_way_of_changes_offers_to_stash_them(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let a = place.repo("a");
    git(&a, &["checkout", "-q", "-b", "other"]);
    commit(&a, "a.txt", "other\n", "Other");
    git(&a, &["checkout", "-q", "main"]);
    write(&a, "a.txt", "mine\n");
    let repo = open(&model, &a, cx);
    let (mut ui, _) = Ui::open(cx, |_, cx| Empty(cx.focus_handle()));

    ui.with(|window, cx| actions::perform(&repo, Action::Checkout("other".into()), window, cx));
    until(ui.cx, "it asks", |cx| cx.update(|cx| gitgud_native::overlay::is_open(cx)));
    assert_eq!(git(&a, &["branch", "--show-current"]), "main");
    ui.press("enter");
    until(ui.cx, "it is checked out", |cx| {
        repo.read_with(cx, |repo, _| repo.facts().current == Some("other") && !repo.operations().is_any())
    });
    assert_eq!(git(&a, &["stash", "list"]).lines().count(), 1, "nothing is lost");
    let log = model.read_with(ui.cx, |model, _| model.log().unwrap().title.clone());
    assert!(log.starts_with("a — "), "{log}");
}

#[gpui_kit::test]
fn a_stash_is_the_one_that_was_meant(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let a = place.repo("a");
    for name in ["one", "two", "three", "four"] {
        write(&a, "a.txt", name);
        git(&a, &["stash", "push", "-q", "-m", name]);
    }
    let left = || {
        let list = git(&a, &["stash", "list", "--format=%s"]);
        list.lines().map(|line| line.replace("On main: ", "")).collect::<Vec<_>>()
    };
    assert_eq!(left(), ["four", "three", "two", "one"]);
    let repo = open(&model, &a, cx);
    let oids: Vec<String> = repo.read_with(cx, |repo, _| {
        repo.data().stashes.as_ref().unwrap().iter().map(|stash| stash.oid.clone()).collect()
    });
    let [four, _, two, one] = &oids[..] else { panic!("{oids:?}") };
    let (mut ui, _) = Ui::open(cx, |_, cx| Empty(cx.focus_handle()));
    let is_over = |ui: &mut Ui| {
        until(ui.cx, "it is over", |cx| repo.read_with(cx, |repo, _| !repo.operations().is_any()));
        ui.with(|_, _| ());
    };

    // While a menu is open, somebody deletes one: all numbers move.
    git(&a, &["stash", "drop", "-q"]);
    let delete = Action::StashDrop { oid: two.clone(), subject: "two".into() };
    ui.with(|window, cx| actions::perform(&repo, delete, window, cx));
    until(ui.cx, "it asks", |cx| cx.update(|cx| gitgud_native::overlay::is_open(cx)));
    ui.press("enter");
    until(ui.cx, "one is deleted", |_| left().len() == 2);
    assert_eq!(left(), ["three", "one"]);
    is_over(&mut ui);

    ui.with(|window, cx| actions::perform(&repo, Action::StashApply(one.clone()), window, cx));
    until(ui.cx, "it is there", |_| {
        // Git deletes the file before it writes the new one.
        std::fs::read_to_string(place.path("a/a.txt")).is_ok_and(|text| text == "one")
    });
    is_over(&mut ui);
    assert_eq!(left(), ["three", "one"]);
    git(&a, &["checkout", "-q", "."]);
    ui.with(|window, cx| actions::perform(&repo, Action::StashPop(one.clone()), window, cx));
    until(ui.cx, "it is gone", |_| left().len() == 1);
    is_over(&mut ui);
    assert_eq!(left(), ["three"]);
    assert_eq!(std::fs::read_to_string(place.path("a/a.txt")).unwrap(), "one");

    // The one that is gone is not replaced by another.
    assert_eq!(told(&mut ui), Vec::<String>::new());
    ui.with(|window, cx| actions::perform(&repo, Action::StashPop(four.clone()), window, cx));
    until(ui.cx, "it is said", |cx| cx.update(|cx| !app::notices(cx).read(cx).items().is_empty()));
    assert_eq!(told(&mut ui), ["this stash is no longer there"]);
    assert_eq!(left(), ["three"]);
}

#[gpui_kit::test]
fn a_form_makes_a_branch_and_shows_why_it_cannot(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let a = place.repo("a");
    let repo = open(&model, &a, cx);
    let (mut ui, _) = Ui::open(cx, |_, cx| Empty(cx.focus_handle()));
    let start = Start { revision: "HEAD".into(), label: "HEAD".into() };
    ui.with(|window, cx| actions::perform(&repo, Action::CreateBranch(start), window, cx));
    shows(&mut ui, "Create branch");
    ui.write("main");
    ui.press("enter");
    until(ui.cx, "it was tried", |cx| {
        repo.read_with(cx, |repo, _| !repo.operations().is_any())
            && model.read_with(cx, |model, _| model.log().is_some_and(|log| log.failed))
    });
    assert!(ui.is_open(), "the form stays");
    ui.press("ctrl-a");
    ui.write("my new branch");
    ui.press("enter");
    until(ui.cx, "it is checked out", |cx| {
        repo.read_with(cx, |repo, _| repo.facts().current == Some("my-new-branch"))
    });
    assert!(!ui.is_open());
}

#[gpui_kit::test]
fn an_operation_ends_although_nobody_looks_any_more(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    model.update(cx, |model, cx| model.start(cx));
    let (a, b) = (place.repo("a"), place.repo("b"));
    let repo = open(&model, &a, cx);
    let (mut ui, _) = Ui::open(cx, |_, cx| Empty(cx.focus_handle()));

    let ended = Rc::new(Cell::new(0));
    let slow = |ui: &mut Ui, repo: &Entity<RepoState>, let_go: tokio::sync::oneshot::Receiver<()>| {
        let ended = ended.clone();
        ui.with(|window, cx| {
            flow::start(repo, window, cx, async move |flow| {
                let work = |core: gud_app::Core, path: String| async move {
                    let _ = let_go.await;
                    core.repo_tag_create(path, "late".into(), None, None, false).await
                };
                let how = flow.run(Operation::CreateTag, work).await;
                flow.say(how, gud_ui_core::t("toasts.fetched"));
                ended.set(ended.get() + 1);
            });
        });
    };
    // The tab is closed: it is said all the same.
    let (go, let_go) = tokio::sync::oneshot::channel();
    slow(&mut ui, &repo, let_go);
    model.update(ui.cx, |model, cx| model.close(&a, cx));
    go.send(()).unwrap();
    until(ui.cx, "the first ends", |_| ended.get() == 1);
    assert_eq!(git(&a, &["tag"]), "late");
    assert!(ui.has("Fetched."));
    ui.wait(20_000);
    assert!(!ui.has("Fetched."));

    // Another profile: nothing of the last one is said in it.
    let repo = open(&model, &b, ui.cx);
    let (go, let_go) = tokio::sync::oneshot::channel();
    slow(&mut ui, &repo, let_go);
    let draft = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    model.update(ui.cx, |model, cx| model.create_profile(draft, cx).detach());
    until(ui.cx, "the other profile", |cx| {
        model.read_with(cx, |model, _| model.profile().is_some_and(|one| one.name == "Work"))
    });
    go.send(()).unwrap();
    until(ui.cx, "the second ends", |_| ended.get() == 2);
    assert_eq!(git(&b, &["tag"]), "late");
    assert!(!ui.has("Fetched."));
    model.read_with(ui.cx, |model, _| assert!(model.log().is_none() && model.tabs().tabs().is_empty()));
}

/// Another profile, and waits until it is there.
fn switch(ui: &mut Ui, model: &Entity<AppModel>, name: &str) {
    let draft = ProfileDraft { name: name.into(), ..ProfileDraft::default() };
    model.update(ui.cx, |model, cx| model.create_profile(draft, cx).detach());
    until(ui.cx, "the other profile", |cx| {
        model.read_with(cx, |model, _| {
            !model.is_switching() && model.profile().is_some_and(|one| one.name == name)
        })
    });
}

fn told(ui: &mut Ui) -> Vec<String> {
    ui.with(|_, cx| {
        let texts = gitgud_native::texts::texts(cx);
        app::notices(cx).read(cx).items().iter().map(|notice| notice.facts.label().text(&texts)).collect()
    })
}

/// Something that can be let go at the right moment.
fn gate() -> (tokio::sync::oneshot::Sender<()>, tokio::sync::oneshot::Receiver<()>) {
    tokio::sync::oneshot::channel()
}

#[gpui_kit::test]
fn a_flow_ends_with_its_profile(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    model.update(cx, |model, cx| model.start(cx));
    let a = place.repo("a");
    let (mut ui, _) = Ui::open(cx, |_, cx| Empty(cx.focus_handle()));
    let ended = Rc::new(Cell::new(0));

    // A question to the core that fails.
    let repo = open(&model, &a, ui.cx);
    let (go, let_go) = gate();
    let is_ended = ended.clone();
    ui.with(|window, cx| {
        flow::start(&repo, window, cx, async move |flow| {
            let work = |_, _| async move {
                let _ = let_go.await;
                Err::<(), _>("it did not work".to_owned())
            };
            assert!(flow.get(work).await.is_none());
            is_ended.set(1);
        });
    });
    switch(&mut ui, &model, "Work");
    go.send(()).unwrap();
    until(ui.cx, "it ends", |_| ended.get() == 1);
    assert_eq!(told(&mut ui), Vec::<String>::new());

    // A command, and what would come after it.
    let repo = open(&model, &a, ui.cx);
    let (go, let_go) = gate();
    let is_ended = ended.clone();
    ui.with(|window, cx| {
        flow::start(&repo, window, cx, async move |flow| {
            let tag = |name: &'static str| {
                move |core: gud_app::Core, path: String| async move {
                    core.repo_tag_create(path, name.into(), None, None, false).await
                }
            };
            let first = tag("first");
            let work = |core, path| async move {
                let _ = let_go.await;
                first(core, path).await
            };
            let how = flow.run(Operation::CreateTag, work).await;
            assert!(!flow.say(how, gud_ui_core::t("toasts.fetched")));
            let how = flow.run(Operation::CreateTag, tag("second")).await;
            assert!(!flow.say(how, gud_ui_core::t("toasts.fetched")));
            let question = Action::RemoveRemote("origin".into()).question().unwrap();
            assert!(!flow.ask(question).await, "it is not even asked");
            flow.form(
                gud_ui_core::t("modal.createTag"),
                None,
                "common.create",
                |_| Vec::new(),
                async |_, _| Ok(()),
            );
            flow.tell(gud_ui_core::t("toasts.fetched"));
            flow.fail("it did not work");
            let core =
                flow.get(|core, path| async move { core.commit_message(path, "HEAD".into()).await }).await;
            assert!(core.is_none());
            is_ended.set(2);
        });
    });
    switch(&mut ui, &model, "Home");
    go.send(()).unwrap();
    until(ui.cx, "it ends", |_| ended.get() == 2);
    ui.with(|_, _| ());
    assert_eq!(git(&a, &["tag"]), "first", "what had begun is done, and nothing after it");
    assert!(!ui.is_open() && !ui.has("Fetched."));
    assert_eq!(told(&mut ui), Vec::<String>::new());
}

#[gpui_kit::test]
fn a_form_does_nothing_in_the_next_profile(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    model.update(cx, |model, cx| model.start(cx));
    let a = place.repo("a");
    let repo = open(&model, &a, cx);
    let (mut ui, _) = Ui::open(cx, |_, cx| Empty(cx.focus_handle()));
    let start = Start { revision: "HEAD".into(), label: "HEAD".into() };
    ui.with(|window, cx| actions::perform(&repo, Action::CreateBranch(start), window, cx));
    shows(&mut ui, "Create branch");
    ui.write("late");
    switch(&mut ui, &model, "Work");
    ui.press("enter");
    wait(ui.cx, 200);
    assert!(!ui.is_open());
    assert_eq!(git(&a, &["branch", "--format=%(refname:short)"]), "main");
}

#[gpui_kit::test]
fn a_refusal_of_git_is_asked_about_and_a_no_is_enough(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let a = place.repo("a");
    git(&a, &["checkout", "-q", "-b", "side"]);
    commit(&a, "b.txt", "b\n", "Side");
    git(&a, &["checkout", "-q", "main"]);
    let tree = place.path("tree");
    git(&a, &["worktree", "add", "-q", "-b", "tree", &tree]);
    write(&tree, "new.txt", "not committed");
    let repo = open(&model, &a, cx);
    let (mut ui, _) = Ui::open(cx, |_, cx| Empty(cx.focus_handle()));

    let is_there = |name: &str| !git(&a, &["branch", "--list", name]).is_empty();
    let folder = tree.clone();
    for (action, again, gone) in [
        (Action::DeleteBranch("side".into()), "Force delete", &(|| !is_there("side")) as &dyn Fn() -> bool),
        (Action::RemoveWorktree(tree.clone()), "Discard and remove", &|| {
            !std::path::Path::new(&folder).exists()
        }),
    ] {
        for yes in [false, true] {
            ui.with(|window, cx| actions::perform(&repo, action.clone(), window, cx));
            // Before anything is tried.
            until(ui.cx, "it asks", |cx| cx.update(|cx| gitgud_native::overlay::is_open(cx)));
            ui.press("enter");
            shows(&mut ui, again);
            assert!(!gone(), "{again}");
            ui.press(if yes { "enter" } else { "escape" });
            until(ui.cx, "it is over", |cx| repo.read_with(cx, |repo, _| !repo.operations().is_any()));
            wait(ui.cx, 100);
            until(ui.cx, "it is over", |cx| repo.read_with(cx, |repo, _| !repo.operations().is_any()));
            ui.with(|_, _| ());
            assert_eq!(gone(), yes, "{again}");
            assert!(!ui.is_open());
            assert_eq!(told(&mut ui), Vec::<String>::new(), "the question has said it");
        }
    }
}

#[gpui_kit::test]
fn a_merge_that_stops_says_where_to_go_on(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let a = place.repo("a");
    git(&a, &["checkout", "-q", "-b", "side"]);
    let side = commit(&a, "a.txt", "side\n", "Side");
    git(&a, &["checkout", "-q", "main"]);
    commit(&a, "a.txt", "main\n", "Main");
    let repo = open(&model, &a, cx);
    let (mut ui, _) = Ui::open(cx, |_, cx| Empty(cx.focus_handle()));
    let merge = Action::Merge { revision: side, name: "side".into(), ff_only: false };
    ui.with(|window, cx| actions::perform(&repo, merge, window, cx));
    until(ui.cx, "it stopped", |cx| {
        repo.read_with(cx, |repo, _| repo.data().conflicts.len() == 1 && !repo.operations().is_any())
    });
    assert_eq!(told(&mut ui), ["Stopped on conflicts. Resolve them in the right panel."]);
    assert!(ui.has("Stopped on conflicts. Resolve them in the right panel."));
    model.read_with(ui.cx, |model, _| assert!(model.log().unwrap().failed));
}

// ---- answers that come too late ----

#[gpui_kit::test]
fn nothing_is_read_into_a_closed_tab(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let a = place.repo("a");
    for scope in [Scope::All, Scope::Files] {
        let repo = open(&model, &a, cx);
        refresh(&repo, cx);
        let before = repo.read_with(cx, |repo, _| repo.data().clone());
        let drawn = Rc::new(Cell::new(0));
        let of = drawn.clone();
        let _watching = cx.update(|cx| cx.observe(&repo, move |_, _| of.set(of.get() + 1)));
        write(&a, &format!("{scope:?}.txt"), "x");
        model.update(cx, |model, cx| {
            model.refresh(&a, scope, cx);
            model.close(&a, cx);
        });
        wait(cx, 500);
        repo.read_with(cx, |repo, _| {
            let (before, now) = (before.status.as_ref().unwrap(), repo.data().status.as_ref().unwrap());
            assert!(std::sync::Arc::ptr_eq(before, now), "{scope:?}");
            assert_eq!(repo.error(), None);
        });
        assert_eq!(drawn.get(), 0, "{scope:?}");
    }
}

#[gpui_kit::test]
fn a_tab_that_is_closed_while_it_opens_stays_closed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let a = place.repo("a");
    std::fs::create_dir(place.path("a/folder")).unwrap();
    open(&model, &a, cx);
    model.update(cx, |model, cx| {
        // The core has to find out that this is the same one.
        model.open(&place.path("a/folder"), cx);
        model.close(&a, cx);
    });
    wait(cx, 1000);
    model.read_with(cx, |model, _| assert!(model.tabs().tabs().is_empty()));
}

#[gpui_kit::test]
fn what_opens_too_late_is_not_watched(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    model.update(cx, |model, cx| model.start(cx));
    let (late, now) = (place.repo("late"), place.repo("now"));
    let (ui, _) = Ui::open(cx, |_, cx| Empty(cx.focus_handle()));
    let changed = Rc::new(RefCell::new(Vec::new()));
    let of = changed.clone();
    let _hearing = ui.cx.update(|cx| {
        cx.subscribe(&model, move |_, event: &Event, _| {
            if let Event::FsChanged { path, .. } = event {
                of.borrow_mut().push(path.clone());
            }
        })
    });
    let draft = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let work = core.create_profile(draft).unwrap().profiles.last().unwrap().id.clone();
    model.update(ui.cx, |model, cx| {
        model.open(&late, cx);
        model.switch_profile(&work, cx);
    });
    until(ui.cx, "the other profile", |cx| model.read_with(cx, |model, _| !model.is_switching()));
    open(&model, &now, ui.cx);
    wait(ui.cx, 1000);
    model.read_with(ui.cx, |model, _| assert!(model.repo(&late).is_none()));
    changed.borrow_mut().clear();
    write(&late, "new.txt", "x");
    write(&now, "new.txt", "x");
    until(ui.cx, "the open one is watched", |_| changed.borrow().contains(&now));
    wait(ui.cx, 500);
    assert!(!changed.borrow().contains(&late), "nobody would ever close it");
}

#[gpui_kit::test]
fn a_folder_inside_of_an_open_repository_shows_that_one(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let (a, z, folder) = (place.repo("a"), place.repo("z"), place.path("a/folder"));
    std::fs::create_dir(&folder).unwrap();
    let tabs = vec![tab(&a), tab(&z), tab(&folder)];
    save_session(&model, Session { tabs, active: Some(folder) }, cx);
    model.update(cx, |model, cx| model.start(cx));
    until(cx, "it is read", |cx| {
        model.read_with(cx, |model, cx| {
            let active = model.active().map(|repo| repo.read(cx));
            model.tabs().tabs().len() == 2 && active.is_some_and(|repo| repo.data().graph.is_some())
        })
    });
    wait(cx, 300);
    model.read_with(cx, |model, _| assert_eq!(model.tabs().active(), Some(a.as_str())));
}

#[gpui_kit::test]
fn more_commits_stay_when_an_older_answer_arrives(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let a = place.empty_repo("a");
    many_commits(&a, 1100);
    let repo = open(&model, &a, cx);
    let rows = |repo: &RepoState| repo.data().history.as_ref().unwrap().len();
    until(cx, "the history is read", |cx| repo.read_with(cx, |repo, _| !repo.is_reading_history()));
    repo.read_with(cx, |repo, _| assert_eq!(rows(repo), 1100, "all of them at once"));
    git(&a, &["tag", "so-that-it-is-read-again"]);
    repo.update(cx, |repo, _| repo.read_at_most(500));
    refresh(&repo, cx);
    until(cx, "the history is read", |cx| repo.read_with(cx, |repo, _| !repo.is_reading_history()));
    repo.read_with(cx, |repo, _| assert_eq!(rows(repo), 500));
    let wrong = Rc::new(Cell::new(false));
    let of = wrong.clone();
    let _watching = cx.update(|cx| {
        cx.observe(&repo, move |repo, cx| {
            let repo = repo.read(cx);
            // As long as there are not more, they are still on their way.
            of.set(of.get() || (rows(repo) == 500 && !repo.is_loading_more()));
        })
    });
    write(&a, "a.txt", "so that the older answer has something new too");
    repo.update(cx, |repo, cx| {
        drop(repo.refresh(Scope::All, cx));
        repo.load_more(cx);
        assert!(repo.is_loading_more());
    });
    until(cx, "both are there", |cx| {
        repo.read_with(cx, |repo, _| {
            !repo.is_loading_more() && repo.data().status.as_ref().unwrap().entries.len() == 1
        })
    });
    wait(cx, 300);
    repo.read_with(cx, |repo, _| assert_eq!(rows(repo), 1000));
    assert!(!wrong.get());
}

// ---- profiles and what is saved ----

#[gpui_kit::test]
fn each_profile_keeps_its_own_tabs(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    model.update(cx, |model, cx| model.start(cx));
    let (a, b) = (place.repo("a"), place.repo("b"));
    let (mut ui, _) = Ui::open(cx, |_, cx| Empty(cx.focus_handle()));
    open(&model, &a, ui.cx);
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let saved = || {
        let session = core.get_settings().unwrap().session.unwrap_or_default();
        session.tabs.into_iter().map(|tab| tab.path).collect::<Vec<_>>()
    };
    let first = core.list_profiles().unwrap().active;

    let draft = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    model.update(ui.cx, |model, cx| model.create_profile(draft, cx).detach());
    until(ui.cx, "it begins", |cx| model.read_with(cx, |model, _| model.is_switching()));
    // Still in the old one while the new one is loaded.
    model.update(ui.cx, |model, cx| {
        model.open(&b, cx);
        model.go_home(cx);
        model.close(&a, cx);
    });
    until(ui.cx, "the other profile", |cx| model.read_with(cx, |model, _| !model.is_switching()));
    wait(ui.cx, 1000);
    assert_eq!(saved(), Vec::<String>::new());
    model.read_with(ui.cx, |model, _| assert!(model.tabs().tabs().is_empty()));
    assert_eq!(told(&mut ui), Vec::<String>::new());

    model.update(ui.cx, |model, cx| model.switch_profile(&first, cx));
    until(ui.cx, "back", |cx| {
        model.read_with(cx, |model, _| !model.is_switching() && model.active().is_some())
    });
    wait(ui.cx, 100);
    assert_eq!(saved(), [a]);
}

#[gpui_kit::test]
fn what_is_asked_for_from_outside_opens_in_order_and_in_the_next_profile(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let (a, b, c) = (place.repo("a"), place.repo("b"), place.repo("c"));
    let core = model.read_with(cx, |model, _| model.bridge().core().clone());
    let paths = |cx: &mut TestAppContext| {
        model.read_with(cx, |model, _| {
            model.tabs().tabs().iter().map(|tab| tab.path.clone()).collect::<Vec<_>>()
        })
    };
    // By the command that starts GitGud.
    core.open(vec![a.clone(), place.path("missing"), b.clone()]);
    model.update(cx, |model, cx| model.start(cx));
    until(cx, "both are open", |cx| paths(cx).len() == 2);
    assert_eq!(paths(cx), [a.clone(), b.clone()]);
    until(cx, "the last one is in front", |cx| {
        model.read_with(cx, |model, _| model.tabs().active() == Some(b.as_str()))
    });

    // By another start, while the profile changes.
    let draft = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    model.update(cx, |model, cx| model.create_profile(draft, cx).detach());
    until(cx, "it begins", |cx| model.read_with(cx, |model, _| model.is_switching()));
    core.open(vec![c.clone(), a.clone()]);
    until(cx, "both are open", |cx| {
        !model.read_with(cx, |model, _| model.is_switching()) && paths(cx).len() == 2
    });
    assert_eq!(paths(cx), [c, a]);
}

#[gpui_kit::test]
fn settings_that_cannot_be_read_are_not_replaced(cx: &mut TestAppContext) {
    use std::os::windows::fs::OpenOptionsExt as _;
    let place = Place::new(cx);
    let (a, b) = (place.repo("a"), place.repo("b"));
    let before = place.model(cx);
    save_session(&before, Session { tabs: vec![tab(&a)], active: Some(a.clone()) }, cx);
    let file = place.path("config/settings.toml");
    let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();

    let model = place.model(cx);
    let (mut ui, _) = Ui::open(cx, |_, cx| Empty(cx.focus_handle()));
    model.update(ui.cx, |model, cx| model.start(cx));
    ui.with(|_, _| ());
    let unread = |ui: &mut Ui| ui.with(|_, cx| app::notices(cx).read(cx).unread());
    assert!(told(&mut ui)[0].starts_with("GitGud could not load your settings and tabs."));
    assert_eq!(unread(&mut ui), 1);
    // It can be used meanwhile, and is told only once.
    open(&model, &b, ui.cx);
    ui.wait(6000);
    wait(ui.cx, 200);
    assert_eq!(told(&mut ui).len(), 1);

    drop(lock);
    ui.wait(6000);
    until(ui.cx, "the tabs are there", |cx| model.read_with(cx, |model, _| model.tabs().tabs().len() == 2));
    model.read_with(ui.cx, |model, _| assert_eq!(model.tabs().active(), Some(b.as_str())));
    until(ui.cx, "both are saved", |_| {
        std::fs::read_to_string(&file).unwrap().matches("path = ").count() == 2
    });
}

#[gpui_kit::test]
fn a_damaged_file_is_told_about(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    std::fs::create_dir_all(place.path("config")).unwrap();
    std::fs::write(place.path("config/settings.toml"), "this = is not").unwrap();
    let model = place.model(cx);
    let (mut ui, _) = Ui::open(cx, |_, cx| Empty(cx.focus_handle()));
    model.update(ui.cx, |model, cx| model.start(cx));
    let told = told(&mut ui);
    assert_eq!(told.len(), 1);
    assert!(told[0].contains("started from defaults") && told[0].contains("settings.toml"), "{told:?}");
    assert_eq!(ui.with(|_, cx| app::notices(cx).read(cx).unread()), 1);
}

#[gpui_kit::test]
fn drafts_stay_with_their_repository(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let (a, b) = (place.repo("a"), place.repo("b"));
    open(&model, &a, cx);
    cx.update(|cx| {
        app::drafts(cx).update(cx, |drafts, cx| drafts.edit(&a, |draft| draft.summary = "Mine".into(), cx));
    });
    open(&model, &b, cx);
    cx.update(|cx| {
        let drafts = app::drafts(cx);
        let drafts = drafts.read(cx);
        assert_eq!((drafts.get(&a).summary.as_str(), drafts.get(&b).summary.as_str()), ("Mine", ""));
    });
}

// ---- news ----

const PULLS: &str = "/api/v3/repos/example/shop/pulls";
const ISSUES: &str = "/api/graphql";
const MINUTE: i64 = 60_000;

fn on_the_host(number: u64) -> Value {
    json!({
        "number": number, "title": format!("Title {number}"), "state": "open", "draft": false, "body": "",
        "user": { "login": "ana", "avatar_url": "" },
        "head": { "ref": "topic" }, "base": { "ref": "main" },
        "html_url": format!("https://github.invalid/example/shop/{number}"),
        "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
    })
}

fn has_pulls(host: &Host, numbers: &[u64]) {
    host.answers("GET", PULLS, 200, numbers.iter().copied().map(on_the_host).collect());
}

fn has_issues(host: &Host, numbers: &[u64]) {
    let nodes: Value = numbers.iter().copied().map(on_the_host).collect();
    host.answers("POST", ISSUES, 200, json!({ "data": { "repository": { "list": { "nodes": nodes } } } }));
}

fn news_place(cx: &mut TestAppContext) -> (Place, Host, String, Entity<AppModel>) {
    let (place, host) = (Place::new(cx), Host::start());
    let path = place.repo_at(&host, "github");
    has_pulls(&host, &[3]);
    has_issues(&host, &[4]);
    let model = place.model(cx);
    let tabs = vec![tab(&path)];
    save_session(&model, Session { tabs, active: Some(path.clone()) }, cx);
    // The tests say when it is time, and are not to be disturbed by the clock.
    model.update(cx, |model, cx| {
        model.start(cx);
        model.change_settings(|ui| ui.sync.minutes = 100_000, cx);
    });
    open(&model, &path, cx);
    (place, host, path, model)
}

/// Looks at this minute and waits for the answers to both lists.
fn look(model: &Entity<AppModel>, host: &Host, minute: i64, cx: &mut TestAppContext) {
    let before = host.requests().len();
    model.update(cx, |model, cx| model.ask_for_news(minute * MINUTE, cx));
    until(cx, "it is over", |cx| !model.read_with(cx, |model, _| model.is_asking_for_news()));
    assert_eq!(host.requests().len(), before + 2, "both lists");
}

/// What the list at the bell says, newest first.
fn notices(cx: &mut TestAppContext) -> Vec<Facts> {
    cx.update(|cx| app::notices(cx).read(cx).items().iter().map(|notice| notice.facts.clone()).collect())
}

fn numbers(cx: &mut TestAppContext) -> Vec<u64> {
    let number = |facts: &Facts| match facts {
        Facts::Pull { number, .. } | Facts::Issue { number, .. } => *number,
        other => panic!("{other:?}"),
    };
    notices(cx).iter().map(number).collect()
}

#[gpui_kit::test]
fn the_first_look_only_learns(cx: &mut TestAppContext) {
    let (_place, host, _, model) = news_place(cx);
    look(&model, &host, 1, cx);
    assert!(notices(cx).is_empty());
    // Too early for another one.
    model.update(cx, |model, cx| model.ask_for_news(5 * MINUTE, cx));
    wait(cx, 100);
    assert_eq!(host.requests().len(), 2);
}

#[gpui_kit::test]
fn new_ones_are_told_once_oldest_first(cx: &mut TestAppContext) {
    let (_place, host, path, model) = news_place(cx);
    look(&model, &host, 1, cx);
    has_pulls(&host, &[7, 5, 3]);
    has_issues(&host, &[6, 4]);
    look(&model, &host, 7, cx);
    assert_eq!(numbers(cx), [6, 7, 5], "the newest is on top, and pull requests are asked for first");
    let first = notices(cx).pop().unwrap();
    let Facts::Pull { path: of, repo, author, title, .. } = first else { panic!() };
    assert_eq!(
        (of, repo.as_str(), author.as_str(), title.as_str()),
        (path.clone(), "shop", "ana", "Title 5")
    );

    // Not again, also when the host did not answer in between.
    cx.update(|cx| app::notices(cx).update(cx, |all, cx| all.change(cx, |all| all.clear())));
    host.answers("GET", PULLS, 500, json!({}));
    look(&model, &host, 13, cx);
    has_pulls(&host, &[7, 5, 3]);
    look(&model, &host, 19, cx);
    assert!(notices(cx).is_empty());

    // Nor what the user has made.
    let pull = serde_json::from_value::<PullRequest>(json!({
        "number": 8, "title": "Mine", "state": "open", "draft": false, "author": { "login": "me" },
        "source_branch": "topic", "target_branch": "main", "url": "", "labels": [], "body": "", "created_at": "", "updated_at": "",
    }));
    let jump = Jump { host: there(&model, &path, cx), path, pull: pull.unwrap() };
    model.update(cx, |model, cx| model.show_new_pull(jump, cx));
    has_pulls(&host, &[8, 7, 5, 3]);
    look(&model, &host, 25, cx);
    assert!(notices(cx).is_empty());
}

#[gpui_kit::test]
fn more_than_five_are_one_notice(cx: &mut TestAppContext) {
    let (_place, host, path, model) = news_place(cx);
    look(&model, &host, 1, cx);
    has_pulls(&host, &[5, 6, 7, 8, 9, 10]);
    look(&model, &host, 7, cx);
    assert_eq!(notices(cx), [Facts::Pulls { path, repo: "shop".into(), count: 6 }]);
}

#[gpui_kit::test]
fn a_profile_that_was_left_is_not_told(cx: &mut TestAppContext) {
    let (_place, host, _, model) = news_place(cx);
    look(&model, &host, 1, cx);
    has_pulls(&host, &[5]);
    let gate = host.holds(PULLS);
    model.update(cx, |model, cx| model.ask_for_news(7 * MINUTE, cx));
    until(cx, "it is asked", |_| host.requests().len() == 3);
    let work = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    model.update(cx, |model, cx| model.create_profile(work, cx).detach());
    until(cx, "the other profile", |cx| {
        model.read_with(cx, |model, _| !model.is_switching() && model.tabs().tabs().is_empty())
    });
    gate.open();
    wait(cx, 200);
    assert!(notices(cx).is_empty());
    assert_eq!(host.requests().len(), 3, "and the issues are not asked for any more");
}

#[gpui_kit::test]
fn nothing_is_asked_when_nobody_wants_to_know(cx: &mut TestAppContext) {
    let (_place, host, _, model) = news_place(cx);
    let quiet = |minute: i64, cx: &mut TestAppContext| {
        let before = host.requests().len();
        model.update(cx, |model, cx| model.ask_for_news(minute * MINUTE, cx));
        wait(cx, 150);
        assert_eq!(host.requests().len(), before, "at minute {minute}");
    };
    let set = |cx: &mut TestAppContext, change: fn(&mut UiSettings)| {
        model.update(cx, |model, cx| model.change_settings(change, cx));
        wait(cx, 50);
    };
    model.update(cx, |model, cx| model.set_visible(false, cx));
    quiet(1, cx);
    model.update(cx, |model, cx| model.set_visible(true, cx));
    set(cx, |ui| ui.sync.minutes = 0);
    quiet(2, cx);
    set(cx, |ui| {
        ui.sync.minutes = 100_000;
        (ui.notify.pulls, ui.notify.issues) = (false, false);
    });
    quiet(3, cx);
    // One of them is wanted again.
    set(cx, |ui| ui.notify.issues = true);
    model.update(cx, |model, cx| model.ask_for_news(9 * MINUTE, cx));
    until(cx, "the issues", |_| host.count("POST", ISSUES) == 1);
    wait(cx, 100);
    assert_eq!(host.count("GET", PULLS), 0);

    // Hidden while it asks: the second list is left alone.
    set(cx, |ui| ui.notify.pulls = true);
    let gate = host.holds(PULLS);
    model.update(cx, |model, cx| model.ask_for_news(15 * MINUTE, cx));
    until(cx, "the pull requests", |_| host.count("GET", PULLS) == 1);
    model.update(cx, |model, cx| model.set_visible(false, cx));
    gate.open();
    wait(cx, 200);
    assert_eq!(host.count("POST", ISSUES), 1);
}

/// What the core says about the host of that repository now.
fn there(model: &Entity<AppModel>, path: &str, cx: &mut TestAppContext) -> gud_app::hosting::Host {
    let (core, profile) = model.read_with(cx, |model, _| (model.bridge().core().clone(), model.profile_id()));
    runtime().block_on(core.integrations_status(profile, path.into())).unwrap().host.unwrap()
}

fn follow(model: &Entity<AppModel>, facts: Facts, cx: &mut TestAppContext) {
    let notice = Notice { facts, id: "one".into(), at: 0, read: false };
    model.update(cx, |model, cx| model.open_notice(&notice, cx));
}

fn pull_notice(path: &str, number: u64) -> Facts {
    Facts::Pull {
        path: path.into(),
        repo: "shop".into(),
        number,
        title: "One".into(),
        author: "ana".into(),
        url: format!("https://github.invalid/example/shop/{number}"),
    }
}

#[gpui_kit::test]
fn a_notice_opens_its_pull_request(cx: &mut TestAppContext) {
    thread_local!(static OPENED: Cell<Option<String>> = const { Cell::new(None) });
    let (place, host, path, model) = news_place(cx);
    cx.update(|cx| {
        cx.set_global(actions::Browser(|url| {
            OPENED.set(Some(url));
            Ok(())
        }));
    });
    open(&model, &place.repo("other"), cx);
    follow(&model, pull_notice(&path, 3), cx);
    until(cx, "the sidebar is asked for it", |cx| model.read_with(cx, |model, _| model.has_jump(&path)));
    let jump = model.update(cx, |model, _| model.take_jump(&path)).unwrap();
    assert_eq!((jump.host.repo().full_name(), jump.pull.number), ("example/shop".into(), 3));
    assert_eq!(model.read_with(cx, |model, _| model.tabs().active().map(str::to_owned)), Some(path.clone()));

    // It is not among the open ones any more.
    follow(&model, pull_notice(&path, 1), cx);
    until(cx, "its page", |_| {
        OPENED.take().is_some_and(|url| url == "https://github.invalid/example/shop/1")
    });
    assert!(!model.read_with(cx, |model, _| model.has_jump(&path)));

    // The one with this number now is of another repository.
    let Facts::Pull { path: of, repo, number, title, author, .. } = pull_notice(&path, 3) else { panic!() };
    let url = String::from("https://github.invalid/before/shop/3");
    follow(&model, Facts::Pull { path: of, repo, number, title, author, url: url.clone() }, cx);
    until(cx, "its page", |_| OPENED.take().is_some_and(|opened| opened == url));
    assert!(!model.read_with(cx, |model, _| model.has_jump(&path)));

    // `origin` is another repository since the lists were read, and the notice
    // is about that one.
    let mut fork = on_the_host(3);
    fork["html_url"] = "https://github.invalid/me/shop/3".into();
    host.answers("GET", "/api/v3/repos/me/shop/pulls", 200, json!([fork]));
    let origin = git(&path, &["remote", "get-url", "origin"]).trim().replace("example/", "me/");
    git(&path, &["remote", "set-url", "origin", &origin]);
    let Facts::Pull { path: of, repo, number, title, author, .. } = pull_notice(&path, 3) else { panic!() };
    let url = String::from("https://github.invalid/me/shop/3");
    follow(&model, Facts::Pull { path: of, repo, number, title, author, url }, cx);
    until(cx, "the sidebar is asked for it", |cx| model.read_with(cx, |model, _| model.has_jump(&path)));
    let jump = model.update(cx, |model, _| model.take_jump(&path)).unwrap();
    assert_eq!(jump.host.repo().full_name(), "me/shop");
}

/// Switched off, or its tab closed, while the host thinks about it.
#[gpui_kit::test]
fn what_comes_too_late_is_not_told(cx: &mut TestAppContext) {
    let (place, host, path, model) = news_place(cx);
    open(&model, &place.repo("other"), cx);
    look(&model, &host, 1, cx);
    has_pulls(&host, &[5, 3]);
    has_issues(&host, &[6, 4]);
    let ask = |minute: i64, cx: &mut TestAppContext| {
        let (gate, before) = (host.holds(PULLS), host.count("GET", PULLS));
        model.update(cx, |model, cx| model.ask_for_news(minute * MINUTE, cx));
        until(cx, "it is asked", |_| host.count("GET", PULLS) > before);
        gate
    };
    let is_over = |cx: &mut TestAppContext| {
        until(cx, "it is over", |cx| !model.read_with(cx, |model, _| model.is_asking_for_news()));
    };
    let gate = ask(7, cx);
    model.update(cx, |model, cx| model.change_settings(|ui| ui.notify.pulls = false, cx));
    wait(cx, 50);
    gate.open();
    is_over(cx);
    assert_eq!(numbers(cx), [6], "only the issue");
    // Wanted again, it begins with what is there by then.
    model.update(cx, |model, cx| model.ask_for_news(13 * MINUTE, cx));
    until(cx, "only the issues", |_| host.count("POST", ISSUES) == 3);
    is_over(cx);
    model.update(cx, |model, cx| model.change_settings(|ui| ui.notify.pulls = true, cx));
    wait(cx, 50);
    look(&model, &host, 19, cx);
    assert_eq!(numbers(cx), [6]);

    has_pulls(&host, &[8, 5, 3]);
    has_issues(&host, &[9, 6, 4]);
    let asked = host.count("POST", ISSUES);
    let gate = ask(25, cx);
    model.update(cx, |model, cx| model.close(&path, cx));
    gate.open();
    is_over(cx);
    assert_eq!(numbers(cx), [6], "nobody has it open");
    assert_eq!(host.count("POST", ISSUES), asked);
    // It is told when it is open again.
    open(&model, &path, cx);
    look(&model, &host, 31, cx);
    assert_eq!(numbers(cx), [9, 8, 6]);
}

/// The numbers of the new one say nothing about the one before.
#[gpui_kit::test]
fn another_origin_is_no_news(cx: &mut TestAppContext) {
    let (_place, host, path, model) = news_place(cx);
    look(&model, &host, 1, cx);
    const FORK: &str = "/api/v3/repos/me/shop/pulls";
    host.answers("GET", FORK, 200, json!([on_the_host(91), on_the_host(90)]));
    has_issues(&host, &[80]);
    let url = git(&path, &["remote", "get-url", "origin"]).trim().replace("example/", "me/");
    git(&path, &["remote", "set-url", "origin", &url]);
    look(&model, &host, 7, cx);
    assert_eq!(host.count("GET", FORK), 1);
    assert!(notices(cx).is_empty());
    host.answers("GET", FORK, 200, json!([on_the_host(92), on_the_host(91)]));
    look(&model, &host, 13, cx);
    assert_eq!(numbers(cx), [92]);
}

#[gpui_kit::test]
fn a_repository_that_was_closed_opens_again(cx: &mut TestAppContext) {
    let (_place, _host, path, model) = news_place(cx);
    model.update(cx, |model, cx| model.close(&path, cx));
    follow(&model, Facts::Issues { path: path.clone(), repo: "shop".into(), count: 9 }, cx);
    let is_active = |cx: &mut TestAppContext| {
        model.read_with(cx, |model, _| model.tabs().active() == Some(path.as_str()))
    };
    until(cx, "it is open", is_active);
    model.update(cx, |model, cx| model.close(&path, cx));
    follow(&model, pull_notice(&path, 3), cx);
    until(cx, "and with its pull request", |cx| model.read_with(cx, |model, _| model.has_jump(&path)));
}

#[gpui_kit::test]
fn pulled_commits_are_no_news_any_more(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (origin, path) = (place.repo("origin"), place.path("shop"));
    git(&origin, &["clone", "-q", &origin, &path]);
    commit(&origin, "b.txt", "b\n", "Later");
    git(&path, &["fetch", "-q"]);
    let model = place.model(cx);
    model.update(cx, |model, cx| model.start(cx));
    let repo = open(&model, &path, cx);
    let facts =
        Facts::Commits { path: path.clone(), repo: "shop".into(), upstream: "origin/main".into(), count: 1 };
    cx.update(|cx| app::notices(cx).update(cx, |all, cx| all.add(facts, false, cx)));
    let unread = |cx: &mut TestAppContext| cx.update(|cx| app::notices(cx).read(cx).unread());
    refresh(&repo, cx);
    assert_eq!(unread(cx), 1);
    git(&path, &["merge", "-q", "--ff-only", "origin/main"]);
    refresh(&repo, cx);
    assert_eq!(unread(cx), 0);
}
