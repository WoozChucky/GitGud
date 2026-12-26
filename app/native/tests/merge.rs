//! Solving the conflicts of a file.

mod common;

use std::os::windows::fs::OpenOptionsExt as _;
use std::time::{Duration, Instant};

use common::place::{commit, git, until, wait, write, Place};
use common::whole::{is_read, shows, start};
use common::Ui;
use gitgud_native::app::{self, AppModel, RepoState};
use gitgud_native::merge;
use gitgud_native::merge::solving::{language, Solving};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    div, prelude::*, App, Context, Entity, EntityInputHandler as _, FocusHandle, Focusable, Render,
    TestAppContext, Window,
};
use gud_merge::{Merge, Side, State, Step, MARKER};
use gud_store::ProfileDraft;
use gud_ui_core::history::SettingsTab;
use gud_ui_core::notices::Facts;
use gud_ui_core::repo::Scope;

// ---- the field with the result ----

struct Alone(Entity<Solving>);

impl Focusable for Alone {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).field().focus_handle(cx)
    }
}

impl Render for Alone {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.read(cx).field().clone())
    }
}

fn open<'a>(cx: &'a mut TestAppContext, path: &str, marked: &str) -> (Ui<'a>, Entity<Solving>) {
    let merge = Merge::read(marked, MARKER).unwrap();
    let language = language(path, marked);
    let (mut ui, view) =
        Ui::open(cx, |window, cx| Alone(cx.new(|cx| Solving::new(merge, "Result", language, window, cx))));
    let solving = view.read_with(ui.cx, |view, _| view.0.clone());
    let focus = view.read_with(ui.cx, |view, cx| view.focus_handle(cx));
    ui.with(|window, cx| focus.focus(window, cx));
    (ui, solving)
}

/// What the field shows, which always has to be what the merge says.
fn result(ui: &mut Ui, solving: &Entity<Solving>) -> String {
    solving.read_with(ui.cx, |solving, cx| {
        let shown = solving.field().read(cx).text(cx);
        assert_eq!(shown, solving.merge().result());
        shown
    })
}

fn states(ui: &mut Ui, solving: &Entity<Solving>) -> Vec<State> {
    let conflicts = |solving: &Solving, _: &App| {
        solving.merge().conflicts().iter().map(|conflict| conflict.state.clone()).collect()
    };
    solving.read_with(ui.cx, conflicts)
}

fn pick(ui: &mut Ui, solving: &Entity<Solving>, conflict: usize, side: Side, lines: std::ops::Range<u32>) {
    ui.with(|window, cx| {
        solving.update(cx, |solving, cx| {
            solving.pick(conflict, window, cx, |merge| {
                merge.tick(conflict, side, lines, true);
            });
        });
    });
}

fn caret(ui: &mut Ui, solving: &Entity<Solving>, at: usize) {
    ui.with(|_, cx| {
        let state = solving.read(cx).field().read(cx).state().clone();
        state.update(cx, |state, cx| state.set_selected_range(at..at, cx));
    });
}

const TWO: &str = "one\n<<<<<<< main\nours 1\nours 2\n=======\ntheirs 1\n>>>>>>> other\ntwo\n\
                   <<<<<<< main\nleft\n=======\nright\n>>>>>>> other\nthree\n";

#[gpui_kit::test]
fn picks_and_typing_are_undone_in_order(cx: &mut TestAppContext) {
    let (mut ui, solving) = open(cx, "a.txt", TWO);
    assert_eq!(result(&mut ui, &solving), "one\n\ntwo\n\nthree\n");
    pick(&mut ui, &solving, 0, Side::Ours, 0..1);
    pick(&mut ui, &solving, 0, Side::Theirs, 0..1);
    assert_eq!(result(&mut ui, &solving), "one\nours 1\ntheirs 1\ntwo\n\nthree\n");
    // Between the two conflicts.
    caret(&mut ui, &solving, "one\nours 1\ntheirs 1\ntwo".len());
    ui.write("fold");
    ui.write("ed");
    pick(&mut ui, &solving, 1, Side::Theirs, 0..1);
    let all = "one\nours 1\ntheirs 1\ntwofolded\nright\nthree\n";
    assert_eq!(result(&mut ui, &solving), all);

    let texts = [
        "one\nours 1\ntheirs 1\ntwofolded\n\nthree\n",
        "one\nours 1\ntheirs 1\ntwo\n\nthree\n",
        "one\nours 1\ntwo\n\nthree\n",
        "one\n\ntwo\n\nthree\n",
    ];
    for text in texts {
        ui.press("ctrl-z");
        assert_eq!(result(&mut ui, &solving), text);
    }
    assert!(states(&mut ui, &solving).iter().all(|state| *state == State::Open));
    ui.press("ctrl-z");
    assert_eq!(result(&mut ui, &solving), texts[3], "there is nothing before that");
    for text in [texts[2], texts[1], texts[0], all] {
        ui.press("ctrl-y");
        assert_eq!(result(&mut ui, &solving), text);
    }
}

/// The merge decides what a key does, and the field follows it.
#[gpui_kit::test]
fn one_key_too_many_is_no_decision(cx: &mut TestAppContext) {
    let (mut ui, solving) = open(cx, "a.txt", TWO);
    caret(&mut ui, &solving, "one\n".len());
    ui.press("delete");
    assert_eq!(result(&mut ui, &solving), "one\n\ntwo\n\nthree\n");
    // The line above loses its end, and the conflict stays on its own line.
    ui.press("backspace");
    assert_eq!(result(&mut ui, &solving), "one\n\ntwo\n\nthree\n");
    ui.press("ctrl-a");
    ui.press("backspace");
    assert_eq!(result(&mut ui, &solving), "");
    assert_eq!(states(&mut ui, &solving), [State::Neither, State::Neither]);
    ui.press("ctrl-z");
    assert_eq!(states(&mut ui, &solving), [State::Open, State::Open]);
}

