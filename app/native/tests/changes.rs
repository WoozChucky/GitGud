//! The changed files, the commit box, a commit and conflicts, as a user meets
//! them, with a real core and real repositories.

mod common;

use std::cell::{Cell, RefCell};
use std::os::windows::fs::OpenOptionsExt as _;
use std::rc::Rc;
use std::time::{Duration, Instant};

use common::place::{commit, git, many_commits, soon, until, wait, write, Place};
use common::{has_dictionary, Ui};
use gitgud_native::app::{self, actions, flow, AppModel, RepoState};
use gitgud_native::composer::Composer;
use gitgud_native::shell::{self, Shell};
use gitgud_native::ui::SCROLLBAR;
use gitgud_native::{memory, texts};
use gpui_kit::test::{ElementSnapshot, TestEventExt as _, TestInput, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    point, prelude::*, px, App, Bounds, Context, ElementId, ElementInputHandler, Entity, FocusHandle,
    Focusable, MouseButton, Render, Role, ScrollDelta, TestAppContext, Window,
};
use gud_app::Event;
use gud_git::{StatusEntry, StatusReport};
use gud_store::{ProfileDraft, Session, SessionTab};
use gud_ui_core::changes::{Discard, Side};
use gud_ui_core::menus::Action;
use gud_ui_core::notices::Facts;
use gud_ui_core::repo::Operation;
use gud_ui_core::Save;
use tokio::sync::OwnedMutexGuard;

/// The whole window, with these repositories open and the last one in front.
fn start<'a>(place: &Place, open: &[&str], cx: &'a mut TestAppContext) -> (Ui<'a>, Entity<AppModel>) {
    let model = place.model(cx);
    let ui = start_with(&model, open, cx);
    (ui, model)
}

/// These repositories are open at the next start, the last one in front.
fn were_open(model: &Entity<AppModel>, open: &[&str], cx: &mut TestAppContext) {
    let core = model.read_with(cx, |model, _| model.bridge().core().clone());
    let tab = |path: &&str| SessionTab { path: (*path).into(), alias: None, parent: None };
    let session =
        Session { tabs: open.iter().map(tab).collect(), active: open.last().map(|path| (*path).to_owned()) };
    core.set_session(session, core.list_profiles().unwrap().active).unwrap();
}

fn start_with<'a>(model: &Entity<AppModel>, open: &[&str], cx: &'a mut TestAppContext) -> Ui<'a> {
    were_open(model, open, cx);
    let of = model.clone();
    let (mut ui, _) = Ui::open(cx, |window, cx| Shell::new(&of, window, cx));
    ui.cx.update(shell::init); // after the keys of the fields, as in the program
    ui.with(|_, cx| model.update(cx, |model, cx| model.start(cx)));
    is_read(&mut ui, model);
    ui
}

/// Waits until all of what is in front is there. Its parts come one by one, the
/// conflicts together with the rebase.
fn is_read(ui: &mut Ui, model: &Entity<AppModel>) {
    until(ui.cx, "it is read", |cx| has_all(model, cx));
    ui.with(|_, _| ());
}

fn has_all(model: &Entity<AppModel>, cx: &mut TestAppContext) -> bool {
    model.read_with(cx, |model, cx| {
        model.active().is_some_and(|repo| {
            let data = repo.read(cx).data();
            data.stashes.is_some() && data.graph.is_some() && data.rebase.is_some()
        })
    })
}

fn front(ui: &mut Ui, model: &Entity<AppModel>) -> Entity<RepoState> {
    model.read_with(ui.cx, |model, _| model.active().cloned().unwrap())
}

/// The lines of the list that this is in, from the top.
fn list(ui: &mut Ui, name: &'static str) -> Vec<ElementSnapshot> {
    let name = ElementId::from(name);
    let is_line = |element: &ElementSnapshot| {
        matches!(element.role(), Some(Role::ListBoxOption | Role::TreeItem)) && element.path().contains(&name)
    };
    let mut lines: Vec<_> = ui.elements().into_iter().filter(is_line).collect();
    lines.sort_by_key(|line| line.bounds().top());
    lines
}

fn names(lines: Vec<ElementSnapshot>) -> Vec<String> {
    lines.iter().filter_map(|line| line.label().map(str::to_owned)).collect()
}

/// What is not staged, and what is.
fn both(ui: &mut Ui) -> [Vec<String>; 2] {
    [names(list(ui, "unstaged")), names(list(ui, "staged"))]
}

/// As long as [`until`] waits: other work can make this computer slow.
const PATIENCE: Duration = Duration::from_secs(60);

/// Waits until the lists are like this.
fn are(ui: &mut Ui, unstaged: &[&str], staged: &[&str]) {
    let wanted =
        [unstaged, staged].map(|names| names.iter().map(|name| name.to_string()).collect::<Vec<_>>());
    let start = Instant::now();
    while both(ui) != wanted && start.elapsed() < PATIENCE {
        wait(ui.cx, 10);
    }
    assert_eq!(both(ui), wanted);
}

/// Waits until something has this name.
fn sees(ui: &mut Ui, label: &str) {
    let start = Instant::now();
    while !ui.has(label) {
        assert!(start.elapsed() < PATIENCE, "there is no {label}");
        wait(ui.cx, 10);
    }
}

/// The changed file in the middle.
fn shown(ui: &mut Ui, repo: &Entity<RepoState>) -> Option<(String, Side)> {
    let file = repo.read_with(ui.cx, |repo, _| repo.view().changed_file.clone());
    file.map(|file| (file.path, file.side))
}

fn unstaged(path: &str) -> Option<(String, Side)> {
    Some((path.into(), Side::Unstaged))
}

/// Waits until no command runs and nothing is read any more.
fn is_quiet(ui: &mut Ui, repo: &Entity<RepoState>) {
    until(ui.cx, "nothing runs", |cx| repo.read_with(cx, |repo, _| !repo.operations().is_any()));
    ui.with(|_, _| ());
}

/// Git is busy with the index of this repository until the answer is dropped.
fn busy(ui: &mut Ui, repo: &Entity<RepoState>) -> OwnedMutexGuard<()> {
    let turn = repo.read_with(ui.cx, |repo, _| repo.index_turn());
    soon(turn)
}

/// Something has changed the repository from outside.
fn refresh(ui: &mut Ui, repo: &Entity<RepoState>) {
    ui.with(|_, cx| repo.update(cx, |repo, cx| drop(repo.refresh(gud_ui_core::repo::Scope::All, cx))));
}

/// What went wrong last, as it can be read behind the bell.
fn last_error(cx: &mut App) -> Option<String> {
    match &app::notices(cx).read(cx).items().first()?.facts {
        Facts::Error { text } => Some(text.clone()),
        _ => None,
    }
}

/// Waits until the user is told of an error that begins like this.
fn fails(ui: &mut Ui, repo: &Entity<RepoState>, text: &str) {
    until(ui.cx, text, |cx| cx.update(last_error).is_some_and(|error| error.starts_with(text)));
    is_quiet(ui, repo);
}

/// Another program has this file open and lets nobody read it.
fn taken(path: &str, file: &str) -> std::fs::File {
    let file = std::path::Path::new(path).join(file);
    std::fs::OpenOptions::new().read(true).share_mode(0).open(file).unwrap()
}

/// The files of the last commit.
fn committed_files(path: &str) -> String {
    git(path, &["show", "--name-only", "--format="])
}

/// Gives the keyboard to the lists.
fn to_lists(ui: &mut Ui) {
    tab_to(ui, "Changes");
}

/// The whole window has more to pass by than [`Ui::tab_to`] waits for.
fn tab_to(ui: &mut Ui, name: &str) {
    for _ in 0..60 {
        if ui.focused().last().is_some_and(|focused| focused == name) {
            return;
        }
        ui.press("tab");
    }
    panic!("Tab does not reach {name}");
}

fn right_click(ui: &mut Ui, label: &str) {
    let at = ui.find(label).bounds().center();
    ui.with(|window, cx| window.pointer_down(at, MouseButton::Right, cx));
    ui.with(|window, cx| window.pointer_up(at, MouseButton::Right, cx));
}

/// Nobody has to wait for Git to stage the next file, and Git cannot do two of
/// these at a time.
#[gpui_kit::test]
fn commands_that_change_the_index_take_turns(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let names: Vec<String> = (0..12).map(|at| format!("file-{at:02}")).collect();
    for name in &names {
        write(&path, name, "text\n");
    }
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let ended = Rc::new(RefCell::new(Vec::new()));
    ui.with(|window, cx| {
        for name in names.clone() {
            let ended = ended.clone();
            flow::start(&repo, window, cx, async move |flow| {
                let file = name.clone();
                let work =
                    |core: gud_app::Core, path| async move { core.stage_files(path, vec![file]).await };
                let run = flow.run(Operation::Stage, work).await;
                ended.borrow_mut().push((name, flow.say(run, None)));
            });
        }
    });
    until(ui.cx, "all are done", |_| ended.borrow().len() == names.len());
    let all: Vec<_> = names.iter().map(|name| (name.clone(), true)).collect();
    assert_eq!(*ended.borrow(), all);
    assert_eq!(git(&path, &["diff", "--cached", "--name-only"]).lines().count(), names.len());
}