#[gpui_kit::test]
fn typing_in_a_conflict_solves_it(cx: &mut TestAppContext) {
    let (mut ui, solving) = open(cx, "a.txt", TWO);
    caret(&mut ui, &solving, "one\n".len());
    ui.write("mine");
    ui.press("enter");
    ui.write("too");
    assert_eq!(result(&mut ui, &solving), "one\nmine\ntoo\ntwo\n\nthree\n");
    assert_eq!(states(&mut ui, &solving), [State::Typed, State::Open]);
    let file = ui.with(|window, cx| solving.update(cx, |solving, cx| solving.file(window, cx)));
    let rest = TWO.find("two\n").unwrap();
    assert_eq!(file, format!("one\nmine\ntoo\n{}", &TWO[rest..]));
}

/// The kit tells of keys that come together one after the other, when the field
/// has all of them already.
#[gpui_kit::test]
fn quick_keys_are_neither_lost_nor_mixed_up(cx: &mut TestAppContext) {
    let (mut ui, solving) = open(cx, "a.txt", TWO);
    // In the line above the first conflict, which the merge puts right.
    ui.with(|window, cx| {
        let state = solving.read(cx).field().read(cx).state().clone();
        state.update(cx, |state, cx| {
            state.set_selected_range(3..4, cx);
            state.replace_text_in_range(None, "x", window, cx);
            state.replace_text_in_range(None, "yz", window, cx);
        });
    });
    assert_eq!(result(&mut ui, &solving), "onexyz\n\ntwo\n\nthree\n");
    assert_eq!(states(&mut ui, &solving), [State::Open, State::Open]);
    ui.write("!");
    assert_eq!(result(&mut ui, &solving), "onexyz!\n\ntwo\n\nthree\n");
}

/// As with Chinese: until it is done, it is nothing that was written.
#[gpui_kit::test]
fn composing_a_character_does_not_solve_anything(cx: &mut TestAppContext) {
    let (mut ui, solving) = open(cx, "a.txt", TWO);
    let compose = |ui: &mut Ui, text: &str, is_done: bool| {
        ui.with(|window, cx| {
            let state = solving.read(cx).field().read(cx).state().clone();
            state.update(cx, |state, cx| match is_done {
                true => state.replace_text_in_range(None, text, window, cx),
                false => state.replace_and_mark_text_in_range(None, text, None, window, cx),
            });
        });
    };
    caret(&mut ui, &solving, "one\n".len());
    compose(&mut ui, "n", false);
    compose(&mut ui, "ni", false);
    assert_eq!(states(&mut ui, &solving), [State::Open, State::Open]);
    // Given up.
    compose(&mut ui, "", false);
    assert_eq!(states(&mut ui, &solving), [State::Open, State::Open]);
    assert_eq!(result(&mut ui, &solving), "one\n\ntwo\n\nthree\n");

    // The other conflict stays open, although the kit tells of the whole text.
    compose(&mut ui, "ni", false);
    compose(&mut ui, "你", true);
    assert_eq!(result(&mut ui, &solving), "one\n你\ntwo\n\nthree\n");
    assert_eq!(states(&mut ui, &solving), [State::Typed, State::Open]);
    ui.press("ctrl-z");
    assert_eq!(states(&mut ui, &solving), [State::Open, State::Open]);

    // What is on its way when a line is taken is neither lost nor left behind.
    caret(&mut ui, &solving, 0);
    compose(&mut ui, "hao", false);
    pick(&mut ui, &solving, 1, Side::Ours, 0..1);
    assert_eq!(result(&mut ui, &solving), "haoone\n\ntwo\nleft\nthree\n");
    ui.write("!");
    assert_eq!(states(&mut ui, &solving)[0], State::Open);
}

#[gpui_kit::test]
fn the_next_conflict_is_the_next_open_one(cx: &mut TestAppContext) {
    let (mut ui, solving) = open(cx, "a.txt", TWO);
    let current = |ui: &mut Ui| solving.read_with(ui.cx, |solving, _| solving.current());
    let step = |ui: &mut Ui, step| ui.with(|_, cx| solving.update(cx, |solving, cx| solving.step(step, cx)));
    assert_eq!(current(&mut ui), Some(0));
    step(&mut ui, Step::Next);
    assert_eq!(current(&mut ui), Some(1));
    pick(&mut ui, &solving, 0, Side::Ours, 0..2);
    step(&mut ui, Step::Previous);
    assert_eq!(current(&mut ui), Some(1), "the other one is decided");
    // Who clicks into one looks at it.
    caret(&mut ui, &solving, "one\nou".len());
    assert_eq!(current(&mut ui), Some(0));
}

fn long(lines: usize) -> String {
    (0..lines)
        .map(|n| match n % 400 {
            200 => format!("<<<<<<< a\n    let n{n} = 1;\n=======\n    let n{n} = 2;\n>>>>>>> b\n"),
            _ => format!("fn f{n}(a: usize) -> usize {{ a + {n} /* \"text\" */ }}\n"),
        })
        .collect()
}

#[gpui_kit::test]
fn colours_arrive_in_a_long_file(cx: &mut TestAppContext) {
    let (mut ui, solving) = open(cx, "a.rs", &long(20_000));
    let is_painted =
        |cx: &mut TestAppContext| solving.read_with(cx, |solving, cx| solving.field().read(cx).is_painted());
    until(ui.cx, "all is painted", is_painted);
    // From here on everything is a comment.
    ui.write("/* ");
    until(ui.cx, "all is painted again", is_painted);
    result(&mut ui, &solving);
}

/// `cargo test --release -p gitgud-native --test merge -- --ignored --nocapture`
#[gpui_kit::test]
#[ignore = "measures"]
fn twenty_thousand_lines_stay_quick(cx: &mut TestAppContext) {
    let (mut ui, solving) = open(cx, "a.rs", &long(20_000));
    let is_painted =
        |cx: &mut TestAppContext| solving.read_with(cx, |solving, cx| solving.field().read(cx).is_painted());
    until(ui.cx, "all is painted", is_painted);
    let mut slowest = Duration::ZERO;
    for (what, at) in [("at the start", 0), ("in the middle", 500_000), ("at the end", usize::MAX)] {
        let at = at.min(result(&mut ui, &solving).len());
        caret(&mut ui, &solving, at);
        for key in ["a", "\"", "/*"] {
            let mut longest = Duration::ZERO;
            for _ in 0..20 {
                let start = Instant::now();
                ui.at_once(|window, cx| window.input(key, cx));
                longest = longest.max(start.elapsed());
                ui.wait(1);
            }
            println!("{what}, {key}: at most {longest:?} with the picture");
            slowest = slowest.max(longest);
        }
    }
    assert!(slowest < Duration::from_millis(16), "{slowest:?}");
}

// ---- the whole view ----

const BACK: &str = "Back to the graph";

/// A repository that stopped in a merge, with `file` in conflict twice: `ours`
/// and `theirs` have two lines at the first place and one at the second.
/// Git makes one conflict of two that are close.
fn conflicted(place: &Place, name: &str, file: &str, end: &str) -> String {
    let path = place.repo(name);
    in_conflict(&path, file, end);
    stops(&path, &["merge", "-q", "other"]);
    path
}

fn stops(path: &str, args: &[&str]) {
    let run = std::process::Command::new("git").args(args).current_dir(path).output().unwrap();
    assert!(!run.status.success(), "it does not stop");
}

fn in_conflict(path: &str, file: &str, end: &str) {
    let text = |first: &str, second: &str| {
        format!("one\n{first}two\n3\n4\n5\nfour\n{second}five\n").replace('\n', end)
    };
    git(path, &["config", "core.autocrlf", "false"]);
    commit(path, file, &text("a\n", "b\n"), "Base");
    git(path, &["checkout", "-q", "-b", "other"]);
    commit(path, file, &text("theirs 1\ntheirs 2\n", "right\n"), "Theirs subject");
    git(path, &["checkout", "-q", "main"]);
    commit(path, file, &text("ours 1\nours 2\n", "left\n"), "Ours subject");
}

fn read(path: &str, file: &str) -> String {
    std::fs::read_to_string(format!("{path}/{file}")).unwrap()
}

fn front(ui: &mut Ui, model: &Entity<AppModel>) -> Entity<RepoState> {
    model.read_with(ui.cx, |model, _| model.active().cloned().unwrap())
}

/// Presses the only file in conflict, or the first.
fn solve(ui: &mut Ui) {
    let first = |ui: &mut Ui| {
        let all = ui.elements();
        let mut names = all.iter().filter_map(|one| one.label());
        names.find(|name| name.starts_with("Both changed: ")).map(str::to_owned)
    };
    shows(ui, "a conflict", |ui| first(ui).is_some());
    let first = first(ui).unwrap();
    ui.click(&first);
    sees(ui, "Lines of both sides");
}

fn sees(ui: &mut Ui, label: &str) {
    let start = Instant::now();
    while !ui.has(label) {
        let seen: Vec<_> = ui.elements().iter().filter_map(|of| of.label().map(str::to_owned)).collect();
        assert!(start.elapsed() < Duration::from_secs(60), "there is no {label} in {seen:#?}");
        wait(ui.cx, 5);
    }
}

fn is_solved(ui: &mut Ui, repo: &Entity<RepoState>) {
    until(ui.cx, "it is solved", |cx| repo.read_with(cx, |repo, _| repo.data().conflicts.is_empty()));
    is_quiet(ui, repo);
}

/// Everything that was asked for is done.
fn is_quiet(ui: &mut Ui, repo: &Entity<RepoState>) {
    until(ui.cx, "nothing runs", |cx| repo.read_with(cx, |repo, _| !repo.operations().is_any()));
    ui.wait(1);
}

fn field(ui: &mut Ui, file: &str) -> String {
    ui.find(&format!("Result for {file}")).value().unwrap_or_default().to_owned()
}

fn is_ticked(ui: &mut Ui, label: &str) -> Option<bool> {
    ui.find(label).checked()
}

#[gpui_kit::test]
fn a_conflict_is_solved_block_by_block(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    solve(&mut ui);
    assert!(ui.has("Conflict 1 of 2, 2 open"));
    ui.click("main, conflict 1: Lines: 2");
    assert!(ui.has("Conflict 1 of 2, 1 open"));
    ui.click("other, conflict 1: Lines: 2");
    ui.click("other, conflict 2: Lines: 1");
    assert!(ui.has("Conflict 2 of 2, all decided"));
    let text = "one\nours 1\nours 2\ntheirs 1\ntheirs 2\ntwo\n3\n4\n5\nfour\nright\nfive\n";
    assert_eq!(field(&mut ui, "a.txt"), text);
    assert!(read(&path, "a.txt").contains("<<<<<<<"), "nothing is written yet");
    ui.click("Save and mark resolved");
    is_solved(&mut ui, &repo);
    assert_eq!(read(&path, "a.txt"), text);
    assert_eq!(git(&path, &["status", "--short"]), "M  a.txt");
    assert!(!ui.has("Lines of both sides"), "the history is there again");
}