#[gpui_kit::test]
fn files_are_shown_and_staged_with_the_keyboard(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    commit(&path, "b.txt", "one\n", "Second");
    write(&path, "a.txt", "two\n");
    write(&path, "b.txt", "two\n");
    write(&path, "c.txt", "new\n");
    write(&path, "d.txt", "new\n");
    git(&path, &["add", "d.txt"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    are(&mut ui, &["M a.txt", "M b.txt", "+ c.txt"], &["A d.txt"]);

    to_lists(&mut ui);
    assert_eq!(shown(&mut ui, &repo), None, "only being there shows nothing");
    ui.press("down");
    assert_eq!(shown(&mut ui, &repo), unstaged("b.txt"));
    ui.press("up");
    ui.press("up");
    assert_eq!(shown(&mut ui, &repo), unstaged("a.txt"), "it stays at the end");
    ui.press("enter");
    assert_eq!(shown(&mut ui, &repo), None, "the graph is back");
    ui.press("enter");
    assert_eq!(shown(&mut ui, &repo), unstaged("a.txt"));

    // Each press is for another file, also when Git has not answered yet.
    ui.press("space");
    ui.press("space");
    are(&mut ui, &["+ c.txt"], &["M a.txt", "M b.txt", "A d.txt"]);
    assert_eq!(shown(&mut ui, &repo), Some(("a.txt".into(), Side::Staged)), "it went there too");
    assert_eq!(ui.focused(), ["Changes"]);
    ui.press("space");
    are(
        &mut ui,
        &[],
        &["M a.txt", "M b.txt", "+ c.txt", "A d.txt"]
            .map(|name| name.replace("+ c", "A c"))
            .each_ref()
            .map(String::as_str),
    );
    is_quiet(&mut ui, &repo);
    // From the last one of a list into the other.
    ui.press("end");
    assert_eq!(shown(&mut ui, &repo), Some(("d.txt".into(), Side::Staged)));
    ui.press("space");
    are(&mut ui, &["+ d.txt"], &["M a.txt", "M b.txt", "A c.txt"]);
    ui.press("up");
    ui.press("down");
    assert_eq!(shown(&mut ui, &repo), Some(("c.txt".into(), Side::Staged)));
    assert!(ui.has("Unstage"), "the line with the keyboard has its buttons");
    ui.press("tab");
    assert!(!ui.has("Unstage"), "until the keyboard goes elsewhere");
}

/// It is on its way only until Git has answered.
#[gpui_kit::test]
fn a_file_is_staged_again_after_it_was_unstaged(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    write(&path, "b.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    to_lists(&mut ui);
    for _ in 0..2 {
        ui.press("space");
        are(&mut ui, &[], &["A b.txt"]);
        is_quiet(&mut ui, &repo);
        ui.press("space");
        are(&mut ui, &["+ b.txt"], &[]);
        is_quiet(&mut ui, &repo);
    }
}

#[gpui_kit::test]
fn a_key_that_is_held_shows_the_file_where_it_stops(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    for name in ["b", "c", "d", "e", "f"] {
        write(&path, name, "new\n");
    }
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    to_lists(&mut ui);
    ui.with(|window, cx| window.key_down("down", false, cx));
    assert_eq!(shown(&mut ui, &repo), unstaged("c"));
    ui.with(|window, cx| window.key_down("down", true, cx));
    ui.with(|window, cx| window.key_down("down", true, cx));
    assert_eq!(shown(&mut ui, &repo), unstaged("c"));
    ui.with(|window, cx| window.key_up("down", cx));
    assert_eq!(shown(&mut ui, &repo), unstaged("e"));

    // The keyboard goes elsewhere meanwhile.
    ui.with(|window, cx| window.key_down("up", true, cx));
    ui.with(|window, cx| window.focus_next(cx));
    assert_eq!(shown(&mut ui, &repo), unstaged("d"));
}

#[gpui_kit::test]
fn the_mouse_opens_stages_and_asks(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    write(&path, "a.txt", "two\n");
    write(&path, "b.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    are(&mut ui, &["M a.txt", "+ b.txt"], &[]);
    assert!(!ui.has("Discard changes…"), "only under the mouse");
    ui.click("+ b.txt");
    assert_eq!(shown(&mut ui, &repo), unstaged("b.txt"));
    ui.click("+ b.txt");
    assert_eq!(shown(&mut ui, &repo), None);

    let at = ui.find("M a.txt").bounds().center();
    ui.move_to(at);
    let buttons = |ui: &mut Ui| {
        let labels = ui.elements().into_iter().filter(|element| element.role() == Some(Role::Button));
        let labels = labels.filter_map(|element| element.label().map(str::to_owned));
        labels.filter(|label| ["Stage", "Unstage", "Discard changes…"].contains(&label.as_str())).count()
    };
    assert_eq!(buttons(&mut ui), 4, "of the line below the mouse and of the one with the keyboard");
    ui.click("Stage all");
    are(&mut ui, &[], &["M a.txt", "A b.txt"]);
    assert_eq!(shown(&mut ui, &repo), None, "a button opens nothing");
    ui.click("Unstage all");
    are(&mut ui, &["M a.txt", "+ b.txt"], &[]);

    // A no leaves everything.
    ui.click("Discard all…");
    assert!(ui.is_open());
    ui.press("escape");
    assert_eq!(git(&path, &["status", "--short"]).lines().count(), 2);

    right_click(&mut ui, "M a.txt");
    assert!(ui.has("Copy path") && ui.has("Open in external editor"));
    assert_eq!(shown(&mut ui, &repo), None, "the menu selects nothing");
    ui.move_to(point(px(5.), px(600.)));
    assert_eq!(buttons(&mut ui), 2, "the file stays marked while its menu is open");
    ui.press("escape");
    ui.click("Commit summary");
    assert_eq!(buttons(&mut ui), 0, "and not any longer");
    right_click(&mut ui, "M a.txt");
    ui.press("up"); // to the last one
    ui.press("enter");
    ui.click("Discard");
    are(&mut ui, &["+ b.txt"], &[]);
    sees(&mut ui, "Changes discarded."); // which is said after the lists show it

    // The keyboard opens the same menu where it is.
    ui.click("+ b.txt");
    ui.press("shift-f10");
    assert!(ui.has("Copy path"));
    ui.press("escape");
    assert_eq!(ui.focused(), ["Changes"]);
    is_quiet(&mut ui, &repo);
}

#[gpui_kit::test]
fn files_can_be_in_folders(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    std::fs::create_dir_all(format!("{path}/src/ui")).unwrap();
    for name in ["src/ui/x.rs", "src/b.rs", "z.txt"] {
        write(&path, name, "new\n");
    }
    git(&path, &["add", "src/b.rs"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    are(&mut ui, &["+ src/ui/x.rs", "+ z.txt"], &["A src/b.rs"]);
    ui.click("Tree");
    are(&mut ui, &["src/", "ui/", "+ src/ui/x.rs", "+ z.txt"], &["src/", "A src/b.rs"]);

    to_lists(&mut ui);
    ui.press("right");
    ui.press("right");
    assert_eq!(shown(&mut ui, &repo), unstaged("src/ui/x.rs"));
    ui.press("left");
    ui.press("left");
    are(&mut ui, &["src/", "ui/", "+ z.txt"], &["src/", "A src/b.rs"]);
    ui.press("left");
    ui.press("enter");
    are(&mut ui, &["src/", "+ z.txt"], &["src/"]);
    ui.press("down");
    assert_eq!(shown(&mut ui, &repo), unstaged("z.txt"));
    let closed = list(&mut ui, "staged").remove(0);
    assert_eq!(closed.expanded(), Some(false));
    ui.click_at(closed.bounds().center());
    are(&mut ui, &["src/", "ui/", "+ z.txt"], &["src/", "A src/b.rs"]);
    // After staging the keyboard is on a file, not on a folder.
    to_lists(&mut ui);
    ui.click("+ z.txt");
    ui.press("space");
    are(&mut ui, &["src/", "ui/"], &["src/", "A src/b.rs", "A z.txt"]);
}

fn many(files: usize) -> Vec<StatusEntry> {
    (0..files).map(|at| StatusEntry::Untracked { path: format!("folder/{at:04}") }).collect()
}

/// Many files are put into folders in the background, and may be ready after
/// the few that came later.
#[gpui_kit::test]
fn an_old_list_does_not_replace_a_newer_one(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click("Tree");
    let set = |ui: &mut Ui, entries| {
        repo.update(ui.cx, |repo, cx| {
            let now = repo.data().clone();
            let status = StatusReport { entries, ..now.status.as_deref().unwrap().clone() };
            repo.set_data(app::Data { status: Some(status.into()), ..now }, cx);
        });
    };
    set(&mut ui, many(1500));
    set(&mut ui, vec![StatusEntry::Untracked { path: "new".into() }]);
    ui.with(|_, _| ());
    assert_eq!(both(&mut ui)[0], ["+ new"]);
    // Alone they do arrive.
    set(&mut ui, many(1500));
    ui.with(|_, _| ());
    assert_eq!(both(&mut ui)[0][..2], ["folder/", "+ folder/0000"]);
}

/// How the lists share their room is the same for every repository, and the
/// next time.
#[gpui_kit::test]
fn the_share_of_the_lists_is_remembered(cx: &mut TestAppContext) {
    const SPLITTER: &str = "Resize the unstaged and staged files";
    let place = Place::new(cx);
    let path = place.repo("a");
    write(&path, "b.txt", "new\n");
    let model = place.model(cx);
    let save = Save { key: "gg.split.changes".into(), value: 30.into() };
    cx.update(|cx| memory::set(save, cx));
    let mut ui = start_with(&model, &[&path], cx);
    let share = |ui: &mut Ui| ui.find(SPLITTER).numeric_value();
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let kept = || core.ui_state_all().unwrap().values["gg.split.changes"].as_f64();
    assert_eq!(share(&mut ui), Some(30.));
    tab_to(&mut ui, SPLITTER);
    ui.press("down");
    assert_eq!((share(&mut ui), kept()), (Some(32.), Some(32.)));
    let from = ui.find(SPLITTER).bounds().center();
    let to = from + point(px(0.), px(60.));
    ui.with(|window, cx| window.pointer_down(from, MouseButton::Left, cx));
    ui.with(|window, cx| window.pointer_move(to, Some(MouseButton::Left), cx));
    ui.with(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
    let at = ui.find(SPLITTER).bounds().center();
    assert!((at.y - to.y).abs() < px(2.), "{at:?} instead of {to:?}");
    assert_eq!(kept().map(f64::round), share(&mut ui));
    assert!(share(&mut ui) > Some(35.));
}

/// Solving a conflict stages it, nothing else does.
#[gpui_kit::test]
fn conflicts_are_not_staged_by_mistake(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "base\n");
    write(&path, "new.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    are(&mut ui, &["! a.txt", "+ new.txt"], &["! a.txt"]);
    let line = list(&mut ui, "unstaged").remove(0);
    ui.click_at(line.bounds().center());
    ui.press("space");
    ui.click("Stage all");
    are(&mut ui, &["! a.txt"], &["A new.txt", "! a.txt"]);
    is_quiet(&mut ui, &repo);
    assert!(git(&path, &["status", "--short"]).contains("UU a.txt"));
}

// ---- the commit box ----

const SUMMARY: &str = "Commit summary";
const DESCRIPTION: &str = "Description (optional)";

fn text(ui: &mut Ui, field: &str) -> String {
    let fields = ui.elements().into_iter().filter(|element| {
        element.label() == Some(field)
            && matches!(element.role(), Some(Role::TextInput | Role::MultilineTextInput))
    });
    fields.filter_map(|field| field.value().map(str::to_owned)).next().unwrap_or_default()
}

/// The commit button: what it says, and whether it can be pressed.
fn button(ui: &mut Ui) -> (String, bool) {
    let id = ElementId::from("commit");
    let button = ui.elements().into_iter().find(|element| element.path().last() == Some(&id)).unwrap();
    (button.label().unwrap().to_owned(), button.disabled() != Some(true))
}

fn says(label: &str, enabled: bool) -> (String, bool) {
    (label.into(), enabled)
}

fn draft(ui: &mut Ui, path: &str) -> gud_ui_core::drafts::CommitDraft {
    ui.with(|_, cx| app::drafts(cx).read(cx).get(path).clone())
}

/// Waits until the last commit is this one, and the window knows it.
fn committed(ui: &mut Ui, repo: &Entity<RepoState>, path: &str, message: &str) {
    let last = ["for-each-ref", "--format=%(contents)", "refs/heads"];
    until(ui.cx, message, |_| git(path, &last) == message);
    is_quiet(ui, repo);
}

#[gpui_kit::test]
fn a_commit_is_written_and_made(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    write(&path, "a.txt", "two\n");
    write(&path, "b.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    assert_eq!(button(&mut ui), says("Stage all and commit (2)", false), "without a message");
    ui.click(SUMMARY);
    ui.write("Ação");
    assert_eq!(button(&mut ui), says("Stage all and commit (2)", true));
    ui.press("enter");
    ui.press("tab");
    assert_eq!(ui.focused(), [DESCRIPTION], "Enter does nothing, and Tab goes on");
    ui.write("Why");
    ui.press("enter");
    ui.write("and how");
    ui.press("ctrl-enter");
    committed(&mut ui, &repo, &path, "Ação\n\nWhy\nand how");
    assert!(ui.has("Committed."));
    assert_eq!((text(&mut ui, SUMMARY), text(&mut ui, DESCRIPTION)), Default::default());
    assert_eq!(button(&mut ui), says("Commit", false));
    are(&mut ui, &[], &[]);
    assert_eq!(committed_files(&path), "a.txt\nb.txt");

    // Only what is staged, when something is.
    write(&path, "a.txt", "three\n");
    write(&path, "b.txt", "three\n");
    git(&path, &["add", "a.txt"]);
    refresh(&mut ui, &repo);
    are(&mut ui, &["M b.txt"], &["M a.txt"]);
    ui.click(SUMMARY);
    ui.write("One");
    ui.click("Sign off");
    assert_eq!(button(&mut ui), says("Commit 1 staged", true));
    ui.click(SUMMARY);
    ui.press("ctrl-enter");
    committed(&mut ui, &repo, &path, "One\n\nSigned-off-by: Test <test@example.com>");
    are(&mut ui, &["M b.txt"], &[]);
    assert!(draft(&mut ui, &path).sign_off, "that stays");
}

/// Each repository has a message of its own, whatever is typed, undone, or
/// answers late.
#[gpui_kit::test]
fn a_message_stays_with_its_repository(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (a, b) = (place.repo("a"), place.repo("b"));
    let (mut ui, model) = start(&place, &[&a, &b], cx);
    ui.click(SUMMARY);
    ui.write("For b");
    ui.click("a");
    is_read(&mut ui, &model);
    assert_eq!(text(&mut ui, SUMMARY), "");
    ui.press("ctrl-z");
    ui.click(SUMMARY);
    ui.write("For a");
    ui.press("tab");
    ui.write("More");
    ui.click("b");
    assert_eq!((text(&mut ui, SUMMARY), text(&mut ui, DESCRIPTION)), ("For b".into(), String::new()));
    // The message of the last commit arrives when the other one is in front.
    ui.click(SUMMARY);
    ui.press("ctrl-a");
    ui.press("backspace");
    ui.click("Amend last commit");
    ui.click("a");
    until(ui.cx, "the message is there", |cx| {
        cx.update(|cx| app::drafts(cx).read(cx).get(&b).summary == "First")
    });
    assert_eq!((text(&mut ui, SUMMARY), text(&mut ui, DESCRIPTION)), ("For a".into(), "More".into()));
    let of_a = draft(&mut ui, &a);
    assert!(of_a.summary == "For a" && !of_a.amend);
    ui.click("b");
    assert_eq!(text(&mut ui, SUMMARY), "First");
}

#[gpui_kit::test]
fn the_last_commit_is_amended(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    commit(&path, "b.txt", "one\n", "Second\n\nWith more");
    write(&path, "a.txt", "two\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click("Amend last commit");
    until(ui.cx, "the message is there", |cx| {
        cx.update(|cx| !app::drafts(cx).read(cx).get(&path).summary.is_empty())
    });
    assert_eq!((text(&mut ui, SUMMARY), text(&mut ui, DESCRIPTION)), ("Second".into(), "With more".into()));
    assert_eq!(button(&mut ui), says("Amend commit", true));
    ui.click(SUMMARY);
    ui.write("!"); // at the end or in front, which is all the same here
    let message = draft(&mut ui, &path).message();
    ui.press("ctrl-enter");
    assert!(ui.is_open(), "it asks first");
    ui.press("escape");
    is_quiet(&mut ui, &repo);
    assert_eq!(git(&path, &["log", "-1", "--format=%s"]), "Second");
    assert_eq!(draft(&mut ui, &path).message(), message, "a no loses nothing");
    ui.click(SUMMARY);
    ui.press("ctrl-enter");
    ui.press("enter");
    committed(&mut ui, &repo, &path, &message);
    assert_eq!(git(&path, &["rev-list", "--count", "HEAD"]), "2");
    are(&mut ui, &["M a.txt"], &[]);
    assert!(!draft(&mut ui, &path).amend);

    // Somebody makes a commit in a terminal: amending was meant for another.
    ui.click("Amend last commit");
    until(ui.cx, "the message is there", |cx| {
        cx.update(|cx| !app::drafts(cx).read(cx).get(&path).summary.is_empty())
    });
    commit(&path, "c.txt", "one\n", "Third");
    refresh(&mut ui, &repo);
    until(ui.cx, "it is taken back", |cx| {
        cx.update(|cx| {
            let draft = app::drafts(cx).read(cx).get(&path);
            !draft.amend && draft.summary.is_empty()
        })
    });
}

/// A commit that somebody made in a terminal is not replaced, also when nobody
/// has noticed it yet.
#[gpui_kit::test]
fn amending_does_not_replace_another_commit(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click("Amend last commit");
    until(ui.cx, "the message is there", |cx| {
        cx.update(|cx| app::drafts(cx).read(cx).get(&path).summary == "First")
    });
    ui.click(SUMMARY);
    ui.press("ctrl-a");
    ui.write("Better");
    ui.press("ctrl-enter");
    assert!(ui.is_open(), "it asks first");
    let other = commit(&path, "b.txt", "new\n", "Second");
    ui.press("enter");
    fails(&mut ui, &repo, "another commit is checked out by now");
    assert_eq!(git(&path, &["rev-parse", "HEAD"]), other);
    assert_eq!(text(&mut ui, SUMMARY), "Better");
}

/// Nobody knows which commit was meant.
#[gpui_kit::test]
fn nothing_is_amended_without_knowing_what(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let head = git(&path, &["rev-parse", "HEAD"]);
    ui.with(|_, cx| {
        app::drafts(cx).update(cx, |drafts, cx| {
            drafts.edit(
                &path,
                |draft| (draft.amend, draft.head, draft.summary) = (true, None, "Better".into()),
                cx,
            );
        });
    });
    ui.click(SUMMARY);
    ui.press("ctrl-enter");
    assert!(ui.is_open(), "it asks first");
    ui.press("enter");
    fails(&mut ui, &repo, "There is a newer commit by now, so nothing was amended.");
    assert_eq!(git(&path, &["rev-parse", "HEAD"]), head);
    assert_eq!(text(&mut ui, SUMMARY), "Better");
}

/// Asks first, so that a no leaves everything as it was, and stages only what
/// the button has said.
#[gpui_kit::test]
fn a_no_stages_nothing(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    git(&path, &["checkout", "-q", "--detach"]);
    write(&path, "b.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click(SUMMARY);
    ui.write("Detached");
    ui.click("Stage all and commit (1)");
    assert!(ui.is_open());
    ui.press("escape");
    is_quiet(&mut ui, &repo);
    assert_eq!(git(&path, &["status", "--short"]), "?? b.txt");
    assert_eq!(git(&path, &["rev-list", "--count", "HEAD"]), "1");
    assert_eq!(text(&mut ui, SUMMARY), "Detached");

    // A file that comes while it asks is not in what the button has said.
    ui.click("Stage all and commit (1)");
    write(&path, "later.txt", "new\n");
    refresh(&mut ui, &repo);
    are(&mut ui, &["+ b.txt", "+ later.txt"], &[]);
    ui.press("enter");
    until(ui.cx, "it is committed", |_| git(&path, &["log", "-1", "--format=%s"]) == "Detached");
    is_quiet(&mut ui, &repo);
    assert_eq!(committed_files(&path), "b.txt");
    are(&mut ui, &["+ later.txt"], &[]);
}

/// Space goes on at once, and so can the user: what it stages counts, although
/// the lists do not show it yet.
#[gpui_kit::test]
fn a_commit_waits_for_what_is_being_staged(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    for name in ["b.txt", "c.txt", "d.txt"] {
        write(&path, name, "new\n");
    }
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click(SUMMARY);
    ui.write("Only b");
    to_lists(&mut ui);
    let turn = busy(&mut ui, &repo);
    ui.press("space");
    ui.click(SUMMARY);
    ui.press("ctrl-enter");
    assert_eq!(button(&mut ui), says("Stage all and commit (3)", false), "it is on its way");
    drop(turn);
    committed(&mut ui, &repo, &path, "Only b");
    assert_eq!(committed_files(&path), "b.txt");
    are(&mut ui, &["+ c.txt", "+ d.txt"], &[]);
    assert_eq!(text(&mut ui, SUMMARY), "");

    // The other way round nothing is left, and everything is not what the
    // button has said.
    git(&path, &["add", "c.txt"]);
    refresh(&mut ui, &repo);
    are(&mut ui, &["+ d.txt"], &["A c.txt"]);
    ui.write("Only c");
    ui.click("A c.txt");
    let turn = busy(&mut ui, &repo);
    ui.press("space");
    ui.click(SUMMARY);
    assert_eq!(button(&mut ui), says("Commit 1 staged", true));
    ui.press("ctrl-enter");
    drop(turn);
    sees(&mut ui, "Nothing was committed: the staged files have just changed.");
    assert_eq!(button(&mut ui), says("Stage all and commit (2)", true));
    assert_eq!(text(&mut ui, SUMMARY), "Only c");
    assert_eq!(git(&path, &["rev-list", "--count", "HEAD"]), "2");
    assert_eq!(git(&path, &["status", "--short"]), "?? c.txt\n?? d.txt");
}

/// Not what the user meant: neither everything instead of the file, nor the
/// rest without it.
#[gpui_kit::test]
fn nothing_is_committed_when_staging_before_it_fails(cx: &mut TestAppContext) {
    const STOPPED: &str = "Nothing was committed, because the step before it failed: ";
    let place = Place::new(cx);
    let path = place.repo("a");
    for name in ["b.txt", "c.txt", "d.txt"] {
        write(&path, name, "new\n");
    }
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let commits = || git(&path, &["rev-list", "--count", "HEAD"]);
    let stage_and_commit = |ui: &mut Ui| {
        ui.with(|_, cx| app::notices(cx).update(cx, |notices, cx| notices.change(cx, |all| all.clear())));
        ui.click("+ b.txt");
        let turn = busy(ui, &repo);
        ui.press("space");
        ui.click(SUMMARY);
        ui.press("ctrl-enter");
        let other = taken(&path, "b.txt");
        drop(turn);
        fails(ui, &repo, STOPPED);
        drop(other);
    };
    // A command that changes nothing, such as for a part of a file that is no
    // longer the same: all files could be staged now.
    ui.click(SUMMARY);
    ui.write("With b");
    let turn = busy(&mut ui, &repo);
    ui.with(|window, cx| {
        flow::start(&repo, window, cx, async move |flow| {
            let work = |_, _| async move { Err::<(), _>("refused".to_owned()) };
            let ended = flow.run(Operation::StageHunk, work).await;
            flow.say(ended, None);
        });
    });
    ui.press("ctrl-enter");
    drop(turn);
    fails(&mut ui, &repo, &format!("{STOPPED}refused"));
    assert_eq!(commits(), "1");
    assert_eq!(git(&path, &["status", "--short"]), "?? b.txt\n?? c.txt\n?? d.txt");

    stage_and_commit(&mut ui);
    let said = ui.cx.update(last_error).unwrap();
    assert!(said.starts_with(STOPPED) && said.contains("b.txt"), "{said}");
    assert!(ui.has(&said), "it is the message that shows");
    assert_eq!(commits(), "1");
    assert_eq!(git(&path, &["status", "--short"]), "?? b.txt\n?? c.txt\n?? d.txt");
    assert_eq!(text(&mut ui, SUMMARY), "With b");
    assert_eq!(button(&mut ui), says("Stage all and commit (3)", true));

    git(&path, &["add", "d.txt"]);
    refresh(&mut ui, &repo);
    are(&mut ui, &["+ b.txt", "+ c.txt"], &["A d.txt"]);
    stage_and_commit(&mut ui);
    assert_eq!(commits(), "1");
    assert_eq!(text(&mut ui, SUMMARY), "With b");
    assert_eq!(button(&mut ui), says("Commit 1 staged", true));

    // The user knows of it now, and tries again.
    ui.click("+ b.txt");
    ui.press("space");
    ui.click(SUMMARY);
    ui.press("ctrl-enter");
    committed(&mut ui, &repo, &path, "With b");
    assert_eq!(committed_files(&path), "b.txt\nd.txt");
}

/// Holds back what Git does until [`let_on`]: the second part of a hook, or of
/// what a file goes through when it is staged. Not for ever, or it would outlive
/// a test that fails.
const HOLD: &str =
    "touch .git/begun; n=0; while [ ! -e .git/go ] && [ $n -lt 400 ]; do sleep 0.05; n=$((n+1)); done";

fn let_on(path: &str) {
    write(path, ".git/go", "");
}

/// Staging any file takes until [`let_on`].
fn stages_slowly(path: &str) {
    write(path, ".git/slow.sh", &format!("{HOLD}\ncat\n"));
    git(path, &["config", "filter.slow.clean", "sh .git/slow.sh"]);
    write(path, ".git/info/attributes", "*.slow filter=slow\n");
}

fn has_begun(ui: &mut Ui, path: &str) {
    let begun = std::path::Path::new(path).join(".git/begun");
    until(ui.cx, "it has begun", |_| begun.exists());
}

fn count(path: &str) -> String {
    git(path, &["rev-list", "--count", "--all"])
}

/// The box is another one after a commit was looked at.
#[gpui_kit::test]
fn a_second_press_makes_no_second_commit(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    stages_slowly(&path);
    write(&path, "b.slow", "new\n");
    write(&path, "c.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let first = git(&path, &["rev-parse", "HEAD"]);
    ui.click(SUMMARY);
    ui.write("Only b");
    to_lists(&mut ui);
    ui.press("space");
    ui.click(SUMMARY);
    ui.press("ctrl-enter");
    has_begun(&mut ui, &path);
    ui.with(|_, cx| repo.update(cx, |repo, cx| repo.select(Some(first), cx)));
    ui.with(|_, cx| repo.update(cx, |repo, cx| repo.select(None, cx)));
    assert_eq!(button(&mut ui), says("Stage all and commit (2)", false), "one is under way");
    ui.click(SUMMARY);
    ui.press("ctrl-enter");

    // Nor when the tab was closed and is back.
    ui.with(|_, cx| model.update(cx, |model, cx| model.close(&path, cx)));
    ui.with(|_, cx| model.update(cx, |model, cx| model.open(&path, cx)));
    is_read(&mut ui, &model);
    let repo = front(&mut ui, &model);
    assert_eq!(text(&mut ui, SUMMARY), "Only b");
    assert_eq!(button(&mut ui), says("Stage all and commit (2)", false));
    ui.click(SUMMARY);
    ui.press("ctrl-enter");
    let_on(&path);
    committed(&mut ui, &repo, &path, "Only b");
    are(&mut ui, &["+ c.txt"], &[]);
    assert_eq!(count(&path), "2");
    assert_eq!(committed_files(&path), "b.slow");
    assert_eq!(text(&mut ui, SUMMARY), "");
}

/// Every one of them has to have worked, not only the last.
#[gpui_kit::test]
fn a_failure_counts_although_the_next_file_was_staged(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    write(&path, "b.txt", "new\n");
    write(&path, "c.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click(SUMMARY);
    ui.write("Both");
    to_lists(&mut ui);
    let turn = busy(&mut ui, &repo);
    ui.press("space");
    ui.press("space");
    ui.click(SUMMARY);
    ui.press("ctrl-enter");
    let other = taken(&path, "b.txt");
    drop(turn);
    fails(&mut ui, &repo, "Nothing was committed, because the step before it failed: ");
    drop(other);
    are(&mut ui, &["+ b.txt"], &["A c.txt"]);
    assert_eq!(count(&path), "1");
    assert_eq!(text(&mut ui, SUMMARY), "Both");
}

/// Whoever staged it is not asked for a name, but a commit has one.
#[gpui_kit::test]
fn a_commit_is_not_made_in_the_name_of_another_profile(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    stages_slowly(&path);
    write(&path, "b.slow", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click(SUMMARY);
    ui.write("Second");
    ui.press("ctrl-enter");
    has_begun(&mut ui, &path);

    // One that is not there cannot be chosen, and that stops nothing.
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile("gone", cx)));
    until(ui.cx, "that is over", |cx| model.read_with(cx, |model, _| !model.is_switching()));
    let_on(&path);
    committed(&mut ui, &repo, &path, "Second");

    std::fs::remove_file(std::path::Path::new(&path).join(".git/go")).unwrap();
    std::fs::remove_file(std::path::Path::new(&path).join(".git/begun")).unwrap();
    // Or Git would look at the other one through it, to see what has changed.
    write(&path, ".git/info/attributes", "c.slow filter=slow\n");
    write(&path, "c.slow", "new\n");
    refresh(&mut ui, &repo);
    are(&mut ui, &["+ c.slow"], &[]);
    ui.click(SUMMARY);
    ui.write("Third");
    ui.press("ctrl-enter");
    has_begun(&mut ui, &path);
    let work = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    model.update(ui.cx, |model, cx| model.create_profile(work, cx).detach());
    until(ui.cx, "the other profile", |cx| {
        model.read_with(cx, |model, _| !model.is_switching() && model.tabs().tabs().is_empty())
    });
    let_on(&path);
    let text = "Nothing was committed in a, because the profile was switched. The message is still there.";
    until(ui.cx, "it is told", |cx| cx.update(last_error).as_deref() == Some(text));
    assert_eq!(count(&path), "2");
    assert_eq!(git(&path, &["status", "--short"]), "A  c.slow");
    assert_eq!(draft(&mut ui, &path).summary, "Third");
}

/// The core takes the other profile before the window knows whether it can.
#[gpui_kit::test]
fn a_commit_waits_until_the_profile_is_known(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    write(&path, "b.txt", "new\n");
    write(&path, "c.txt", "new\n");
    git(&path, &["add", "b.txt"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let press = |ui: &mut Ui, message: &str| {
        ui.click(SUMMARY);
        ui.write(message);
        let turn = busy(ui, &repo);
        ui.press("ctrl-enter");
        turn
    };
    let turn = press(&mut ui, "Second");
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile("gone", cx)));
    drop(turn);
    committed(&mut ui, &repo, &path, "Second");

    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let work = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    let profiles = core.create_profile(work).unwrap();
    let other = profiles.profiles.iter().find(|one| one.id != profiles.active).unwrap().id.clone();
    git(&path, &["add", "c.txt"]);
    refresh(&mut ui, &repo);
    are(&mut ui, &[], &["A c.txt"]);
    let turn = press(&mut ui, "Third");
    ui.with(|_, cx| {
        model.update(cx, |model, cx| model.switch_profile(&other, cx));
        drop(turn);
    });
    let text = "Nothing was committed in a, because the profile was switched. The message is still there.";
    until(ui.cx, "it is told", |cx| cx.update(last_error).as_deref() == Some(text));
    assert_eq!(count(&path), "2");
}

#[gpui_kit::test]
fn a_commit_goes_only_to_the_branch_that_was_shown(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    git(&path, &["branch", "other"]);
    stages_slowly(&path);
    write(&path, "b.slow", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click(SUMMARY);
    ui.write("Second");
    ui.press("ctrl-enter");
    has_begun(&mut ui, &path);
    // Somebody does it in a terminal.
    git(&path, &["symbolic-ref", "HEAD", "refs/heads/other"]);
    let_on(&path);
    fails(&mut ui, &repo, "Nothing was committed, because something else has been checked out meanwhile.");
    assert_eq!(count(&path), "1");
    assert_eq!(text(&mut ui, SUMMARY), "Second");

    // The user sees the other one now.
    until(ui.cx, "it shows", |cx| {
        repo.read_with(cx, |repo, _| repo.data().status.as_ref().unwrap().branch.as_deref() == Some("other"))
    });
    ui.with(|_, _| ());
    ui.click(SUMMARY);
    ui.press("ctrl-enter");
    until(ui.cx, "it is committed", |_| git(&path, &["log", "-1", "--format=%s", "other"]) == "Second");
    is_quiet(&mut ui, &repo);
}

/// Without a branch there is no name that tells one place from another.
#[gpui_kit::test]
fn a_commit_without_a_branch_goes_only_on_the_commit_that_was_shown(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let first = git(&path, &["rev-parse", "HEAD"]);
    commit(&path, "a.txt", "two\n", "Second");
    git(&path, &["checkout", "-q", "--detach"]);
    stages_slowly(&path);
    write(&path, "b.slow", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click(SUMMARY);
    ui.write("Third");
    ui.press("ctrl-enter");
    ui.press("enter"); // the question whether it may be without a branch
    has_begun(&mut ui, &path);
    git(&path, &["update-ref", "--no-deref", "HEAD", &first]);
    let_on(&path);
    fails(&mut ui, &repo, "Nothing was committed, because something else has been checked out meanwhile.");
    assert_eq!(git(&path, &["rev-parse", "HEAD"]), first);
    assert_eq!(text(&mut ui, SUMMARY), "Third");

    // That one is shown now.
    ui.click(SUMMARY);
    ui.press("ctrl-enter");
    ui.press("enter");
    until(ui.cx, "it is committed", |_| git(&path, &["log", "-1", "--format=%s"]) == "Third");
    is_quiet(&mut ui, &repo);
    assert_eq!(git(&path, &["rev-parse", "HEAD~1"]), first);
}

/// The button has said which files it takes. One that is staged while it does
/// so has to wait.
#[gpui_kit::test]
fn nothing_comes_between_staging_everything_and_the_commit(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    stages_slowly(&path);
    write(&path, "b.slow", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click(SUMMARY);
    ui.write("Only b");
    ui.press("ctrl-enter");
    has_begun(&mut ui, &path);
    write(&path, "d.txt", "new\n");
    refresh(&mut ui, &repo);
    sees(&mut ui, "+ d.txt");
    ui.click("+ d.txt");
    ui.press("space");
    let_on(&path);
    committed(&mut ui, &repo, &path, "Only b");
    assert_eq!(committed_files(&path), "b.slow");
    are(&mut ui, &[], &["A d.txt"]);
}

/// Git may still need long for what it does. Nobody has to wait for that to
/// know, nor to commit in the other profile.
#[gpui_kit::test]
fn a_commit_that_waits_is_dropped_at_once_with_its_profile(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    stages_slowly(&path);
    write(&path, "b.slow", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    ui.click("+ b.slow");
    ui.press("space");
    has_begun(&mut ui, &path);
    ui.click(SUMMARY);
    ui.write("Second");
    ui.press("ctrl-enter");
    let work = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    model.update(ui.cx, |model, cx| model.create_profile(work, cx).detach());
    until(ui.cx, "the other profile", |cx| {
        model.read_with(cx, |model, _| !model.is_switching() && model.tabs().tabs().is_empty())
    });
    let text = "Nothing was committed in a, because the profile was switched. The message is still there.";
    assert_eq!(ui.cx.update(last_error).as_deref(), Some(text));

    ui.with(|_, cx| model.update(cx, |model, cx| model.open(&path, cx)));
    is_read(&mut ui, &model);
    let repo = front(&mut ui, &model);
    assert_eq!(doing(&mut ui).as_deref(), Some("Stage…"));
    ui.click(SUMMARY);
    ui.press("ctrl-a");
    ui.write("Of the other");
    ui.press("ctrl-enter");
    assert_eq!(doing(&mut ui).as_deref(), Some("Stage… Waiting: Commit"));
    assert_eq!(count(&path), "1");
    let_on(&path);
    committed(&mut ui, &repo, &path, "Of the other");
    assert_eq!(count(&path), "2");
}

/// The core takes the other one before the window knows.
#[gpui_kit::test]
fn nothing_begins_while_the_profile_is_being_switched(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    write(&path, "b.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let work = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    let profiles = core.create_profile(work).unwrap();
    let other = profiles.profiles.iter().find(|one| one.id != profiles.active).unwrap().id.clone();
    ui.click(SUMMARY);
    ui.write("Second");
    let turn = busy(&mut ui, &repo);
    ui.press("ctrl-enter");
    // The core is held up, so that switching takes as long as it is wanted.
    let (go_on, goes_on) = std::sync::mpsc::channel::<()>();
    let held = core.run_ordered(move |_| {
        let _ = goes_on.recv();
        Ok(())
    });
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(&other, cx)));
    // One that asks nothing first, and is given to the core at once.
    let has_begun = std::rc::Rc::new(std::cell::Cell::new(false));
    let begins = has_begun.clone();
    ui.with(|window, cx| {
        flow::start(&repo, window, cx, async move |flow| {
            let work = move |_, _| {
                begins.set(true);
                async { Ok::<_, String>(()) }
            };
            let _ = flow.run(Operation::Fetch, work).await;
        });
    });
    drop(turn);
    ui.wait(500);
    assert_eq!(git(&path, &["status", "--short"]), "?? b.txt", "nobody knows yet for whom");
    repo.read_with(ui.cx, |repo, _| assert!(repo.is_committing()));
    drop(go_on);
    soon(held).unwrap();
    let text = "Nothing was committed in a, because the profile was switched. The message is still there.";
    until(ui.cx, "it is told", |cx| cx.update(last_error).as_deref() == Some(text));
    ui.wait(100);
    assert_eq!((count(&path), git(&path, &["status", "--short"])), ("1".into(), "?? b.txt".into()));
    assert!(!has_begun.get());
}

const OTHER_PROFILE: &str = "Nothing was sent or changed, because another profile is active by now.";

/// Chooses another profile, which comes when the sender is dropped.
fn switch_slowly(ui: &mut Ui, model: &Entity<AppModel>, id: &str) -> std::sync::mpsc::Sender<()> {
    let (go_on, goes_on) = std::sync::mpsc::channel::<()>();
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    drop(core.run_ordered(move |_| {
        let _ = goes_on.recv();
        Ok(())
    }));
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(id, cx)));
    assert!(model.read_with(ui.cx, |model, _| model.is_switching()));
    go_on
}

fn work_profile(ui: &mut Ui, model: &Entity<AppModel>) -> String {
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let work = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    let profiles = core.create_profile(work).unwrap();
    profiles.profiles.iter().find(|one| one.id != profiles.active).unwrap().id.clone()
}

/// Its settings cannot be read, or make no sense.
#[gpui_kit::test]
fn everything_goes_on_after_a_profile_that_does_not_come(cx: &mut TestAppContext) {
    use std::os::windows::fs::OpenOptionsExt as _;
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let work = work_profile(&mut ui, &model);
    let marks = |ui: &mut Ui, path: &str| {
        ui.with(|_, cx| model.update(cx, |model, cx| model.set_favorite(path, true, cx)));
        until(ui.cx, "it is marked", |_| core.list_favorites().unwrap().iter().any(|one| one == path));
    };
    let file = gud_store::Settings::dir().join("profiles").join(format!("{work}.toml"));
    let nobody_else = std::fs::File::options().read(true).write(true).share_mode(0).open(&file).unwrap();
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(&work, cx)));
    until(ui.cx, "it has failed", |cx| model.read_with(cx, |model, _| !model.is_switching()));
    assert_eq!(model.read_with(ui.cx, |model, _| model.profile_id()).as_str(), "default");
    assert!(ui.cx.update(last_error).is_some());
    marks(&mut ui, "C:/x");
    drop(nobody_else);
    std::fs::write(&file, "broken = [").unwrap();
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(&work, cx)));
    until(ui.cx, "it is there", |cx| {
        model.read_with(cx, |model, _| !model.is_switching() && model.profile_id().as_str() == work)
    });
    marks(&mut ui, "C:/y");
}

/// With whose logins would it be?
#[gpui_kit::test]
fn nothing_is_fetched_while_another_profile_comes_and_that_is_told(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (a, b, from) = (place.repo("a"), place.repo("b"), place.repo("from"));
    for path in [&a, &b] {
        git(path, &["remote", "add", "origin", &from]);
    }
    let (mut ui, model) = start(&place, &[&a, &b], cx);
    let fetched = |path: &str| std::path::Path::new(path).join(".git/FETCH_HEAD").exists();
    let repo = front(&mut ui, &model);
    // This one cannot come, so it is fetched after all.
    let go_on = switch_slowly(&mut ui, &model, "gone");
    ui.with(|window, cx| actions::fetch(&repo, window, cx));
    ui.wait(300);
    assert!(!fetched(&b), "nobody knows yet for whom");
    repo.read_with(ui.cx, |repo, _| assert!(repo.operations().is_any(), "it can be seen to wait"));
    drop(go_on);
    until(ui.cx, "it is fetched", |_| fetched(&b));
    is_quiet(&mut ui, &repo);
    std::fs::remove_file(std::path::Path::new(&b).join(".git/FETCH_HEAD")).unwrap();

    let tells = |ui: &mut Ui| {
        let is_it = |facts: &Facts| matches!(facts, Facts::Error { text } if text == OTHER_PROFILE);
        ui.with(|_, cx| app::notices(cx).read(cx).items().iter().filter(|one| is_it(&one.facts)).count())
    };
    assert_eq!(tells(&mut ui), 0);
    let work = work_profile(&mut ui, &model);
    let go_on = switch_slowly(&mut ui, &model, &work);
    ui.with(|window, cx| {
        actions::fetch(&repo, window, cx);
        actions::all_repos(true, window, cx);
    });
    ui.wait(300);
    drop(go_on);
    until(ui.cx, "the other profile", |cx| model.read_with(cx, |model, _| !model.is_switching()));
    ui.wait(300);
    assert!(!fetched(&a) && !fetched(&b));
    assert!(ui.has(OTHER_PROFILE));
}

/// Reading waits until it is clear whether the other one comes, and then what
/// was heard of meanwhile is seen.
#[gpui_kit::test]
fn what_changes_while_another_profile_comes_is_read_after_it(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let work = work_profile(&mut ui, &model);
    let tabs = vec![SessionTab { path: path.clone(), alias: None, parent: None }];
    core.set_session(Session { tabs, active: Some(path.clone()) }, work.clone()).unwrap();
    let is_heard = Rc::new(Cell::new(false));
    let hears = is_heard.clone();
    let _listening = ui.cx.update(|cx| {
        let changed = move |_, event: &Event, _: &mut App| {
            hears.set(hears.get() || matches!(event, Event::FsChanged { .. }));
        };
        cx.subscribe(&model, changed)
    });
    // The first one cannot come.
    for (to, name) in [("gone", "one"), (work.as_str(), "two")] {
        let go_on = switch_slowly(&mut ui, &model, to);
        is_heard.set(false);
        git(&path, &["branch", name]);
        until(ui.cx, "it is heard of", |_| is_heard.get());
        assert!(model.read_with(ui.cx, |model, _| model.is_switching()));
        drop(go_on);
        until(ui.cx, &format!("{name} is there"), |cx| {
            model.read_with(cx, |model, cx| {
                let branches = model.active().and_then(|repo| repo.read(cx).data().branches.clone());
                let is_known = branches.is_some_and(|all| all.iter().any(|branch| branch.name == name));
                is_known && !model.is_switching()
            })
        });
    }
    assert_eq!(model.read_with(ui.cx, |model, _| model.profile_id().as_str().to_owned()), work);
}

/// The commits are there now, whoever asked for them.
#[gpui_kit::test]
fn a_fetch_that_ends_in_the_next_profile_counts_there(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (path, from) = (place.repo("a"), place.repo("from"));
    git(&path, &["remote", "add", "origin", &from]);
    let (mut ui, model) = start(&place, &[&path], cx);
    let work = work_profile(&mut ui, &model);
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let tab = gud_store::SessionTab { path: path.clone(), alias: None, parent: None };
    let session = gud_store::Session { tabs: vec![tab], active: Some(path.clone()) };
    core.set_session(session, work.clone()).unwrap();
    let comes = |ui: &mut Ui, id: &str| {
        ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(id, cx)));
        until(ui.cx, "the other profile", |cx| {
            model.read_with(cx, |model, _| !model.is_switching() && model.front().is_some())
        });
        is_read(ui, &model);
    };
    let repo = front(&mut ui, &model);
    git(&path, &["config", "remote.origin.uploadpack", &format!("{HOLD}; git-upload-pack")]);
    ui.with(|window, cx| actions::fetch(&repo, window, cx));
    has_begun(&mut ui, &path);
    comes(&mut ui, &work);
    assert!(!ui.has("Fetched just now"));
    let_on(&path);
    until(ui.cx, "it has ended", |cx| repo.read_with(cx, |repo, _| !repo.operations().is_any()));
    assert!(ui.has("Fetched just now"));
    // Nor is that forgotten by the next switch.
    comes(&mut ui, "default");
    assert!(ui.has("Fetched just now"));
}

/// The lists of the next profile are not those that the user sees.
#[gpui_kit::test]
#[allow(clippy::disallowed_methods)] // what the other one has already
fn nothing_is_opened_or_marked_while_another_profile_comes(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (a, b) = (place.repo("a"), place.repo("b"));
    let (mut ui, model) = start(&place, &[&a], cx);
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let work = work_profile(&mut ui, &model);
    core.switch_profile(work.clone()).unwrap();
    core.add_favorite(a.clone()).unwrap();
    core.add_favorite(b.clone()).unwrap();
    core.remove_favorite(b.clone()).unwrap();
    let before = (core.list_favorites().unwrap(), core.list_recent().unwrap());
    core.switch_profile("default".into()).unwrap();

    type Does = fn(&mut AppModel, &str, &str, &mut Context<AppModel>);
    let all: [(&str, Does); 4] = [
        ("mark", |model, _, b, cx| model.set_favorite(b, true, cx)),
        ("unmark", |model, a, _, cx| model.set_favorite(a, false, cx)),
        ("forget", |model, a, _, cx| model.remove_recent(a, cx)),
        ("open", |model, _, b, cx| model.open(b, cx)),
    ];
    let go_on = switch_slowly(&mut ui, &model, &work);
    for (name, does) in all {
        ui.with(|_, cx| {
            app::notices(cx).update(cx, |notices, cx| notices.change(cx, |notices| notices.clear()));
            model.update(cx, |model, cx| does(model, &a, &b, cx));
        });
        assert_eq!(ui.with(|_, cx| last_error(cx)).as_deref(), Some(OTHER_PROFILE), "{name}");
    }
    let (fetched, cloned) = model.read_with(ui.cx, |model, _| {
        let to = place.path("");
        let cloned = model.clone_repo("1".into(), b.clone(), to, "cloned".into());
        (model.fetch_in_background(a.clone()), cloned)
    });
    let refused = gud_app::account::OTHER_PROFILE;
    assert_eq!(soon(fetched), Err(refused.into()));
    assert_eq!(soon(cloned), Err(refused.into()));
    drop(go_on);
    until(ui.cx, "the other profile", |cx| model.read_with(cx, |model, _| !model.is_switching()));
    ui.wait(300);
    assert_eq!((core.list_favorites().unwrap(), core.list_recent().unwrap()), before);
    assert!(!std::path::Path::new(&place.path("cloned")).exists());
}

/// What the status bar says that is going on.
fn doing(ui: &mut Ui) -> Option<String> {
    let id = ElementId::from("running");
    let state = ui.elements().into_iter().find(|element| element.path().last() == Some(&id));
    state.and_then(|state| state.label().map(str::to_owned))
}

/// A hook that does not end: whoever waits for it can see that, also in a tab
/// that is opened again.
#[gpui_kit::test]
fn what_is_waited_for_can_be_seen(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    write(&path, ".git/hooks/pre-commit", &format!("#!/bin/sh\n{HOLD}\n"));
    write(&path, "b.txt", "new\n");
    write(&path, "c.txt", "new\n");
    git(&path, &["add", "b.txt"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let (end, ends) = tokio::sync::oneshot::channel::<()>();
    ui.with(|window, cx| {
        flow::start(&repo, window, cx, async move |flow| {
            let work = |_, _| async move { ends.await.map_err(|_| "no network".to_owned()) };
            let ended = flow.run(Operation::Fetch, work).await;
            flow.say(ended, None);
        });
    });
    assert_eq!(doing(&mut ui).as_deref(), Some("Fetch…"));
    ui.click(SUMMARY);
    ui.write("Second");
    ui.press("ctrl-enter");
    has_begun(&mut ui, &path);
    ui.click("+ c.txt");
    ui.press("space");
    assert_eq!(doing(&mut ui).as_deref(), Some("Commit… Waiting: Stage"));

    ui.with(|_, cx| model.update(cx, |model, cx| model.close(&path, cx)));
    ui.with(|_, cx| model.update(cx, |model, cx| model.open(&path, cx)));
    is_read(&mut ui, &model);
    let repo = front(&mut ui, &model);
    assert_eq!(doing(&mut ui).as_deref(), Some("Commit… Waiting: Stage"));
    assert_eq!(git(&path, &["status", "--short"]), "A  b.txt\n?? c.txt", "it still waits");
    let _ = end.send(());
    let_on(&path);
    committed(&mut ui, &repo, &path, "Second");
    assert_eq!(committed_files(&path), "b.txt");
    are(&mut ui, &[], &["A c.txt"]);
    assert_eq!(doing(&mut ui), None);
}

/// Git still works in it, so what is asked for next has to wait as before.
#[gpui_kit::test]
fn a_tab_that_is_opened_again_waits_for_its_turn(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    stages_slowly(&path);
    write(&path, "b.slow", "new\n");
    write(&path, "c.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    ui.click("+ b.slow");
    ui.press("space");
    has_begun(&mut ui, &path);
    ui.with(|_, cx| model.update(cx, |model, cx| model.close(&path, cx)));
    ui.with(|_, cx| model.update(cx, |model, cx| model.open(&path, cx)));
    is_read(&mut ui, &model);
    let repo = front(&mut ui, &model);
    ui.click("+ c.txt");
    ui.press("space");
    ui.wait(500);
    assert_eq!(doing(&mut ui).as_deref(), Some("Stage… Waiting: Stage"));
    assert_eq!(ui.cx.update(last_error), None);
    let_on(&path);
    are(&mut ui, &[], &["A b.slow", "A c.txt"]);
    is_quiet(&mut ui, &repo);
    assert_eq!(ui.cx.update(last_error), None);
}

/// What failed there counts, whatever became of the tab since.
#[gpui_kit::test]
fn a_failure_counts_in_a_tab_that_is_opened_again(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    git(&path, &["checkout", "-q", "--detach"]);
    write(&path, "b.txt", "new\n");
    write(&path, "c.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click(SUMMARY);
    ui.write("Only b");
    to_lists(&mut ui);
    let turn = busy(&mut ui, &repo);
    ui.press("space");
    ui.click(SUMMARY);
    ui.press("ctrl-enter");
    assert!(ui.is_open(), "it asks first");
    let other = taken(&path, "b.txt");
    drop(turn);
    fails(&mut ui, &repo, "");
    drop(other);
    ui.with(|_, cx| model.update(cx, |model, cx| model.close(&path, cx)));
    ui.with(|_, cx| model.update(cx, |model, cx| model.open(&path, cx)));
    is_read(&mut ui, &model);
    ui.press("enter");
    fails(&mut ui, &repo, "Nothing was committed, because the step before it failed: ");
    assert_eq!(count(&path), "1");
    assert_eq!(git(&path, &["status", "--short"]), "?? b.txt\n?? c.txt");
}

#[gpui_kit::test]
fn a_closed_tab_is_forgotten_once_nothing_runs_in_it(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (idle, path) = (place.repo("idle"), place.repo("a"));
    stages_slowly(&path);
    write(&path, "b.slow", "new\n");
    let (mut ui, model) = start(&place, &[&idle, &path], cx);
    let weak =
        |path: &str, ui: &mut Ui| model.read_with(ui.cx, |model, _| model.repo(path).unwrap().downgrade());
    let (idle_repo, repo) = (weak(&idle, &mut ui), weak(&path, &mut ui));
    ui.click("+ b.slow");
    ui.press("space");
    has_begun(&mut ui, &path);
    for path in [&idle, &path] {
        ui.with(|_, cx| model.update(cx, |model, cx| model.close(path, cx)));
    }
    until(ui.cx, "the idle one is gone", |_| idle_repo.upgrade().is_none());
    ui.wait(100);
    assert!(repo.upgrade().is_some(), "who opens it again has to see what runs");
    let_on(&path);
    until(ui.cx, "the other one too", |_| repo.upgrade().is_none());
}

/// The next profile knows the repository by a folder in it.
#[gpui_kit::test]
fn what_runs_is_seen_in_a_tab_with_another_path(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    stages_slowly(&path);
    write(&path, "b.slow", "new\n");
    write(&path, "c.txt", "new\n");
    let folder = place.path("a/folder");
    std::fs::create_dir(&folder).unwrap();
    let (mut ui, model) = start(&place, &[&path], cx);
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let work = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    let profiles = core.create_profile(work).unwrap();
    let other = profiles.profiles.iter().find(|one| one.id != profiles.active).unwrap().id.clone();
    ui.click("+ b.slow");
    ui.press("space");
    has_begun(&mut ui, &path);
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(&other, cx)));
    until(ui.cx, "the other profile", |cx| model.read_with(cx, |model, _| !model.is_switching()));
    let tab = SessionTab { path: folder.clone(), alias: None, parent: None };
    core.set_session(Session { tabs: vec![tab], active: Some(folder) }, other.clone()).unwrap();
    // There and back, so that it is read from what was saved.
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(&profiles.active, cx)));
    until(ui.cx, "back", |cx| model.read_with(cx, |model, _| !model.is_switching()));
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(&other, cx)));
    until(ui.cx, "the tab has the path of the repository", |cx| {
        model.read_with(cx, |model, _| !model.is_switching() && model.tabs().active() == Some(&path))
    });
    is_read(&mut ui, &model);
    let repo = front(&mut ui, &model);
    assert_eq!(doing(&mut ui).as_deref(), Some("Stage…"));
    ui.click("+ c.txt");
    ui.press("space");
    assert_eq!(doing(&mut ui).as_deref(), Some("Stage… Waiting: Stage"));
    let_on(&path);
    are(&mut ui, &[], &["A b.slow", "A c.txt"]);
    is_quiet(&mut ui, &repo);
    assert_eq!(ui.cx.update(last_error), None);
}

/// With only the new name, the old one would stay deleted in the next commit.
#[gpui_kit::test]
fn a_renamed_file_goes_with_both_of_its_names(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let long: String = (0..40).map(|line| format!("line {line}\n")).collect();
    commit(&path, "old.txt", &long, "Second");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let staged = || git(&path, &["diff", "--cached", "--name-status", "-M"]);
    let renamed = |ui: &mut Ui| {
        git(&path, &["reset", "-q", "--hard"]);
        git(&path, &["clean", "-fdq"]);
        git(&path, &["mv", "old.txt", "new.txt"]);
        refresh(ui, &repo);
        are(ui, &[], &["R new.txt"]);
    };
    type Way<'a> = (&'a str, &'a dyn Fn(&mut Ui));
    let ways: [Way; 5] = [
        ("the keyboard", &|ui| {
            ui.click("R new.txt");
            ui.press("space");
        }),
        ("its menu", &|ui| {
            right_click(ui, "R new.txt");
            // The line has a button with this name too.
            let found = ui.with(|window, _| window.find_all_by_label("Unstage"));
            let menu = ElementId::from("menu");
            let entry = found.iter().find(|entry| entry.path().contains(&menu)).unwrap();
            ui.click_at(entry.bounds().center());
        }),
        ("all of them", &|ui| ui.click("Unstage all")),
        ("the button above its text", &|ui| {
            ui.click("R new.txt");
            sees(ui, "Unstage file");
            ui.click("Unstage file");
        }),
        ("its only part", &|ui| {
            ui.click("R new.txt");
            sees(ui, "Unstage this hunk");
            ui.click("Unstage this hunk");
        }),
    ];
    for (way, unstage) in ways {
        renamed(&mut ui);
        unstage(&mut ui);
        are(&mut ui, &["D old.txt", "+ new.txt"], &[]);
        is_quiet(&mut ui, &repo);
        assert_eq!(staged(), "", "with {way}");
        ui.with(|_, cx| repo.update(cx, |repo, cx| repo.open_changed_file(None, cx)));
    }

    // Git knows of a rename that is not staged only after `git add -N`.
    let known = |ui: &mut Ui| {
        git(&path, &["add", "-N", "new.txt"]);
        refresh(ui, &repo);
        are(ui, &["R new.txt"], &[]);
        ui.click("R new.txt");
    };
    known(&mut ui);
    ui.press("space");
    are(&mut ui, &[], &["R new.txt"]);
    git(&path, &["reset", "-q"]);
    known(&mut ui);
    ui.press("escape");
    ui.click("Discard all…");
    ui.press("enter");
    until(ui.cx, "the old one is back", |_| std::path::Path::new(&path).join("old.txt").exists());
    is_quiet(&mut ui, &repo);
    let back = std::fs::read_to_string(std::path::Path::new(&path).join("old.txt")).unwrap();
    assert_eq!(back.replace("\r\n", "\n"), long, "with all that was in it");
}

fn read(path: &str, file: &str) -> String {
    std::fs::read_to_string(std::path::Path::new(path).join(file)).unwrap().replace("\r\n", "\n")
}

/// By the time its turn came the user would have gone on writing.
#[gpui_kit::test]
fn nothing_is_discarded_while_a_commit_runs(cx: &mut TestAppContext) {
    const STOPPED: &str = "Nothing was discarded, because this is not finished yet: Commit.";
    let place = Place::new(cx);
    let path = place.repo("a");
    write(&path, ".git/hooks/pre-commit", &format!("#!/bin/sh\n{HOLD}\n"));
    write(&path, "b.txt", "new\n");
    git(&path, &["add", "b.txt"]);
    write(&path, "a.txt", "two\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);

    // It begins while the question is open.
    ui.click("Discard all…");
    assert!(ui.is_open());
    let turn = busy(&mut ui, &repo);
    ui.with(|window, cx| {
        flow::start(&repo, window, cx, async move |flow| {
            let ended = flow.run(Operation::Commit, |_, _| async { Ok::<(), String>(()) }).await;
            flow.say(ended, None);
        });
    });
    ui.press("enter");
    until(ui.cx, "it is refused", |cx| cx.update(last_error).is_some_and(|error| error.starts_with(STOPPED)));
    drop(turn);
    is_quiet(&mut ui, &repo);
    assert_eq!(read(&path, "a.txt"), "two\n");

    // Or it runs before: then nothing is asked.
    ui.with(|_, cx| app::notices(cx).update(cx, |notices, cx| notices.change(cx, |all| all.clear())));
    ui.click(SUMMARY);
    ui.write("Second");
    ui.press("ctrl-enter");
    has_begun(&mut ui, &path);
    ui.click("Discard all…");
    assert!(!ui.is_open());
    assert!(ui.cx.update(last_error).is_some_and(|error| error.starts_with(STOPPED)));
    write(&path, "a.txt", "written meanwhile\n");
    let_on(&path);
    committed(&mut ui, &repo, &path, "Second");
    assert_eq!(read(&path, "a.txt"), "written meanwhile\n");
}

fn discard(ui: &mut Ui, repo: &Entity<RepoState>, file: &str) {
    let files = Discard { tracked: vec![file.into()], ..Discard::default() };
    ui.with(|window, cx| app::actions::perform(repo, Action::Discard(files), window, cx));
}

/// The button was pressed, and the user counts on what there is now.
#[gpui_kit::test]
fn nothing_is_discarded_while_a_commit_asks(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    git(&path, &["checkout", "-q", "--detach"]);
    write(&path, "a.txt", "two\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click(SUMMARY);
    ui.write("Second");
    ui.press("ctrl-enter");
    assert!(ui.is_open(), "it asks first");
    discard(&mut ui, &repo, "a.txt");
    let text = "Nothing was discarded, because this is not finished yet: Commit.";
    assert_eq!(ui.cx.update(last_error).as_deref(), Some(text));
    ui.press("enter");
    until(ui.cx, "it is committed", |_| git(&path, &["show", "HEAD:a.txt"]) == "two");
    is_quiet(&mut ui, &repo);
    assert!(!ui.is_open(), "nor was it asked");
}

/// Git may need long to look at the files again before they are discarded.
#[gpui_kit::test]
fn a_discard_is_seen_from_its_beginning(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    commit(&path, "b.slow", "one\n", "Second");
    stages_slowly(&path);
    let_on(&path);
    // As long as before, so that Git has to read it to know.
    write(&path, "b.slow", "two\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    are(&mut ui, &["M b.slow"], &[]);
    ui.click("Discard all…");
    for file in [".git/go", ".git/begun"] {
        std::fs::remove_file(std::path::Path::new(&path).join(file)).unwrap();
    }
    ui.press("enter");
    has_begun(&mut ui, &path);
    assert_eq!(doing(&mut ui).as_deref(), Some("Discard changes…"));
    discard(&mut ui, &repo, "b.slow");
    assert!(!ui.is_open());
    let text = "Nothing was discarded, because this is not finished yet: Discard changes.";
    assert_eq!(ui.cx.update(last_error).as_deref(), Some(text));

    // The tab that is closed now would be another one without what runs.
    let weak = repo.downgrade();
    drop(repo);
    ui.with(|_, cx| model.update(cx, |model, cx| model.close(&path, cx)));
    ui.wait(100);
    assert!(weak.upgrade().is_some());
    let_on(&path);
    // Git takes the file away before it writes it again.
    let file = std::path::Path::new(&path).join("b.slow");
    until(ui.cx, "it is discarded", |_| {
        std::fs::read_to_string(&file).is_ok_and(|text| text.replace("\r\n", "\n") == "one\n")
    });
    until(ui.cx, "the tab is forgotten", |_| weak.upgrade().is_none());
}

/// Git does not have the file, so nobody could bring it back.
#[gpui_kit::test]
fn a_file_that_could_not_be_staged_is_not_discarded(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    write(&path, "b.txt", "only here\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let turn = busy(&mut ui, &repo);
    ui.click("+ b.txt");
    ui.press("space");
    ui.click("Discard all…");
    assert!(!ui.is_open(), "it does not even ask");
    let said = ui.cx.update(last_error).unwrap();
    assert!(said.starts_with("Nothing was discarded, because this is not finished yet: Stage."), "{said}");
    let other = taken(&path, "b.txt");
    drop(turn);
    is_quiet(&mut ui, &repo);
    drop(other);
    assert_eq!(read(&path, "b.txt"), "only here\n");
    are(&mut ui, &["+ b.txt"], &[]);

    // Nor when it is another kind of change by the time of the answer.
    ui.click("Discard all…");
    assert!(ui.is_open());
    git(&path, &["add", "b.txt"]);
    write(&path, "b.txt", "more\n");
    ui.press("enter");
    fails(&mut ui, &repo, "Nothing was discarded: b.txt has changed meanwhile.");
    assert_eq!(read(&path, "b.txt"), "more\n");
    are(&mut ui, &["M b.txt"], &["A b.txt"]);

    ui.click("Discard all…");
    ui.press("enter");
    are(&mut ui, &[], &["A b.txt"]);
    assert_eq!(read(&path, "b.txt"), "only here\n");
}

/// Discarding has a turn like the others.
#[gpui_kit::test]
fn a_commit_waits_for_what_is_being_discarded(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    commit(&path, "b.slow", "one\n", "Second");
    write(&path, ".git/slow.sh", &format!("{HOLD}\ncat\n"));
    git(&path, &["config", "filter.slow.smudge", "sh .git/slow.sh"]);
    write(&path, ".git/info/attributes", "*.slow filter=slow\n");
    write(&path, "b.slow", "two\n");
    write(&path, "c.txt", "new\n");
    git(&path, &["add", "c.txt"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click(SUMMARY);
    ui.write("Third");
    ui.click("Discard all…");
    ui.press("enter");
    has_begun(&mut ui, &path);
    ui.click(SUMMARY);
    ui.press("ctrl-enter");
    ui.wait(50);
    assert_eq!(count(&path), "2");
    let_on(&path);
    committed(&mut ui, &repo, &path, "Third");
    assert_eq!(read(&path, "b.slow"), "one\n");
}

#[gpui_kit::test]
fn a_side_does_not_replace_what_was_written_meanwhile(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "base\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    for button in ["Theirs", "Delete"] {
        write(&path, "a.txt", &format!("before {button}\n"));
        refresh(&mut ui, &repo);
        until(ui.cx, "it is seen", |cx| {
            repo.read_with(cx, |repo, _| {
                repo.data().conflicts[0].worktree.as_deref() == Some(&format!("before {button}\n"))
            })
        });
        is_quiet(&mut ui, &repo);
        // Something runs, and then it is refused at once.
        let turn = busy(&mut ui, &repo);
        ui.with(|window, cx| {
            flow::start(&repo, window, cx, async move |flow| {
                let ended = flow.run(Operation::Commit, |_, _| async { Ok::<(), String>(()) }).await;
                flow.say(ended, None);
            });
        });
        ui.click(button);
        let said = ui.cx.update(last_error).unwrap();
        assert!(
            said.starts_with("The conflict was not resolved, because this is not finished yet: Commit."),
            "{said}"
        );
        write(&path, "a.txt", "my own work\n");
        drop(turn);
        is_quiet(&mut ui, &repo);
        assert_eq!(read(&path, "a.txt"), "my own work\n", "{button}");

        // Nobody has noticed yet that it was changed again: the watcher has no
        // time to between this and the click.
        let at = ui.find(button).bounds().center();
        ui.with(|window, cx| window.pointer_down(at, MouseButton::Left, cx));
        ui.with(|window, cx| {
            write(&path, "a.txt", "even more\n");
            window.pointer_up(at, MouseButton::Left, cx);
        });
        until(ui.cx, "it asks", |cx| cx.update(|cx| gitgud_native::overlay::is_open(cx)));
        ui.with(|_, _| ());
        ui.press("escape");
        is_quiet(&mut ui, &repo);
        assert_eq!(read(&path, "a.txt"), "even more\n", "{button}");
    }
    // What was seen can be replaced without a question.
    refresh(&mut ui, &repo);
    until(ui.cx, "it is seen", |cx| {
        repo.read_with(cx, |repo, _| repo.data().conflicts[0].worktree.as_deref() == Some("even more\n"))
    });
    is_quiet(&mut ui, &repo);
    ui.click("Theirs");
    until(ui.cx, "it is solved", |cx| repo.read_with(cx, |repo, _| repo.data().conflicts.is_empty()));
    assert_eq!(read(&path, "a.txt"), "theirs\nbase\n");
}

/// It has nothing to do with the files, and can take long.
#[gpui_kit::test]
fn a_commit_does_not_wait_for_a_fetch(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    write(&path, "b.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let fetch = |ui: &mut Ui| {
        let (end, ends) = tokio::sync::oneshot::channel::<()>();
        ui.with(|window, cx| {
            flow::start(&repo, window, cx, async move |flow| {
                let work = |_, _| async move { ends.await.map_err(|_| "no network".to_owned()) };
                let ended = flow.run(Operation::Fetch, work).await;
                flow.say(ended, None);
            });
        });
        end
    };
    let last = || git(&path, &["log", "-1", "--format=%s"]);
    // One that fails is not a reason to stop either.
    drop(fetch(&mut ui));
    ui.click(SUMMARY);
    ui.write("Second");
    let end = fetch(&mut ui);
    ui.press("ctrl-enter");
    until(ui.cx, "it is committed", |_| last() == "Second");
    are(&mut ui, &[], &[]);

    // Somebody has unstaged the file, and nobody has noticed yet.
    write(&path, "c.txt", "new\n");
    git(&path, &["add", "c.txt"]);
    refresh(&mut ui, &repo);
    are(&mut ui, &[], &["A c.txt"]);
    ui.write("Third");
    git(&path, &["reset", "-q", "c.txt"]);
    ui.press("ctrl-enter");
    sees(&mut ui, "Nothing was committed: the staged files have just changed.");
    assert_eq!(button(&mut ui), says("Stage all and commit (1)", true), "the lists show it by then");
    assert_eq!(last(), "Second");
    let _ = end.send(());
    is_quiet(&mut ui, &repo);
}

/// The same when it is staged by the time a question is answered.
#[gpui_kit::test]
fn a_question_does_not_make_old_lists_count(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    git(&path, &["checkout", "-q", "--detach"]);
    write(&path, "b.txt", "new\n");
    write(&path, "c.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click(SUMMARY);
    ui.write("Only b");
    to_lists(&mut ui);
    let turn = busy(&mut ui, &repo);
    ui.press("space");
    ui.click(SUMMARY);
    ui.press("ctrl-enter");
    assert!(ui.is_open());
    drop(turn);
    are(&mut ui, &["+ c.txt"], &["A b.txt"]);
    is_quiet(&mut ui, &repo);
    ui.press("enter");
    until(ui.cx, "it is committed", |_| git(&path, &["log", "-1", "--format=%s"]) == "Only b");
    is_quiet(&mut ui, &repo);
    assert_eq!(committed_files(&path), "b.txt");
}

/// Nor does it make a failure one that the user knew of when the button was
/// pressed.
#[gpui_kit::test]
fn a_failure_during_a_question_counts(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    git(&path, &["checkout", "-q", "--detach"]);
    write(&path, "b.txt", "new\n");
    write(&path, "c.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let commits = || git(&path, &["rev-list", "--count", "HEAD"]);
    ui.click(SUMMARY);
    ui.write("Only b");
    to_lists(&mut ui);
    let turn = busy(&mut ui, &repo);
    ui.press("space");
    ui.click(SUMMARY);
    ui.press("ctrl-enter");
    assert!(ui.is_open());
    let other = taken(&path, "b.txt");
    drop(turn);
    fails(&mut ui, &repo, "");
    assert!(ui.is_open(), "the question is still there");
    drop(other);
    ui.press("enter");
    fails(&mut ui, &repo, "Nothing was committed, because the step before it failed: ");
    assert_eq!(commits(), "1");
    assert_eq!(git(&path, &["status", "--short"]), "?? b.txt\n?? c.txt");
    assert_eq!(text(&mut ui, SUMMARY), "Only b");

    // The user knows of it now, and tries again.
    ui.click("+ b.txt");
    ui.press("space");
    ui.click(SUMMARY);
    ui.press("ctrl-enter");
    ui.press("enter");
    until(ui.cx, "it is committed", |_| commits() == "2");
    is_quiet(&mut ui, &repo);
    assert_eq!(committed_files(&path), "b.txt");
}

/// The commit box alone in a window, to type into it as Windows does.
struct Alone {
    composer: Entity<Composer>,
    focus: FocusHandle,
}

impl Focusable for Alone {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Alone {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui_kit::div().size_full().track_focus(&self.focus).child(self.composer.clone())
    }
}

/// Half a word in Chinese, or an accent that waits for its letter.
#[gpui_kit::test]
fn nothing_is_committed_while_something_is_composed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    write(&path, "b.txt", "new\n");
    let model = place.model(cx);
    were_open(&model, &[&path], cx);
    model.update(cx, |model, cx| model.start(cx));
    until(cx, "it is read", |cx| has_all(&model, cx));
    let repo = model.read_with(cx, |model, _| model.active().cloned().unwrap());
    let of = repo.clone();
    let (mut ui, alone) = Ui::open(cx, |window, cx| Alone {
        composer: cx.new(|cx| Composer::new(&of, window, cx)),
        focus: cx.focus_handle(),
    });
    ui.click(SUMMARY);
    ui.write("Not");
    let field =
        alone.read_with(ui.cx, |alone, cx| alone.composer.read(cx).summary().read(cx).state().clone());
    let handler = || ElementInputHandler::new(Bounds::default(), field.clone());
    ui.with(|window, cx| TestInput::new(handler(), window).compose_text(None, "~", None, cx));
    assert_eq!(text(&mut ui, SUMMARY), "Not~");
    ui.press("ctrl-enter");
    assert!(repo.read_with(ui.cx, |repo, _| !repo.operations().is_any()));
    assert_eq!(git(&path, &["status", "--short"]), "?? b.txt");
    ui.with(|window, cx| TestInput::new(handler(), window).commit_text("ã", cx));

    // The lines below it are another kind of field.
    ui.click(DESCRIPTION);
    let field =
        alone.read_with(ui.cx, |alone, cx| alone.composer.read(cx).description().read(cx).state().clone());
    let handler = || ElementInputHandler::new(Bounds::default(), field.clone());
    ui.with(|window, cx| TestInput::new(handler(), window).compose_text(None, "^", None, cx));
    assert_eq!(text(&mut ui, DESCRIPTION), "^");
    ui.press("ctrl-enter");
    assert!(repo.read_with(ui.cx, |repo, _| !repo.operations().is_any()));
    assert_eq!(git(&path, &["status", "--short"]), "?? b.txt");
    ui.with(|window, cx| TestInput::new(handler(), window).commit_text("ê", cx));
    ui.press("ctrl-enter");
    committed(&mut ui, &repo, &path, "Notã\n\nê");
}

#[gpui_kit::test]
fn a_wrong_word_is_underlined_and_replaced(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let model = place.model(cx);
    has_dictionary(cx);
    let mut ui = start_with(&model, &[&path], cx);
    ui.click(DESCRIPTION);
    ui.write("the wrogn word");
    // Three words back is the start of the wrong one, and in it is enough.
    for key in ["ctrl-left", "ctrl-left", "right"] {
        ui.press(key);
    }
    ui.press("shift-f10");
    assert!(ui.has("word") && ui.has("Add to dictionary"));
    ui.click("wrong");
    assert_eq!(text(&mut ui, DESCRIPTION), "the wrong word");
    ui.press("ctrl-z");
    assert_eq!(text(&mut ui, DESCRIPTION), "the wrogn word", "it can be undone");
    for key in ["ctrl-home", "ctrl-right", "right"] {
        ui.press(key);
    }
    ui.press("shift-f10");
    ui.click("Add to dictionary");
    ui.press("shift-f10");
    assert!(ui.has("Undo") && !ui.has("Add to dictionary"));
    ui.press("escape");

    // The first line is not checked, as on the web page.
    ui.click(SUMMARY);
    ui.write("othre");
    ui.press("shift-f10");
    assert!(ui.has("Undo") && !ui.has("Add to dictionary"));
}

#[gpui_kit::test]
fn the_description_grows_with_its_text(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, _) = start(&place, &[&path], cx);
    // The box is at the bottom, so it grows to the top.
    let top = |ui: &mut Ui| ui.find("Commit summary").bounds().top();
    let empty = top(&mut ui);
    ui.click(DESCRIPTION);
    ui.write("1");
    let mut enter = |times: usize| {
        (0..times).for_each(|_| ui.press("enter"));
        (empty - top(&mut ui)) / px(17.)
    };
    assert_eq!([enter(2), enter(1), enter(6), enter(5)], [0., 1., 7., 7.], "lines more than three");
    ui.press("ctrl-a");
    ui.press("backspace");
    assert_eq!(top(&mut ui), empty);
}

/// The longest texts in a narrow pane: the label breaks before the button goes
/// to another line.
#[gpui_kit::test]
fn the_button_of_the_commit_box_keeps_its_place(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let model = place.model(cx);
    let save = Save { key: "gg.split.r".into(), value: 340.into() };
    cx.update(|cx| memory::set(save, cx));
    let mut ui = start_with(&model, &[&path], cx);
    ui.with(|window, cx| {
        texts::init(Some("pt-PT"), cx);
        cx.refresh_windows();
        window.refresh();
    });
    let button = ui.find("Configurar mensagens com IA").bounds();
    assert!((button.right() - px(1000. - 14.)).abs() <= px(1.), "{button:?}");
}

#[gpui_kit::test]
fn a_hook_that_refuses_keeps_the_message(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    write(&path, ".git/hooks/pre-commit", "#!/bin/sh\necho 'not today' >&2\nexit 1\n");
    write(&path, "b.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click(SUMMARY);
    ui.write("Refused");
    ui.press("ctrl-enter");
    are(&mut ui, &[], &["A b.txt"]);
    is_quiet(&mut ui, &repo);
    until(ui.cx, "it can be tried again", |cx| {
        cx.update(|cx| {
            app::notices(cx).read(cx).unread() == 0 && !app::notices(cx).read(cx).items().is_empty()
        })
    });
    assert_eq!(text(&mut ui, SUMMARY), "Refused");
    assert_eq!(button(&mut ui), says("Commit 1 staged", true));
}

/// What was begun is finished, and its message does not wait there for a
/// second commit.
#[gpui_kit::test]
fn a_commit_is_made_while_its_tab_closes_or_the_profile_changes(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (a, b) = (place.repo("a"), place.repo("b"));
    for path in [&a, &b] {
        write(path, ".git/hooks/pre-commit", "#!/bin/sh\ntouch .git/begun\nsleep 1\n");
        write(path, "b.txt", "new\n");
    }
    let (mut ui, model) = start(&place, &[&a, &b], cx);
    let begin = |ui: &mut Ui, path: &str| {
        ui.click(SUMMARY);
        ui.write("Late");
        ui.press("ctrl-enter");
        let begun = std::path::Path::new(path).join(".git/begun");
        until(ui.cx, "the hook runs", |_| begun.exists());
    };
    let ended = |ui: &mut Ui, path: &str| {
        until(ui.cx, "it is committed", |_| git(path, &["log", "-1", "--format=%s"]) == "Late");
        until(ui.cx, "its message is gone", |cx| {
            cx.update(|cx| app::drafts(cx).read(cx).get(path).summary.is_empty())
        });
        ui.with(|_, _| ());
    };
    begin(&mut ui, &b);
    model.update(ui.cx, |model, cx| model.close(&b, cx));
    ended(&mut ui, &b);

    is_read(&mut ui, &model);
    begin(&mut ui, &a);
    let work = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    model.update(ui.cx, |model, cx| model.create_profile(work, cx).detach());
    until(ui.cx, "the other profile", |cx| {
        model.read_with(cx, |model, _| !model.is_switching() && model.tabs().tabs().is_empty())
    });
    ended(&mut ui, &a);
}

/// Only the lines in view are made, and none of the keys has to look at all
/// of them. With `--release -- --ignored` it tells how long that takes.
fn with_many_files(ui: &mut Ui, repo: &Entity<RepoState>) -> Vec<(&'static str, f64)> {
    let mut took = Vec::new();
    let mut time = |what, ui: &mut Ui, act: &mut dyn FnMut(&mut Ui)| {
        let start = std::time::Instant::now();
        act(ui);
        took.push((what, start.elapsed().as_secs_f64() * 1000.));
    };
    time("a frame", ui, &mut |ui| ui.with(|window, _| window.refresh()));
    time("End", ui, &mut |ui| ui.press("end"));
    let last = Some(("part-39/module_899/48599.txt".to_owned(), Side::Staged));
    assert_eq!(shown(ui, repo), last);
    time("Up", ui, &mut |ui| ui.press("up"));
    time("PageUp", ui, &mut |ui| ui.press("pageup"));
    time("Home", ui, &mut |ui| ui.press("home"));
    assert_eq!(shown(ui, repo), unstaged("part-00/module_000/00000.txt"));
    let lines = both(ui).map(|lines| lines.len());
    assert!(lines.iter().all(|lines| (1..60).contains(lines)), "{lines:?} lines are made");
    took
}

fn many_files(place: &Place, files: usize) -> String {
    let path = place.repo("a");
    git(&path, &["config", "core.fscache", "true"]); // as Git for Windows comes
    let blob = git(&path, &["rev-parse", "HEAD:a.txt"]);
    // Only in the index: each is new there and gone from the disk.
    let entries: String = (0..files)
        .map(|at| format!("100644 {blob}\tpart-{:02}/module_{:03}/{at:05}.txt\n", at % 40, at % 900))
        .collect();
    write(&path, ".git/entries", &entries);
    let from = std::fs::File::open(std::path::Path::new(&path).join(".git/entries")).unwrap();
    let mut add = std::process::Command::new("git");
    let added = add.args(["update-index", "--index-info"]).current_dir(&path).stdin(from).status().unwrap();
    assert!(added.success());
    path
}

#[gpui_kit::test]
fn fifty_thousand_files_are_walked_through(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = many_files(&place, 50_000);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let files =
        repo.read_with(ui.cx, |repo, _| repo.data().status.as_ref().map(|status| status.entries.len()));
    assert_eq!(files, Some(50_000));
    to_lists(&mut ui);
    with_many_files(&mut ui, &repo);
}

#[gpui_kit::test]
#[ignore = "only prints how long it takes"]
fn measure_fifty_thousand_files(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = many_files(&place, 50_000);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    to_lists(&mut ui);
    for _ in 0..7 {
        println!("{:.1?}", with_many_files(&mut ui, &repo));
    }
}

/// Without a commit there is nothing to amend, and Git refuses to commit
/// conflicts.
#[gpui_kit::test]
fn what_cannot_be_is_not_offered(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let empty = place.empty_repo("empty");
    write(&empty, "a.txt", "one\n");
    let conflict = conflicted(&place, "b", "base\n");
    let (mut ui, model) = start(&place, &[&conflict, &empty], cx);
    assert_eq!(ui.find("Amend last commit").disabled(), Some(true));
    ui.click(SUMMARY);
    ui.write("First");
    ui.press("ctrl-enter");
    let repo = front(&mut ui, &model);
    committed(&mut ui, &repo, &empty, "First");
    assert_ne!(ui.find("Amend last commit").disabled(), Some(true));

    ui.click("b");
    is_read(&mut ui, &model);
    ui.click(SUMMARY);
    ui.write("Merged");
    assert!(!button(&mut ui).1);
    ui.press("ctrl-enter");
    wait(ui.cx, 50);
    assert!(git(&conflict, &["status", "--short"]).contains("UU a.txt"));
}

// ---- a commit ----

fn commit_file(ui: &mut Ui, repo: &Entity<RepoState>) -> Option<String> {
    repo.read_with(ui.cx, |repo, _| repo.view().commit_file.clone())
}

fn select(ui: &mut Ui, repo: &Entity<RepoState>, oid: &str) {
    ui.with(|_, cx| repo.update(cx, |repo, cx| repo.select(Some(oid.to_owned()), cx)));
}

#[gpui_kit::test]
fn a_commit_shows_its_message_and_files(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    std::fs::create_dir_all(format!("{path}/src")).unwrap();
    for name in ["src/gone", "old name that is long", "kept"] {
        write(&path, name, &format!("a text\nthat is in\nno other file\n{name}\n"));
    }
    git(&path, &["add", "."]);
    git(&path, &["commit", "-q", "-m", "Second"]);
    git(&path, &["mv", "old name that is long", "src/new"]);
    git(&path, &["rm", "-q", "src/gone"]);
    write(&path, "kept", "changed\n");
    write(&path, "src/added", "new\n");
    git(&path, &["add", "."]);
    git(&path, &["commit", "-q", "-m", "Third\n\nWhy it was\nnecessary"]);
    let last = git(&path, &["rev-parse", "HEAD"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);

    select(&mut ui, &repo, &last);
    let files = |ui: &mut Ui| names(list(ui, "commit-files"));
    sees(&mut ui, "M kept");
    assert_eq!(files(&mut ui), ["M kept", "A src/added", "D src/gone", "R src/new"]);
    assert!(ui.has("1 modified · 1 added · 1 deleted · 1 renamed"));

    to_lists(&mut ui);
    ui.press("down");
    assert_eq!(commit_file(&mut ui, &repo).as_deref(), Some("src/added"));
    ui.press("space");
    assert_eq!(commit_file(&mut ui, &repo), None);
    ui.press("enter");
    assert_eq!(commit_file(&mut ui, &repo).as_deref(), Some("src/added"));
    ui.click("D src/gone");
    assert_eq!(commit_file(&mut ui, &repo).as_deref(), Some("src/gone"));
    ui.click("D src/gone");
    assert_eq!(commit_file(&mut ui, &repo), None);
    ui.click("Tree");
    assert_eq!(files(&mut ui), ["src/", "A src/added", "D src/gone", "R src/new", "M kept"]);
    ui.click("src/");
    assert_eq!(files(&mut ui), ["src/", "M kept"]);

    // Its parent, and from there the first one, which has none.
    let parent = git(&path, &["rev-parse", "HEAD~"]);
    ui.click(&parent[..7]);
    let selected = |ui: &mut Ui| repo.read_with(ui.cx, |repo, _| repo.view().commit().map(str::to_owned));
    assert_eq!(selected(&mut ui).as_deref(), Some(parent.as_str()));
    let first = git(&path, &["rev-parse", "HEAD~2"]);
    ui.click(&first[..7]);
    assert_eq!(selected(&mut ui), Some(first));
    sees(&mut ui, "1 added");
    assert_eq!(files(&mut ui), ["A a.txt"]);
}

#[gpui_kit::test]
fn a_merge_leads_to_both_of_its_parents(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    git(&path, &["checkout", "-q", "-b", "side"]);
    let side = commit(&path, "b.txt", "new\n", "Side");
    git(&path, &["checkout", "-q", "main"]);
    let main = commit(&path, "c.txt", "new\n", "Main");
    git(&path, &["merge", "-q", "--no-ff", "-m", "Merged", "side"]);
    let merge = git(&path, &["rev-parse", "HEAD"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    for parent in [main, side] {
        select(&mut ui, &repo, &merge);
        ui.click(&parent[..7]);
        let selected = repo.read_with(ui.cx, |repo, _| repo.view().commit().map(str::to_owned));
        assert_eq!(selected, Some(parent));
    }
}

#[gpui_kit::test]
fn the_message_of_a_commit_can_be_copied(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let last = commit(&path, "b.txt", "new\n", "A subject\n\nWhy");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    select(&mut ui, &repo, &last);
    sees(&mut ui, "A b.txt");
    // The first line begins below the head, with this much room around it.
    let from = ui.find("Changes").bounds().origin + point(px(14.), px(19.));
    let to = from + point(px(200.), px(0.));
    ui.with(|window, cx| window.pointer_down(from, MouseButton::Left, cx));
    ui.with(|window, cx| window.pointer_move(to, Some(MouseButton::Left), cx));
    ui.with(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
    ui.press("ctrl-c");
    let copied = ui.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("A subject"));
}

/// The names of the folders are missing in a line of a file that is in one, so
/// lines with and without folders must not be mixed up.
#[gpui_kit::test]
fn the_files_of_a_large_commit_change_at_once(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = many_files(&place, 1500);
    git(&path, &["commit", "-q", "-m", "Many"]);
    let last = git(&path, &["rev-parse", "HEAD"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    select(&mut ui, &repo, &last);
    let first = "A part-00/module_000/00000.txt";
    sees(&mut ui, first);
    repo.update(ui.cx, |repo, cx| repo.set_tree(true, cx));
    // A picture before the folders are ready.
    let window = ui.cx.windows()[0];
    let role = ui.cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.find_by_label(first).role()
    });
    assert_eq!(role.unwrap(), Some(Role::ListBoxOption), "it still has its whole path");
    sees(&mut ui, "part-00/");
    assert_eq!(ui.find(first).role(), Some(Role::TreeItem));
}

// ---- conflicts ----

/// Which of the ways to solve the only conflict can be pressed.
fn ways(ui: &mut Ui) -> Vec<&'static str> {
    let all = ["Open in tool", "Mark resolved", "Ours", "Theirs", "Edit", "Delete"];
    all.into_iter().filter(|name| ui.find(name).disabled() != Some(true)).collect()
}

fn is_solved(ui: &mut Ui, repo: &Entity<RepoState>) {
    until(ui.cx, "it is solved", |cx| repo.read_with(cx, |repo, _| repo.data().conflicts.is_empty()));
    is_quiet(ui, repo);
}

/// Stopped in a merge: this file was deleted on one side and changed on the
/// other.
fn deleted(place: &Place, name: &str, by_ours: bool) -> String {
    let path = place.repo(name);
    let change = |path: &str| drop(commit(path, "a.txt", "changed\n", "Change"));
    let delete = |path: &str| {
        git(path, &["rm", "-q", "a.txt"]);
        git(path, &["commit", "-q", "-m", "Delete"]);
    };
    git(&path, &["checkout", "-q", "-b", "other"]);
    if by_ours {
        change(&path)
    } else {
        delete(&path)
    };
    git(&path, &["checkout", "-q", "main"]);
    if by_ours {
        delete(&path)
    } else {
        change(&path)
    };
    stops(&path, &["merge", "-q", "other"]);
    path
}

fn stops(path: &str, args: &[&str]) {
    let mut run = std::process::Command::new("git");
    assert!(!run.args(args).current_dir(path).output().unwrap().status.success());
}

/// Git would refuse the side that has no file.
#[gpui_kit::test]
fn only_a_side_that_is_there_can_be_chosen(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let [kept, gone] = ["kept", "gone"].map(|name| deleted(&place, name, true));
    let by_theirs = deleted(&place, "by theirs", false);
    let (mut ui, model) = start(&place, &[&by_theirs, &gone, &kept], cx);
    let file = |path: &str| std::fs::read_to_string(format!("{path}/a.txt")).ok();
    let changed = Some("changed\n".to_owned());

    assert!(ui.has("Deleted by ours: a.txt"));
    assert_eq!(ways(&mut ui), ["Open in tool", "Mark resolved", "Theirs", "Edit", "Delete"]);
    ui.click("Theirs");
    let repo = front(&mut ui, &model);
    is_solved(&mut ui, &repo);
    assert_eq!(file(&kept), changed);
    assert_eq!(git(&kept, &["status", "--short"]), "A  a.txt");

    ui.click("gone");
    is_read(&mut ui, &model);
    let repo = front(&mut ui, &model);
    ui.click("Delete");
    is_solved(&mut ui, &repo);
    assert_eq!((file(&gone), git(&gone, &["status", "--short"])), (None, String::new()));

    ui.click("by theirs");
    is_read(&mut ui, &model);
    let repo = front(&mut ui, &model);
    assert!(ui.has("Deleted by theirs: a.txt"));
    assert_eq!(ways(&mut ui), ["Open in tool", "Mark resolved", "Ours", "Edit", "Delete"]);
    ui.click("Ours");
    is_solved(&mut ui, &repo);
    assert_eq!(file(&by_theirs), changed);
}

/// A rebase that has stopped at conflicts in this many files.
fn conflicts_in(path: &str, files: usize) {
    let change = |text: &str| {
        (0..files).for_each(|at| write(path, &format!("file{at:02}.txt"), text));
        git(path, &["add", "."]);
        git(path, &["commit", "-q", "-m", text]);
    };
    change("base\n");
    git(path, &["checkout", "-q", "-b", "other"]);
    change("theirs\n");
    git(path, &["checkout", "-q", "main"]);
    change("ours\n");
    stops(path, &["rebase", "-q", "other"]);
}

/// They are above everything else, and must not push it out of the window: both
/// lists show a file at least, and the button to commit is always there.
#[gpui_kit::test]
fn many_conflicts_leave_the_rest_within_reach(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    conflicts_in(&path, 5);
    write(&path, "z.txt", "new\n");
    git(&path, &["add", "z.txt"]);
    let (mut ui, _) = start(&place, &[&path], cx);

    // The first picture in which the pane scrolls has no room for the bar yet.
    // Another one has to follow by itself.
    let wide = ui.resize_and_find(1280., 1200., "abort");
    let narrow = ui.resize_and_find(1280., 800., "abort");
    assert_eq!(wide.right() - narrow.right(), SCROLLBAR);

    // Without the keyboard, which goes to the list by itself.
    for (width, height) in [(1280., 800.), (900., 600.)] {
        ui.resize(width, height);
        let below = |ui: &mut Ui| ui.with(|window, _| window.find("commit-box").bounds().top());
        let all = ui.elements();
        let is_commit = |one: &&ElementSnapshot| {
            one.role() == Some(Role::Button) && one.label().is_some_and(|label| label.starts_with("Commit"))
        };
        let button = all.iter().rfind(is_commit).unwrap();
        assert!(button.bounds().bottom() <= px(height), "{button:?} in {height}");
        ui.with(|window, cx| window.scroll("right-pane", ScrollDelta::Pixels(point(px(0.), px(-2000.))), cx));
        for name in ["unstaged", "staged"] {
            let top = below(&mut ui);
            let lines = list(&mut ui, name);
            let is_seen = |line: &&ElementSnapshot| line.visible() && line.bounds().bottom() <= top;
            assert!(lines.iter().any(|line| is_seen(&line)), "{name} at {width} by {height}: {lines:?}");
        }
        ui.with(|window, cx| window.scroll("right-pane", ScrollDelta::Pixels(point(px(0.), px(2000.))), cx));
        let is_shown = |one: ElementSnapshot| one.label() == Some("Continue") && one.visible();
        assert!(ui.elements().into_iter().any(is_shown), "and back to what stopped");
    }

    // The keyboard brings the line it is on into sight.
    ui.click("Commit summary");
    while ui.focused() != ["Changes"] {
        ui.press("shift-tab");
    }
    ui.press("end");
    let top = ui.with(|window, _| window.find("commit-box").bounds().top());
    let last = list(&mut ui, "staged").pop().unwrap();
    assert_eq!(last.selected(), Some(true), "{last:?}");
    assert!(last.visible() && last.bounds().bottom() <= top, "{last:?} above {top}");
}

/// Whether there is a scrollbar says the room for the files, and not whether
/// there was one before.
#[gpui_kit::test]
fn conflicts_look_the_same_after_the_window_was_small(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    conflicts_in(&path, 5);
    let (mut ui, _) = start(&place, &[&path], cx);
    let places = |ui: &mut Ui| {
        let all = ui.elements().into_iter().filter(|one| one.role() == Some(Role::Button));
        all.map(|one| (one.label().map(str::to_owned), one.bounds())).collect::<Vec<_>>()
    };
    let ends = |ui: &mut Ui| {
        let top = |label| ui.with(|window, _| window.find_all_by_label(label)[0].bounds().top());
        ["Open in tool", "Delete"].map(top)
    };
    // The step is less than a scrollbar, so one of these widths has room for
    // the buttons only without one.
    ui.resize(1500., 900.);
    ui.tab_to("Resize the right panel");
    let mut fitted = Vec::new();
    for _ in 0..25 {
        ui.press("left");
        ui.resize(1500., 1600.);
        ui.resize(1500., 900.);
        let before = places(&mut ui);
        let [first, last] = ends(&mut ui);
        fitted.push(first == last);
        ui.resize(1500., 600.);
        ui.resize(1500., 900.);
        assert_eq!(places(&mut ui), before);
    }
    assert!(fitted.contains(&false) && fitted.contains(&true), "{fitted:?}");
}

/// All of them are drawn, but in a small window most of them out of sight.
#[gpui_kit::test]
fn the_keyboard_brings_a_conflict_into_view(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    conflicts_in(&path, 5);
    let (mut ui, _) = start(&place, &[&path], cx);
    ui.resize(900., 600.);
    ui.tab_to("Open in tool");
    for _ in 1..5 * 5 {
        ui.press("tab");
        ui.on();
    }
    assert_eq!(ui.on().label(), Some("Delete"));
    // It is not held there.
    let at = ui.on().bounds().center();
    ui.wheel(at, 5000.);
    ui.move_to(point(px(5.), px(300.)));
    let is_there = |one: &ElementSnapshot| one.label() == Some("Delete") && one.focused() == Some(true);
    assert!(!ui.elements().iter().find(|one| is_there(one)).unwrap().visible());
}

/// Only those in view are drawn then.
#[gpui_kit::test]
fn the_keyboard_goes_through_very_many_conflicts(cx: &mut TestAppContext) {
    const FILES: usize = 60;
    let place = Place::new(cx);
    let path = place.repo("a");
    conflicts_in(&path, FILES);
    let (mut ui, _) = start(&place, &[&path], cx);
    let ways = ["Open in tool", "Ours", "Theirs", "Edit", "Delete"];
    ui.tab_to(ways[0]);
    let first = ui.on().bounds();
    for at in 0..FILES * ways.len() {
        assert_eq!(ui.on().label(), Some(ways[at % ways.len()]), "{at}");
        ui.press("tab");
    }
    ui.press("shift-tab");
    assert_eq!(ui.on().label(), Some("Delete"), "of the last");

    ui.wheel(first.center(), 50000.);
    assert_eq!(ui.focused(), ["Delete"], "it is not lost out of view");
    ui.press("shift-tab");
    assert_eq!(ui.on().label(), Some("Edit"));
}

/// Git swaps the sides in a rebase, and only the hint says so.
#[gpui_kit::test]
fn a_rebase_says_that_theirs_is_the_own_commit(cx: &mut TestAppContext) {
    const REBASE: &str =
        "Ours is the branch you are rebasing onto, theirs is your own commit. Resolve every file to continue.";
    const MERGE: &str =
        "Ours is the current branch, theirs is what is being brought in. Resolve every file to continue.";
    let place = Place::new(cx);
    let merging = conflicted(&place, "merging", "base\n");
    let path = place.repo("a");
    git(&path, &["checkout", "-q", "-b", "mine"]);
    commit(&path, "a.txt", "mine\n", "Mine");
    git(&path, &["checkout", "-q", "main"]);
    commit(&path, "a.txt", "main\n", "Main");
    git(&path, &["checkout", "-q", "mine"]);
    stops(&path, &["rebase", "main"]);
    let (mut ui, model) = start(&place, &[&merging, &path], cx);
    let repo = front(&mut ui, &model);
    assert!(ui.has(REBASE) && !ui.has(MERGE));
    ui.click("Theirs");
    is_solved(&mut ui, &repo);
    assert_eq!(std::fs::read_to_string(format!("{path}/a.txt")).unwrap(), "mine\n");
    ui.click("merging");
    is_read(&mut ui, &model);
    assert!(ui.has(MERGE) && !ui.has(REBASE));
}

#[gpui_kit::test]
fn a_conflict_waits_while_it_is_being_solved(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "base\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    assert_eq!(ways(&mut ui), ["Open in tool", "Ours", "Theirs", "Edit", "Delete"]);
    write(&path, ".git/slow.sh", &format!("{HOLD}\ncat\n"));
    git(&path, &["config", "filter.slow.clean", "sh .git/slow.sh"]);
    write(&path, ".git/info/attributes", "a.txt filter=slow\n");
    ui.click("Theirs");
    has_begun(&mut ui, &path);
    assert_eq!(ways(&mut ui), [""; 0]);
    ui.click("Ours");
    let_on(&path);
    is_solved(&mut ui, &repo);
    assert_eq!(std::fs::read_to_string(format!("{path}/a.txt")).unwrap(), "theirs\nbase\n");
}

#[gpui_kit::test]
fn a_conflict_can_be_solved_after_git_refused(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "base\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let before = ways(&mut ui);
    write(&path, ".git/index.lock", "");
    ui.click("Theirs");
    until(ui.cx, "it says so", |cx| cx.update(last_error).is_some());
    is_quiet(&mut ui, &repo);
    std::fs::remove_file(format!("{path}/.git/index.lock")).unwrap();
    assert_eq!(ways(&mut ui), before);
    ui.click("Theirs");
    is_solved(&mut ui, &repo);
}

/// It opens beside GitGud, so only the message tells that something happens.
#[gpui_kit::test]
fn a_merge_tool_is_started(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "base\n");
    git(&path, &["config", "merge.guitool", "probe"]);
    git(&path, &["config", "mergetool.probe.cmd", "git version"]);
    let (mut ui, _) = start(&place, &[&path], cx);
    ui.click("Open in tool");
    sees(&mut ui, "Launched probe");
}

#[gpui_kit::test]
fn a_side_is_chosen_for_a_conflict(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "base\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    assert!(ui.has("Both changed: a.txt"));
    assert_eq!(ui.find("Mark resolved").disabled(), Some(true), "the marks are still there");
    ui.click("Theirs");
    until(ui.cx, "it is solved", |cx| repo.read_with(cx, |repo, _| repo.data().conflicts.is_empty()));
    is_quiet(&mut ui, &repo);
    assert!(!ui.has("Mark resolved"));
    assert_eq!(std::fs::read_to_string(format!("{path}/a.txt")).unwrap(), "theirs\nbase\n");
    are(&mut ui, &[], &["M a.txt"]);
}

#[gpui_kit::test]
fn a_conflict_is_solved_in_each_way(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let paths = ["ours", "deleted", "by hand"].map(|name| conflicted(&place, name, "base\n"));
    let [ours, deleted, by_hand] = &paths;
    write(by_hand, "a.txt", "solved elsewhere\n");
    let (mut ui, model) = start(&place, &[ours, deleted, by_hand], cx);
    for (path, name, press) in
        [(by_hand, "by hand", "Mark resolved"), (ours, "ours", "Ours"), (deleted, "deleted", "Delete")]
    {
        ui.click(name);
        is_read(&mut ui, &model);
        let repo = front(&mut ui, &model);
        assert_eq!(repo.read_with(ui.cx, |repo, _| repo.path().to_owned()), *path);
        sees(&mut ui, "Both changed: a.txt");
        ui.click(press);
        until(ui.cx, press, |cx| repo.read_with(cx, |repo, _| repo.data().conflicts.is_empty()));
        is_quiet(&mut ui, &repo);
    }
    let file = |path: &str| std::fs::read_to_string(format!("{path}/a.txt")).ok();
    assert_eq!(file(by_hand).as_deref(), Some("solved elsewhere\n"));
    assert_eq!(file(ours).as_deref(), Some("ours\nbase\n"));
    assert_eq!(file(deleted), None);
    for path in &paths {
        assert_eq!(git(path, &["diff", "--name-only", "--diff-filter=U"]), "", "{path}");
    }
}

#[gpui_kit::test]
fn what_cannot_be_saved_stays_in_the_editor(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "base\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click("Edit");
    ui.press("ctrl-a");
    ui.write("both");
    let file = format!("{path}/a.txt");
    let lock = format!("{path}/.git/index.lock");
    let refused = |ui: &mut Ui, times: usize| {
        ui.press("ctrl-enter");
        until(ui.cx, "it says so", |cx| cx.update(|cx| app::notices(cx).read(cx).items().len() == times));
        is_quiet(ui, &repo);
        assert_eq!(text(ui, "Resolve conflict — a.txt"), "both");
    };
    // Another program lets nobody write to it.
    let taken = std::fs::OpenOptions::new().read(true).share_mode(1).open(&file).unwrap();
    refused(&mut ui, 1);
    drop(taken);
    // Then it is written, but Git cannot stage it.
    write(&path, ".git/index.lock", "");
    refused(&mut ui, 2);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "both");
    std::fs::remove_file(&lock).unwrap();
    // What is there now is its own, so there is nothing to ask.
    ui.press("ctrl-enter");
    until(ui.cx, "it is saved", |cx| repo.read_with(cx, |repo, _| repo.data().conflicts.is_empty()));
    is_quiet(&mut ui, &repo);
    assert!(!ui.is_open());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "both");
}

/// Neither the text in the editor nor what somebody else made of the file is
/// lost without a question.
#[gpui_kit::test]
fn the_editor_asks_before_it_replaces_the_work_of_others(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "base\n");
    let file = format!("{path}/a.txt");
    let now = || std::fs::read_to_string(&file).unwrap();
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.click("Edit");
    ui.press("ctrl-a");
    ui.write("mine");

    // Another program has changed it, and nobody has noticed yet.
    write(&path, "a.txt", "merged with a tool\n");
    ui.press("ctrl-enter");
    sees(&mut ui, "File has changed");
    ui.press("escape");
    assert_eq!(now(), "merged with a tool\n");
    assert_eq!(text(&mut ui, "Resolve conflict — a.txt"), "mine");
    assert!(git(&path, &["status", "--short"]).contains("UU a.txt"));

    // It is solved and committed in a terminal, also while the question is there.
    ui.press("ctrl-enter");
    sees(&mut ui, "File has changed");
    git(&path, &["add", "a.txt"]);
    git(&path, &["commit", "-q", "-m", "Merged"]);
    ui.press("enter");
    sees(&mut ui, "Conflict already resolved");
    ui.press("escape");
    refresh(&mut ui, &repo);
    is_solved(&mut ui, &repo);
    assert_eq!((now().as_str(), ui.is_open()), ("merged with a tool\n", true));
    ui.press("ctrl-enter");
    sees(&mut ui, "Conflict already resolved");
    ui.click("Replace");
    until(ui.cx, "it is saved", |cx| cx.update(|cx| !gitgud_native::overlay::is_open(cx)));
    is_quiet(&mut ui, &repo);
    assert_eq!((now().as_str(), git(&path, &["status", "--short"]).as_str()), ("mine", "M  a.txt"));
}

/// What is typed there exists nowhere else.
#[gpui_kit::test]
fn a_conflict_is_merged_by_hand(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "base\r\n");
    // As Git leaves it, but with the line ends of Windows throughout.
    let merged = "<<<<<<< HEAD\r\nours\r\n=======\r\ntheirs\r\n>>>>>>> other\r\nbase\r\n";
    write(&path, "a.txt", merged);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let title = "Resolve conflict — a.txt";
    ui.click("Edit");
    assert!(ui.is_open());
    ui.press("escape");
    assert!(!ui.is_open(), "nothing was changed");
    ui.click("Edit");
    assert_eq!(text(&mut ui, title), merged.replace('\r', ""));
    ui.press("ctrl-a");
    ui.write("both");
    ui.press("enter");
    ui.press("escape");
    assert!(ui.is_open(), "only Cancel throws it away");
    ui.press("ctrl-enter");
    until(ui.cx, "it is saved", |cx| repo.read_with(cx, |repo, _| repo.data().conflicts.is_empty()));
    is_quiet(&mut ui, &repo);
    assert!(!ui.is_open());
    assert_eq!(std::fs::read_to_string(format!("{path}/a.txt")).unwrap(), "both\r\n");
    assert_eq!(git(&path, &["diff", "--name-only", "--diff-filter=U"]), "");
}

/// A repository that stopped in a merge, with a.txt changed on both sides.
fn conflicted(place: &Place, name: &str, text: &str) -> String {
    let path = place.repo(name);
    commit(&path, "a.txt", text, "Base");
    git(&path, &["checkout", "-q", "-b", "other"]);
    commit(&path, "a.txt", &format!("theirs\n{text}"), "Theirs");
    git(&path, &["checkout", "-q", "main"]);
    commit(&path, "a.txt", &format!("ours\n{text}"), "Ours");
    stops(&path, &["merge", "-q", "other"]);
    path
}

// ---- with the history ----

/// The rows of the history that can be seen, without author and time, and
/// whether each is selected.
fn history(ui: &mut Ui) -> Vec<(String, bool)> {
    let says = |row: &serde_json::Value| {
        let name = row["label"].as_str().unwrap();
        (name.rsplitn(3, ", ").last().unwrap().to_owned(), row["selected"] == true)
    };
    ui.told_rows().iter().map(says).collect()
}

fn press_row(ui: &mut Ui, row: usize) {
    let list = ui.with(|window, _| window.find("commits").bounds());
    ui.click_at(list.origin + point(list.size.width - px(100.), px(28. * row as f32 + 14.)));
}

/// Whether the message of the next commit can be written, or a commit is shown.
fn sides(ui: &mut Ui) -> (bool, bool) {
    (ui.has(SUMMARY), ui.has("Back to changes"))
}

#[gpui_kit::test]
fn the_history_and_the_right_pane_show_the_same(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    commit(&path, "b.txt", "new\n", "Second");
    write(&path, "c.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let row = |text: &str, selected: bool| (text.to_owned(), selected);
    const CHANGES: &str = "Uncommitted changes (1)";
    let before = [row(CHANGES, true), row("Second, HEAD: main", false), row("First", false)];
    assert_eq!(history(&mut ui), before);
    assert_eq!(sides(&mut ui), (true, false));

    press_row(&mut ui, 1);
    assert_eq!(sides(&mut ui), (false, true));
    sees(&mut ui, "A b.txt");
    ui.press("down");
    sees(&mut ui, "A a.txt");
    assert_eq!(history(&mut ui)[2], row("First", true));
    press_row(&mut ui, 0);
    assert_eq!(sides(&mut ui), (true, false));
    assert_eq!(both(&mut ui), [vec!["+ c.txt"], vec![]]);
    press_row(&mut ui, 1);
    ui.press("up");
    assert_eq!(sides(&mut ui), (true, false));

    // Nothing is selected by a commit, and the next message can be written.
    ui.click(SUMMARY);
    ui.write("Third");
    ui.press("ctrl-enter");
    committed(&mut ui, &repo, &path, "Third");
    let after = [row("Third, HEAD: main", false), row("Second", false), row("First", false)];
    assert_eq!(history(&mut ui), after);
    assert_eq!(sides(&mut ui), (true, false));
    ui.write("Fourth");
    assert_eq!(text(&mut ui, SUMMARY), "Fourth");

    // A commit that is looked at stays so when another one is made elsewhere,
    // and goes when that takes its place.
    press_row(&mut ui, 0);
    let made = commit(&path, "d.txt", "new\n", "From a terminal");
    refresh(&mut ui, &repo);
    until(ui.cx, "it is there", |cx| repo.read_with(cx, |repo, _| repo.has_commit(&made)));
    assert_eq!(history(&mut ui)[..2], [row("From a terminal, HEAD: main", false), row("Third", true)]);
    assert_eq!(sides(&mut ui), (false, true));
    sees(&mut ui, "A c.txt");
    press_row(&mut ui, 0);
    git(&path, &["commit", "-q", "--amend", "-m", "Better"]);
    refresh(&mut ui, &repo);
    until(ui.cx, "it is gone", |cx| repo.read_with(cx, |repo, _| !repo.has_commit(&made)));
    // What HEAD is comes with the branches, which may be a little later.
    let better = [row("Better, HEAD: main", false), row("Third", false)];
    let start = Instant::now();
    while history(&mut ui)[..2] != better && start.elapsed() < PATIENCE {
        wait(ui.cx, 10);
    }
    assert_eq!(history(&mut ui)[..2], better);
    assert_eq!(sides(&mut ui), (true, false));
    assert_eq!(text(&mut ui, SUMMARY), "Fourth");
}

#[gpui_kit::test]
fn ctrl_f_only_opens_the_search_of_the_history(cx: &mut TestAppContext) {
    const FIND: &str = "Message, author, branch or SHA";
    let place = Place::new(cx);
    let path = place.repo("a");
    commit(&path, "b.txt", "new\n", "Second");
    write(&path, "c.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let selected = |ui: &mut Ui| repo.read_with(ui.cx, |repo, _| repo.view().commit().map(str::to_owned));
    ui.click(SUMMARY);
    ui.write("A message");
    for field in [SUMMARY, DESCRIPTION] {
        ui.click(field);
        let before = names(ui.elements());
        ui.press("ctrl-f");
        assert_eq!(ui.focused(), [FIND]);
        assert!(!ui.is_open());
        ui.press("escape");
        assert!(!ui.has(FIND));
        assert_eq!(names(ui.elements()), before, "nothing else has changed");
        assert_eq!(ui.focused(), ["Commits"]);
    }
    // From the history itself, and a second time in the field.
    ui.press("ctrl-f");
    ui.write("sec");
    ui.press("ctrl-f");
    assert_eq!(text(&mut ui, FIND), "sec");
    ui.write("fir");
    assert_eq!(text(&mut ui, FIND), "fir", "all of it was selected");
    let first = git(&path, &["rev-parse", "HEAD~"]);
    let start = Instant::now();
    while selected(&mut ui).as_ref() != Some(&first) {
        assert!(start.elapsed() < PATIENCE, "it is not found");
        ui.wait(50);
    }
    sees(&mut ui, "A a.txt");
    assert_eq!(ui.focused(), [FIND], "the keyboard stays there");
    ui.click("Back to changes");
    assert_eq!(text(&mut ui, SUMMARY), "A message");

    // A file above the history has a search of its own.
    ui.press("escape");
    ui.click("+ c.txt");
    ui.press("ctrl-f");
    assert!(!ui.has(FIND));
}

#[gpui_kit::test]
fn a_message_can_be_written_while_the_repository_is_read_again(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    for (at, field) in [SUMMARY, DESCRIPTION].into_iter().enumerate() {
        ui.click(field);
        ui.write("one three");
        for _ in 0.."three".len() {
            ui.press("left");
        }
        let made = commit(&path, "b.txt", &at.to_string(), "From a terminal");
        write(&path, &format!("{at}.txt"), "new\n");
        refresh(&mut ui, &repo);
        until(ui.cx, "it is there", |cx| repo.read_with(cx, |repo, _| repo.has_commit(&made)));
        sees(&mut ui, &format!("+ {at}.txt"));
        assert_eq!(ui.focused(), [field]);
        ui.write("two ");
        assert_eq!(text(&mut ui, field), "one two three");
    }
}

/// So many that reading them takes a while. What has to be there before the end
/// is tried a few times, as the computer may be busy with others.
const LONG: usize = 60_000;

#[gpui_kit::test]
fn nobody_waits_for_a_long_history(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    many_commits(&path, LONG);
    git(&path, &["reset", "-q", "--hard", "main"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let is_reading = |cx: &mut TestAppContext| repo.read_with(cx, |repo, _| repo.is_reading_history());
    // While something is written.
    ui.click(SUMMARY);
    let mut written = String::new();
    let is_early = (0..5).any(|time| {
        until(ui.cx, "all is read", |cx| !is_reading(cx));
        git(&path, &["tag", &format!("new-{time}")]);
        refresh(&mut ui, &repo);
        until(ui.cx, "it reads", is_reading);
        ["a", "b", "c"].into_iter().all(|letter| {
            ui.write(letter);
            written += letter;
            assert_eq!(text(&mut ui, SUMMARY), written);
            is_reading(ui.cx)
        })
    });
    assert!(is_early, "without more to come this shows nothing");

    // While a commit is made, although the list is only shown again when it goes
    // down to where the user looks.
    let far = git(&path, &["rev-parse", &format!("main~{}", LONG - 10)]);
    ui.with(|_, cx| repo.update(cx, |repo, cx| repo.go_to_commit(&far, cx)));
    ui.with(|_, cx| repo.update(cx, |repo, cx| repo.select(None, cx)));
    let is_early = (0..5).any(|time| {
        until(ui.cx, "all is read", |cx| !is_reading(cx));
        write(&path, "b.txt", &time.to_string());
        refresh(&mut ui, &repo);
        until(ui.cx, "it can be committed", |cx| {
            repo.read_with(cx, |repo, _| !repo.data().status.as_ref().unwrap().entries.is_empty())
        });
        let message = format!("Commit it {time}");
        ui.click(SUMMARY);
        ui.press("ctrl-a");
        ui.write(&message);
        ui.press("ctrl-enter");
        committed(&mut ui, &repo, &path, &message);
        is_reading(ui.cx)
    });
    assert!(is_early, "the commit is over before all is read");
}