#[gpui_kit::test]
fn single_lines_of_both_sides_are_taken(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    solve(&mut ui);
    ui.click("other, line 3: theirs 2");
    ui.click("main, line 2: ours 1");
    assert_eq!(field(&mut ui, "a.txt"), "one\ntheirs 2\nours 1\ntwo\n3\n4\n5\nfour\n\nfive\n");
    assert_eq!(is_ticked(&mut ui, "main, line 2: ours 1"), Some(true));
    assert_eq!(is_ticked(&mut ui, "main, line 3: ours 2"), Some(false));
    ui.click("Swap order");
    assert_eq!(field(&mut ui, "a.txt"), "one\nours 1\ntheirs 2\ntwo\n3\n4\n5\nfour\n\nfive\n");
    // The same again takes it back.
    ui.click("main, line 2: ours 1");
    assert_eq!(is_ticked(&mut ui, "main, line 2: ours 1"), Some(false));
    ui.press("f7");
    ui.click("Neither");
    ui.click("Save and mark resolved");
    is_solved(&mut ui, &repo);
    assert_eq!(read(&path, "a.txt"), "one\ntheirs 2\ntwo\n3\n4\n5\nfour\nfive\n");
}

/// Git calls the branch that is built on "ours" in a rebase, and the own one
/// "theirs".
#[gpui_kit::test]
fn the_sides_have_the_names_of_their_branches(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let merged = conflicted(&place, "merged", "a.txt", "\n");
    let rebased = place.repo("rebased");
    in_conflict(&rebased, "a.txt", "\n");
    git(&rebased, &["checkout", "-q", "other"]);
    stops(&rebased, &["rebase", "-q", "main"]);
    let (mut ui, model) = start(&place, &[&merged, &rebased], cx);
    for (name, path, own) in [("merged", &merged, "main"), ("rebased", &rebased, "main")] {
        ui.click(name);
        is_read(&mut ui, &model);
        solve(&mut ui);
        let short = |of: &str| git(path, &["rev-parse", "--short=7", of]);
        let theirs = if name == "merged" { short("other") } else { short("REBASE_HEAD") };
        assert!(ui.has(&format!("Ours: {own} {} Ours subject", short("main"))), "{name}");
        assert!(ui.has(&format!("Theirs: other {theirs} Theirs subject")), "{name}");
        assert!(ui.has("main, line 2: ours 1") && ui.has("other, line 2: theirs 1"));
    }
}

#[gpui_kit::test]
fn resolved_is_offered_only_when_none_is_open(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    solve(&mut ui);
    let can = |ui: &mut Ui| ui.find("Save and mark resolved").disabled() != Some(true);
    assert!(!can(&mut ui));
    ui.click("main, conflict 1: Lines: 2");
    assert!(!can(&mut ui));
    ui.click("other, conflict 2: Lines: 1");
    assert!(can(&mut ui));
    ui.click("Reopen");
    assert!(!can(&mut ui));

    // All decided, but there is a line that looks like one of Git's.
    ui.click("other, conflict 2: Lines: 1");
    ui.click("Result for a.txt");
    ui.press("ctrl-home");
    ui.write("<<<<<<< mine");
    ui.press("enter");
    ui.click("Save and mark resolved");
    sees(&mut ui, "Markers in the text");
    ui.press("escape");
    is_quiet(&mut ui, &repo);
    assert!(git(&path, &["status", "--short"]).starts_with("UU"));
}

#[gpui_kit::test]
fn half_done_work_is_saved_and_goes_on_later(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    solve(&mut ui);
    ui.click("main, conflict 1: Lines: 2");
    assert!(ui.has("Not saved"));
    ui.press("ctrl-s");
    shows(&mut ui, "it is saved", |ui| !ui.has("Not saved"));
    is_quiet(&mut ui, &repo);
    let half = read(&path, "a.txt");
    assert!(half.starts_with("one\nours 1\nours 2\ntwo\n3\n4\n5\nfour\n<<<<<<< "), "{half}");
    assert!(git(&path, &["status", "--short"]).starts_with("UU"), "nothing is staged");
    ui.click(BACK);
    assert!(!ui.has("Lines of both sides"));
    solve(&mut ui);
    assert!(ui.has("Conflict 1 of 1, 1 open"));
    ui.click("other, conflict 1: Lines: 1");
    ui.click("Save and mark resolved");
    is_solved(&mut ui, &repo);
    assert_eq!(read(&path, "a.txt"), "one\nours 1\nours 2\ntwo\n3\n4\n5\nfour\nright\nfive\n");
}

#[gpui_kit::test]
fn the_text_stays_when_saving_fails(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    solve(&mut ui);
    ui.click("main, conflict 1: Lines: 2");
    ui.click("main, conflict 2: Lines: 1");
    let text = field(&mut ui, "a.txt");
    let refused = |ui: &mut Ui, times: usize| {
        ui.click("Save and mark resolved");
        until(ui.cx, "it says so", |cx| cx.update(|cx| app::notices(cx).read(cx).items().len() == times));
        is_quiet(ui, &repo);
        assert_eq!(field(ui, "a.txt"), text);
        assert!(ui.has("Not saved"));
    };
    // Another program lets nobody write to it.
    let taken = std::fs::OpenOptions::new().read(true).share_mode(1).open(format!("{path}/a.txt")).unwrap();
    refused(&mut ui, 1);
    drop(taken);
    // Then it is written, but Git cannot stage it.
    write(&path, ".git/index.lock", "");
    refused(&mut ui, 2);
    assert_eq!(read(&path, "a.txt"), text);
    std::fs::remove_file(format!("{path}/.git/index.lock")).unwrap();
    // What is there now is its own, so there is nothing to ask.
    ui.click("Save and mark resolved");
    is_solved(&mut ui, &repo);
    assert_eq!(read(&path, "a.txt"), text);
}

fn refresh(ui: &mut Ui, repo: &Entity<RepoState>) {
    let read = repo.update(ui.cx, |repo, cx| repo.refresh(Scope::All, cx));
    let is_over = std::rc::Rc::new(std::cell::Cell::new(false));
    let set = is_over.clone();
    ui.cx
        .foreground_executor()
        .spawn(async move {
            read.await;
            set.set(true);
        })
        .detach();
    until(ui.cx, "it is read again", |_| is_over.get());
    ui.wait(1);
}

/// Neither what was done here nor what somebody else made of the file is lost
/// without a question.
#[gpui_kit::test]
fn solved_elsewhere_meanwhile_is_asked_and_keeps_the_text(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    solve(&mut ui);
    ui.click("main, conflict 1: Lines: 2");
    let half = field(&mut ui, "a.txt");

    // Another program writes to it, and nobody has noticed yet.
    write(&path, "a.txt", "merged with a tool\n");
    ui.press("ctrl-s");
    sees(&mut ui, "File has changed");
    ui.press("escape");
    is_quiet(&mut ui, &repo);
    assert_eq!(read(&path, "a.txt"), "merged with a tool\n");
    refresh(&mut ui, &repo);
    assert!(ui.has("The file has changed outside GitGud. Saving asks before it replaces that."));
    assert_eq!(field(&mut ui, "a.txt"), half);

    // The file is deleted.
    std::fs::remove_file(format!("{path}/a.txt")).unwrap();
    refresh(&mut ui, &repo);
    assert_eq!(field(&mut ui, "a.txt"), half);

    // The merge is given up in a terminal.
    git(&path, &["merge", "--abort"]);
    refresh(&mut ui, &repo);
    const GONE: &str = "This conflict was solved or ended elsewhere. What you did here is still below.";
    assert!(ui.has(GONE));
    assert_eq!(field(&mut ui, "a.txt"), half);
    let before = read(&path, "a.txt");
    ui.press("ctrl-s");
    until(ui.cx, "it says so", |cx| cx.update(|cx| !app::notices(cx).read(cx).items().is_empty()));
    is_quiet(&mut ui, &repo);
    assert_eq!(read(&path, "a.txt"), before, "markers never go into a file without a conflict");

    ui.click("main, conflict 2: Lines: 1");
    ui.click("Save and mark resolved");
    sees(&mut ui, "Conflict already resolved");
    ui.press("escape");
    is_quiet(&mut ui, &repo);
    assert_eq!(read(&path, "a.txt"), before);
    let all = field(&mut ui, "a.txt");
    ui.click("Save and mark resolved");
    sees(&mut ui, "Conflict already resolved");
    ui.click("Replace");
    shows(&mut ui, "it is written", |ui| !ui.has(GONE));
    is_quiet(&mut ui, &repo);
    assert_eq!(read(&path, "a.txt"), all);
}

/// What is done here while the file is read again stays. It takes Git longer to
/// read it than the press comes after the list.
#[gpui_kit::test]
fn a_change_from_outside_does_not_replace_what_is_done_meanwhile(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    solve(&mut ui);
    let changed = read(&path, "a.txt").replacen("one\n", "one, by hand\n", 1);
    for (contents, seen) in [(changed.as_str(), "it is text"), ("no markers\n", "it is divided anew")] {
        write(&path, "a.txt", contents);
        let again = repo.update(ui.cx, |repo, cx| repo.refresh(Scope::All, cx));
        ui.cx.foreground_executor().spawn(again).detach();
        until(ui.cx, seen, |cx| {
            repo.read_with(cx, |repo, _| repo.data().conflicts[0].worktree.as_deref() == Some(contents))
        });
        ui.click("main, conflict 1: Lines: 2");
        let half = field(&mut ui, "a.txt");
        assert!(!half.contains("by hand"), "it was read already");
        sees(&mut ui, "The file has changed outside GitGud. Saving asks before it replaces that.");
        assert_eq!(field(&mut ui, "a.txt"), half);
        assert!(ui.has("Not saved"));

        // This one is wanted, so nothing is to be done to what goes.
        ui.click("Start again");
        sees(&mut ui, "Start again?");
        ui.press("enter");
        assert!(!ui.has("Lines of both sides"));
        sees(&mut ui, "Lines of both sides");
        assert!(ui.has("Conflict 1 of 2, 2 open"));
    }
}

/// A revert brings back what was before the commit, not what is in it.
#[gpui_kit::test]
fn a_revert_says_that_theirs_is_from_before(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    for (text, subject) in [("base\n", "Base"), ("added\n", "Add"), ("after\n", "After")] {
        commit(&path, "a.txt", text, subject);
    }
    stops(&path, &["revert", "--no-edit", "HEAD~1"]);
    let short = git(&path, &["rev-parse", "--short=7", "HEAD~1"]);
    let (mut ui, _) = start(&place, &[&path], cx);
    solve(&mut ui);
    assert!(ui.has(&format!("Theirs: before {short} Add")));
    assert!(ui.has(&format!("before {short}, line 1: base")));
}

/// A rebase that stops at two of the own commits, both times with `a.txt`.
fn twice(place: &Place) -> String {
    let path = place.repo("a");
    git(&path, &["config", "core.autocrlf", "false"]);
    commit(&path, "a.txt", "base\n", "Base");
    commit(&path, "b.txt", "base\n", "Base of b");
    git(&path, &["checkout", "-q", "-b", "mine"]);
    write(&path, "b.txt", "mine\n");
    git(&path, &["add", "b.txt"]);
    commit(&path, "a.txt", "first\n", "First");
    commit(&path, "a.txt", "second\n", "Second");
    git(&path, &["checkout", "-q", "main"]);
    write(&path, "b.txt", "main\n");
    git(&path, &["add", "b.txt"]);
    commit(&path, "a.txt", "main\n", "Main");
    git(&path, &["checkout", "-q", "mine"]);
    stops(&path, &["rebase", "-q", "main"]);
    path
}

/// Solves all with this text and goes on to the next stop, in a terminal.
fn go_on(path: &str, text: &str) {
    write(path, "a.txt", text);
    write(path, "b.txt", "solved\n");
    git(path, &["add", "a.txt", "b.txt"]);
    stops(path, &["-c", "core.editor=true", "rebase", "--continue"]);
}

/// What was done to one conflict never goes into the next one of the same file.
#[gpui_kit::test]
fn work_on_a_conflict_that_is_over_stays_out_of_the_next_one(cx: &mut TestAppContext) {
    const NOTICE: &str = "This file is in another conflict now. What you did for the one before is still below. \"Start again\" shows the new one.";
    let place = Place::new(cx);
    let path = twice(&place);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let name = |path: &str| git(path, &["rev-parse", "--short=7", "REBASE_HEAD"]);
    let first = name(&path);
    ui.with(|_, cx| merge::open(&repo, "a.txt", cx)); // both files have the button
    sees(&mut ui, "Lines of both sides");
    ui.click("mine, conflict 1: Lines: 1");
    let old = field(&mut ui, "a.txt");

    go_on(&path, "by hand\n");
    let conflict = read(&path, "a.txt");
    // Before the list knows of it, and after.
    for is_known in [false, true] {
        if is_known {
            refresh(&mut ui, &repo);
            assert!(ui.has(NOTICE));
        }
        assert!(ui.has(&format!("Theirs: mine {first} First")));
        for button in ["Save", "Save and mark resolved"] {
            ui.with(|_, cx| app::notices(cx).update(cx, |notices, cx| notices.change(cx, |all| all.clear())));
            ui.click(button);
            until(ui.cx, "it says so", |cx| cx.update(|cx| !app::notices(cx).read(cx).items().is_empty()));
            is_quiet(&mut ui, &repo);
            assert!(!ui.is_open(), "nothing can be agreed to");
            assert_eq!(read(&path, "a.txt"), conflict);
            assert!(git(&path, &["status", "--porcelain"]).contains("UU a.txt"));
            assert_eq!(field(&mut ui, "a.txt"), old);
        }
    }

    ui.click("Start again");
    sees(&mut ui, "Start again?");
    ui.press("enter");
    sees(&mut ui, &format!("Theirs: mine {} Second", name(&path)));
    assert!(!ui.has(NOTICE));
    ui.click("mine, conflict 1: Lines: 1");
    ui.click("Save and mark resolved");
    until(ui.cx, "it is solved", |cx| {
        repo.read_with(cx, |repo, _| repo.data().conflicts.iter().all(|file| file.path != "a.txt"))
    });
    assert_eq!(read(&path, "a.txt"), "second\n");
}

/// The same without work: the new conflict takes the place of the old one, and
/// of the message that the old one is solved.
#[gpui_kit::test]
fn the_next_conflict_of_a_file_is_shown(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = twice(&place);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.with(|_, cx| merge::open(&repo, "a.txt", cx)); // both files have the button
    sees(&mut ui, "Lines of both sides");
    ui.click("mine, conflict 1: Lines: 1");
    ui.click("Save and mark resolved");
    shows(&mut ui, "it is solved", |ui| ui.has("Next: b.txt"));
    is_quiet(&mut ui, &repo);
    go_on(&path, "by hand\n");
    refresh(&mut ui, &repo);
    let second = git(&path, &["rev-parse", "--short=7", "REBASE_HEAD"]);
    sees(&mut ui, &format!("Theirs: mine {second} Second"));
    assert!(!ui.has("Next: b.txt"));
}

/// A file that somebody else has solved while nothing was done here is not in
/// the way.
#[gpui_kit::test]
fn a_file_without_work_follows_what_others_do(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    solve(&mut ui);
    let half = read(&path, "a.txt").replacen(
        "<<<<<<< HEAD\nours 1\nours 2\n=======\ntheirs 1\ntheirs 2\n>>>>>>> other\n",
        "by hand\n",
        1,
    );
    write(&path, "a.txt", &half);
    refresh(&mut ui, &repo);
    shows(&mut ui, "it is read again", |ui| ui.has("Conflict 1 of 1, 1 open"));
    git(&path, &["add", "a.txt"]);
    refresh(&mut ui, &repo);
    shows(&mut ui, "it is closed", |ui| !ui.has("Lines of both sides"));
}

#[gpui_kit::test]
fn closing_with_unsaved_work_asks(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\n");
    let other = place.repo("b");
    let (mut ui, model) = start(&place, &[&other, &path], cx);
    let repo = front(&mut ui, &model);
    solve(&mut ui);
    let may_end = |ui: &mut Ui| ui.with(|window, cx| merge::may_end(window, cx).is_none());
    assert!(may_end(&mut ui));
    ui.click("main, conflict 1: Lines: 2");
    let half = field(&mut ui, "a.txt");
    ui.click(BACK);
    sees(&mut ui, "Close without saving?");
    ui.press("escape");
    is_quiet(&mut ui, &repo);
    assert_eq!(field(&mut ui, "a.txt"), half);

    // Another file, another tab, and even without its tab it is still there.
    write(&path, "b.txt", "new\n");
    ui.click("b");
    is_read(&mut ui, &model);
    model.update(ui.cx, |model, cx| model.close(&path, cx));
    ui.wait(1);
    assert!(!may_end(&mut ui));
    sees(&mut ui, "Conflicts not saved");
    ui.press("escape");
    model.update(ui.cx, |model, cx| model.open(&path, cx));
    is_read(&mut ui, &model);
    sees(&mut ui, "Not saved");
    assert_eq!(field(&mut ui, "a.txt"), half);

    ui.click(BACK);
    sees(&mut ui, "Close without saving?");
    ui.click("Close without saving");
    shows(&mut ui, "it is closed", |ui| !ui.has("Lines of both sides"));
    assert!(may_end(&mut ui));
    assert!(read(&path, "a.txt").contains("<<<<<<<"));
}

/// The other interface knows nothing of it either.
#[gpui_kit::test]
fn changing_the_interface_with_unsaved_work_asks(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    solve(&mut ui);
    ui.click("main, conflict 1: Lines: 2");
    let half = field(&mut ui, "a.txt");
    let choose_web = |ui: &mut Ui| {
        ui.with(|_, cx| gitgud_native::settings::open(SettingsTab::General, cx));
        sees(ui, "Interface");
        ui.click("Interface");
        ui.click("Standard");
        ui.click("Restart");
        sees(ui, "Conflicts not saved");
    };
    // Here is no program that could change, which is said when it is tried.
    let has_tried = |ui: &mut Ui| {
        ui.with(|_, cx| {
            app::notices(cx).read(cx).items().iter().any(
                |notice| matches!(&notice.facts, Facts::Error { text } if text == "there is no window yet"),
            )
        })
    };

    choose_web(&mut ui);
    ui.press("escape");
    ui.wait(100);
    assert!(!has_tried(&mut ui));
    assert_eq!(ui.find("Interface").value(), Some("Native (preview)"));

    choose_web(&mut ui);
    ui.click("Close and lose it");
    shows(&mut ui, "it does not change", has_tried);

    // It came to nothing, so nothing is lost.
    ui.click("Exit settings");
    is_read(&mut ui, &model);
    assert_eq!(field(&mut ui, "a.txt"), half);
}

#[gpui_kit::test]
fn another_profile_keeps_unsaved_work(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    solve(&mut ui);
    ui.click("main, conflict 1: Lines: 2");
    let half = field(&mut ui, "a.txt");
    let first = model.read_with(ui.cx, |model, _| model.profile().unwrap().id.clone());
    let is_there =
        |model: &AppModel, id: &str| !model.is_switching() && model.profile().is_some_and(|one| one.id == id);

    let draft = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    model.update(ui.cx, |model, cx| model.create_profile(draft, cx).detach());
    until(ui.cx, "the other profile", |cx| {
        model.read_with(cx, |model, _| !is_there(model, &first) && !model.is_switching())
    });
    // GitGud can end from there too.
    ui.with(|window, cx| assert!(merge::may_end(window, cx).is_some()));
    sees(&mut ui, "Conflicts not saved");
    ui.press("escape");

    model.update(ui.cx, |model, cx| model.switch_profile(&first, cx));
    until(ui.cx, "the first profile", |cx| model.read_with(cx, |model, _| is_there(model, &first)));
    is_read(&mut ui, &model);
    sees(&mut ui, "Not saved");
    assert_eq!(field(&mut ui, "a.txt"), half);
}

/// CRLF, a file with both, and one without an end at its last line.
#[gpui_kit::test]
fn line_ends_and_mark_stay(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\r\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let written = read(&path, "a.txt");
    // A mark in front, one line that ends in another way, and no end at all.
    let changed = format!("\u{feff}{}", written.replace("3\r\n", "3\n").trim_end());
    write(&path, "a.txt", &changed);
    refresh(&mut ui, &repo);
    solve(&mut ui);
    ui.click("main, conflict 1: Lines: 2");
    ui.click("other, conflict 2: Lines: 1");
    ui.click("Result for a.txt");
    ui.press("ctrl-home");
    ui.write("typed");
    ui.press("enter");
    ui.click("Save and mark resolved");
    is_solved(&mut ui, &repo);
    let wanted = "\u{feff}typed\r\none\r\nours 1\r\nours 2\r\ntwo\r\n3\n4\r\n5\r\nfour\r\nright\r\nfive";
    assert_eq!(read(&path, "a.txt"), wanted);
}

#[gpui_kit::test]
fn the_keyboard_reaches_everything(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    sees(&mut ui, "Both changed: a.txt");
    ui.tab_to("Changes");
    ui.press("down");
    ui.press("enter");
    sees(&mut ui, "Lines of both sides");
    assert_eq!(ui.focused(), ["Lines of both sides"]);
    // On the head of the first conflict: down to its first line, and over.
    ui.press("down");
    ui.press("space");
    assert_eq!(is_ticked(&mut ui, "main, line 2: ours 1"), Some(true));
    ui.press("right");
    ui.press("down");
    ui.press("space");
    assert_eq!(field(&mut ui, "a.txt"), "one\nours 1\ntheirs 2\ntwo\n3\n4\n5\nfour\n\nfive\n");
    ui.press("f7");
    assert!(ui.has("Conflict 2 of 2, 1 open"));
    ui.press("space");
    assert_eq!(field(&mut ui, "a.txt"), "one\nours 1\ntheirs 2\ntwo\n3\n4\n5\nfour\nright\nfive\n");
    ui.tab_to("Result for a.txt");
    ui.press("ctrl-home");
    ui.write("typed ");
    // Tab writes a tab there, so Escape leads out.
    ui.press("escape");
    assert_eq!(ui.focused(), ["Lines of both sides"]);
    ui.tab_to("Save and mark resolved");
    ui.press("enter");
    is_solved(&mut ui, &repo);
    assert_eq!(read(&path, "a.txt"), "typed one\nours 1\ntheirs 2\ntwo\n3\n4\n5\nfour\nright\nfive\n");
}

#[gpui_kit::test]
fn what_cannot_be_merged_as_text_says_why_and_offers_sides_and_tool(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    for (branch, bytes) in [("main", b"\0one"), ("other", b"\0two")] {
        if branch == "other" {
            git(&path, &["checkout", "-q", "-b", "other", "HEAD~1"]);
        }
        std::fs::write(format!("{path}/a.bin"), bytes).unwrap();
        git(&path, &["add", "a.bin"]);
        git(&path, &["commit", "-q", "-m", branch]);
    }
    git(&path, &["checkout", "-q", "main"]);
    stops(&path, &["merge", "-q", "other"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    sees(&mut ui, "Both added: a.bin");
    ui.click("Both added: a.bin");
    sees(&mut ui, "This file cannot be solved line by line");
    assert!(!ui.has("Result for a.bin"));
    assert!(ui.has("Open in tool"));
    ui.click("Take theirs");
    is_solved(&mut ui, &repo);
    assert_eq!(std::fs::read(format!("{path}/a.bin")).unwrap(), b"\0two");
    assert!(!ui.has("This file cannot be solved line by line"));
}

#[gpui_kit::test]
fn saving_is_refused_while_the_index_changes(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    solve(&mut ui);
    ui.click("main, conflict 1: Lines: 2");
    ui.click("main, conflict 2: Lines: 1");
    let turn = repo.read_with(ui.cx, |repo, _| repo.index_turn_now()).unwrap();
    let before = read(&path, "a.txt");
    ui.click("Save and mark resolved");
    until(ui.cx, "it says so", |cx| cx.update(|cx| !app::notices(cx).read(cx).items().is_empty()));
    assert_eq!(read(&path, "a.txt"), before);
    assert!(ui.has("Not saved"));
    drop(turn);
    ui.click("Save and mark resolved");
    is_solved(&mut ui, &repo);
}

#[gpui_kit::test]
fn the_next_file_is_offered(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let write_both = |text: &str| {
        write(&path, "a.txt", text);
        write(&path, "b [1].txt", text);
        git(&path, &["add", "."]);
        git(&path, &["commit", "-q", "-m", text]);
    };
    write_both("base");
    git(&path, &["checkout", "-q", "-b", "other"]);
    write_both("theirs");
    git(&path, &["checkout", "-q", "main"]);
    write_both("ours");
    stops(&path, &["merge", "-q", "other"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    ui.with(|_, cx| merge::open(&repo, "a.txt", cx));
    sees(&mut ui, "Lines of both sides");
    ui.click("main, conflict 1: Lines: 1");
    ui.click("Save and mark resolved");
    sees(&mut ui, "Next: b [1].txt");
    ui.click("Next: b [1].txt");
    sees(&mut ui, "Lines of both sides");
    ui.click("other, conflict 1: Lines: 1");
    ui.click("Save and mark resolved");
    is_solved(&mut ui, &repo);
    assert_eq!((read(&path, "a.txt").as_str(), read(&path, "b [1].txt").as_str()), ("ours", "theirs"));
}

#[gpui_kit::test]
fn starting_again_asks_and_takes_the_versions_of_git(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\n");
    write(&path, "a.txt", "all of it is gone\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    solve(&mut ui);
    // There are no markers in the file, so Git has divided it again.
    assert!(ui.has("Conflict 1 of 2, 2 open"));
    ui.click("main, conflict 1: Lines: 2");
    ui.press("ctrl-s");
    sees(&mut ui, "File has changed");
    ui.press("escape");
    is_quiet(&mut ui, &repo);
    assert_eq!(read(&path, "a.txt"), "all of it is gone\n");
    ui.click("Start again");
    sees(&mut ui, "Start again?");
    ui.press("enter");
    shows(&mut ui, "it is read", |ui| ui.has("Conflict 1 of 2, 2 open") && !ui.has("Not saved"));
    assert_eq!(read(&path, "a.txt"), "all of it is gone\n", "only saving writes");
}

/// Who opens something else sees it, and nothing that was done is lost.
#[gpui_kit::test]
fn another_file_in_the_middle_keeps_the_work(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\n");
    write(&path, "new.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    solve(&mut ui);
    ui.click("main, conflict 1: Lines: 2");
    let half = field(&mut ui, "a.txt");
    ui.resize(1000., 1000.); // or the list has to be scrolled to it
    sees(&mut ui, "+ new.txt");
    ui.click("+ new.txt");
    is_quiet(&mut ui, &repo);
    assert!(!ui.has("Lines of both sides"));
    solve(&mut ui);
    assert_eq!(field(&mut ui, "a.txt"), half);
}

/// What ends the work is there in the smallest window too.
#[gpui_kit::test]
fn all_buttons_are_within_reach_in_a_small_window(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "a", "a.txt", "\n");
    let (mut ui, _) = start(&place, &[&path], cx);
    solve(&mut ui);
    ui.click("main, conflict 1: Lines: 2");
    ui.resize(900., 600.);
    let view = ui.find("Solve conflicts in a.txt").bounds();
    for name in [
        "Back to the graph",
        "Next conflict",
        "Start again",
        "Auto-resolve with AI",
        "Neither",
        "Save",
        "Save and mark resolved",
    ] {
        let button = ui.find(name).bounds();
        assert!(
            button.right() <= view.right() && button.bottom() <= view.bottom(),
            "{name}: {button:?} in {view:?}"
        );
    }
}

/// Not only its head.
#[gpui_kit::test]
fn the_next_conflict_is_there_with_its_lines(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let some: String = (0..60).map(|n| format!("same {n}\n")).collect();
    let text = |one: &str| format!("{one} first\n{some}{one} second\n{some}");
    commit(&path, "a.txt", &text("old"), "Both");
    git(&path, &["checkout", "-q", "-b", "other"]);
    commit(&path, "a.txt", &text("theirs"), "Theirs");
    git(&path, &["checkout", "-q", "main"]);
    commit(&path, "a.txt", &text("ours"), "Ours");
    stops(&path, &["merge", "-q", "other"]);
    let (mut ui, _) = start(&place, &[&path], cx);
    solve(&mut ui);
    let middle = ui.find("Lines of both sides").bounds().center();
    // Its head is the last row in view.
    while !ui.has("main, conflict 2: Lines: 1") {
        ui.wheel(middle, -9.);
    }
    ui.wheel(middle, -18.);
    ui.press("f7");
    let view = ui.find("Lines of both sides").bounds();
    let line = ui.find("main, line 62: ours second").bounds();
    assert!(line.bottom() <= view.bottom(), "{line:?} in {view:?}");
}
