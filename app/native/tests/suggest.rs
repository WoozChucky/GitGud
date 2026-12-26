//! "Auto-resolve with AI": only when somebody presses the button, only what is
//! still open, and never into the file. The provider is a server of the test.

mod common;

use std::io::Read as _;
use std::net::TcpListener;
use std::sync::mpsc;

use common::host::Host;
use common::place::{commit, git, until, wait, write, Place};
use common::whole::{choose, is_read, shows, start};
use common::Ui;
use gitgud_native::app::{self, AppModel, RepoState};
use gitgud_native::merge;
use gitgud_native::merge::solving::{Said, Solving};
use gpui_kit::{
    div, prelude::*, App, Context, ElementId, Entity, FocusHandle, Focusable, Render, TestAppContext, Window,
};
use gud_merge::{Merge, Side, State, MARKER};
use gud_store::ai::ProviderConfig;
use gud_store::ProfileDraft;
use gud_ui_core::repo::Scope;
use serde_json::{json, Value};

const ASKED: &str = "/ai/chat/completions";
const ASK: &str = "Auto-resolve with AI";
const SIDES: &str = "Lines of both sides";
const FIELD: &str = "Result for a.txt";
const RESOLVE: &str = "Save and mark resolved";
const UNSEEN: &str = "Mark as resolved without looking at every suggestion?";
const LINE: &str = "Both changed: a.txt";
const OPEN: &str = "one\n\ntwo\n3\n4\n5\nfour\n\nfive\n";

/// The profile has this provider. Before the window opens.
fn provider(url: String) {
    let mut settings = gud_store::Settings::load().unwrap();
    let provider = ProviderConfig {
        name: "Test AI".into(),
        base_url: url,
        models: vec!["m".into()],
        default_model: None,
    };
    settings
        .change(|settings| {
            settings.ai.providers = vec![provider];
            settings.ai.active = Some("Test AI".into());
        })
        .unwrap();
}

fn says(host: &Host, text: &str) {
    let message = json!({ "role": "assistant", "content": text });
    host.answers("POST", ASKED, 200, json!({ "choices": [{ "message": message }] }));
}

fn host_with(text: &str) -> Host {
    let host = Host::start();
    provider(host.url("/ai"));
    says(&host, text);
    host
}

fn asked(host: &Host) -> usize {
    host.count("POST", ASKED)
}

/// A provider that never answers. Tells when a request came, and when the other
/// side has gone.
fn silent_provider() -> mpsc::Receiver<&'static str> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    provider(format!("http://{}/ai", listener.local_addr().unwrap()));
    let (tell, told) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok((mut connection, _)) = listener.accept() {
            let mut some = [0; 65536];
            let _ =
                tell.send(if connection.read(&mut some).is_ok_and(|n| n > 0) { "asked" } else { "empty" });
            while connection.read(&mut some).is_ok_and(|count| count > 0) {}
            let _ = tell.send("gone");
        }
    });
    told
}

/// A merge that stopped with two conflicts in `a.txt`, and two in `b.txt`.
fn conflicted(place: &Place, end: &str) -> String {
    conflicted_as("a", place, end)
}

fn conflicted_as(name: &str, place: &Place, end: &str) -> String {
    let path = place.repo(name);
    git(&path, &["config", "core.autocrlf", "false"]);
    let write_both = |first: &str, second: &str, subject: &str| {
        let text = format!("one\n{first}two\n3\n4\n5\nfour\n{second}five\n").replace('\n', end);
        write(&path, "b.txt", &text);
        git(&path, &["add", "b.txt"]);
        commit(&path, "a.txt", &text, subject);
    };
    write_both("a\n", "b\n", "Base");
    git(&path, &["checkout", "-q", "-b", "other"]);
    write_both("theirs 1\ntheirs 2\n", "right\n", "Theirs subject");
    git(&path, &["checkout", "-q", "main"]);
    write_both("ours 1\nours 2\n", "left\n", "Ours subject");
    stops(&path);
    path
}

fn stops(path: &str) {
    let run = std::process::Command::new("git").args(["merge", "-q", "other"]).current_dir(path).output();
    assert!(!run.unwrap().status.success(), "it does not stop");
}

fn front(ui: &mut Ui, model: &Entity<AppModel>) -> Entity<RepoState> {
    model.read_with(ui.cx, |model, _| model.active().cloned().unwrap())
}

fn sees(ui: &mut Ui, label: &str) {
    shows(ui, label, |ui| ui.has(label));
}

/// Opens `a.txt`.
fn solve(ui: &mut Ui, model: &Entity<AppModel>) {
    let repo = front(ui, model);
    until(ui.cx, "the conflicts are listed", |cx| {
        repo.read_with(cx, |repo, _| repo.data().conflicts.len() == 2)
    });
    ui.with(|_, cx| merge::open(&repo, "a.txt", cx));
    sees(ui, FIELD);
}

fn field(ui: &mut Ui) -> String {
    ui.find(FIELD).value().unwrap_or_default().to_owned()
}

fn read(path: &str) -> String {
    std::fs::read_to_string(format!("{path}/a.txt")).unwrap()
}

/// Everything that was said in a corner or is behind the bell.
fn told(ui: &mut Ui) -> String {
    let notices = ui.with(|_, cx| format!("{:?}", app::notices(cx).read(cx).items()));
    let seen: Vec<_> = ui.elements().iter().filter_map(|of| of.label().map(str::to_owned)).collect();
    format!("{notices} {seen:?}")
}

fn refresh(ui: &mut Ui, repo: &Entity<RepoState>) {
    let read = repo.update(ui.cx, |repo, cx| repo.refresh(Scope::All, cx));
    ui.cx.foreground_executor().spawn(read).detach();
}

const BOTH: &str = r#"{"conflict": 1, "lines": ["ours 1", "theirs 2"], "reason": "One of each."}
{"conflict": 2, "lines": ["left and right"]}"#;

#[gpui_kit::test]
fn suggestions_are_looked_at_before_they_are_saved(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = host_with(BOTH);
    let path = conflicted(&place, "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let (file, status) = (read(&path), git(&path, &["status", "--porcelain"]));
    solve(&mut ui, &model);
    ui.press("f7");
    wait(ui.cx, 200);
    assert_eq!(asked(&host), 0, "nobody has asked for anything");

    ui.press("shift-f7");
    ui.click(ASK);
    sees(&mut ui, "Suggested by AI: One of each.");
    let text = "one\nours 1\ntheirs 2\ntwo\n3\n4\n5\nfour\nleft and right\nfive\n";
    assert_eq!(field(&mut ui), text);
    assert!(ui.has("Conflict 1 of 2, all decided") && told(&mut ui).contains("Suggested by AI: 2"));

    // What was sent is this and no more.
    let body = host.requests().iter().find(|request| request.path == ASKED).unwrap().json();
    let question: Value = serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
    let conflict = |number, before: &[&str], ours: &[&str], base, theirs: &[&str], after: &[&str]| {
        json!({
            "conflict": number, "before": before, "ours": ours, "ancestor": [base], "theirs": theirs,
            "after": after,
        })
    };
    let between = ["two", "3", "4", "5", "four"];
    let first = conflict(1, &["one"], &["ours 1", "ours 2"], "a", &["theirs 1", "theirs 2"], &between);
    let second = conflict(2, &between, &["left"], "b", &["right"], &["five"]);
    assert_eq!(question, json!({ "file": "a.txt", "conflicts": [first, second] }));
    assert_eq!(body["messages"].as_array().unwrap().len(), 2);

    // It is in no file, and goes away in one step.
    wait(ui.cx, 200);
    assert_eq!((read(&path), git(&path, &["status", "--porcelain"])), (file.clone(), status.clone()));
    ui.click(FIELD);
    ui.press("ctrl-z");
    assert_eq!(field(&mut ui), OPEN);
    assert!(!ui.has("Suggested by AI: One of each."));
    ui.press("ctrl-y");
    assert_eq!(field(&mut ui), text);

    // The caret went to the last; nobody has stepped to the first.
    assert!(ui.has("Conflict 2 of 2, all decided"));
    ui.click(RESOLVE);
    sees(&mut ui, UNSEEN);
    assert!(told(&mut ui).contains("Suggestions of the AI in a.txt that nobody has looked at yet: 1"));
    ui.press("escape");
    ui.wait(1);
    assert_eq!((read(&path), git(&path, &["status", "--porcelain"])), (file, status));
    assert_eq!(asked(&host), 1);

    // One is agreed to, the other one was looked at.
    ui.press("f7");
    sees(&mut ui, "Suggested by AI: One of each.");
    ui.click("Keep");
    assert!(!ui.has("Suggested by AI: One of each."));
    ui.click(RESOLVE);
    until(ui.cx, "it is solved", |cx| repo.read_with(cx, |repo, _| repo.data().conflicts.len() == 1));
    assert_eq!(read(&path), text);
    assert!(git(&path, &["status", "--porcelain"]).contains("M  a.txt"));
}

/// The file has no markers any more, but nobody knows what is in it.
#[gpui_kit::test]
fn the_panel_asks_about_suggestions_too(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = host_with(BOTH);
    let path = conflicted(&place, "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    // The menu offers it once whatever ran before is over.
    let press = |ui: &mut Ui, line: &str, name: &str| {
        let file = ElementId::from("a.txt");
        shows(ui, name, |ui| {
            if ui.has(line) {
                let at = ui.find(line).bounds().center();
                ui.move_to(at);
            }
            let mut all = ui.elements().into_iter().filter(|one| one.path().contains(&file));
            all.any(|one| one.label() == Some(name) && one.disabled() != Some(true))
        });
        choose(ui, line, name);
    };
    let suggest = |ui: &mut Ui, times: usize| {
        ui.click(ASK);
        until(ui.cx, "it is asked", |_| asked(&host) == times);
        sees(ui, "Suggested by AI: One of each.");
        ui.press("ctrl-s");
        shows(ui, "it is saved", |_| read(&path).contains("left and right"));
    };
    // Git locks the index for a moment otherwise, and what the window does then fails.
    let is_staged = || git(&path, &["--no-optional-locks", "status", "--short"]).contains("M  a.txt");
    let asks = |ui: &mut Ui, count: usize| {
        press(ui, LINE, "Mark resolved");
        sees(ui, UNSEEN);
        let hint = format!("Suggestions of the AI in a.txt that nobody has looked at yet: {count}");
        assert!(told(ui).contains(&hint), "{}", told(ui));
        ui.press("escape");
        wait(ui.cx, 200);
        assert!(!is_staged());
    };
    solve(&mut ui, &model);
    suggest(&mut ui, 1);
    asks(&mut ui, 2);
    // What is looked at after it was saved counts, also once the file is closed.
    ui.click("Next conflict");
    asks(&mut ui, 1);
    ui.click("Back to the graph");
    asks(&mut ui, 1);
    ui.click("Mark all resolved");
    shows(&mut ui, "what was left out", |ui| {
        told(ui).contains("With suggestions of the AI that nobody has looked at:\\na.txt")
    });
    assert!(!is_staged());
    // Whoever begins anew and changes his mind still has them in the file.
    solve(&mut ui, &model);
    ui.click("Start again");
    sees(&mut ui, "Start again?");
    ui.press("enter");
    sees(&mut ui, "Conflict 1 of 2, 2 open");
    ui.click("Back to the graph");
    asks(&mut ui, 1);

    press(&mut ui, LINE, "Mark resolved");
    sees(&mut ui, UNSEEN);
    ui.press("enter");
    shows(&mut ui, "what was agreed to is staged", |_| is_staged());
    // It is the same conflict again, with nothing of the AI in it.
    press(&mut ui, "Resolved: a.txt", "Undo");
    sees(&mut ui, LINE);
    write(&path, "a.txt", "by hand\n");
    refresh(&mut ui, &repo);
    until(ui.cx, "it is seen", |cx| {
        repo.read_with(cx, |repo, _| repo.data().conflicts.iter().any(|file| !file.has_markers))
    });
    press(&mut ui, LINE, "Mark resolved");
    shows(&mut ui, "what was written by hand is staged", |_| is_staged());

    // Nobody is asked about what was looked at.
    press(&mut ui, "Resolved: a.txt", "Undo");
    sees(&mut ui, LINE);
    solve(&mut ui, &model);
    suggest(&mut ui, 2);
    ui.click("Next conflict");
    ui.click("Next conflict");
    press(&mut ui, LINE, "Mark resolved");
    shows(&mut ui, "what was looked at is staged", |_| is_staged());
}

/// The one in view is there without a step to it.
#[gpui_kit::test]
fn a_click_into_a_suggestion_looks_at_it(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let _host = host_with(BOTH);
    let path = conflicted(&place, "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    solve(&mut ui, &model);
    ui.click(ASK);
    sees(&mut ui, "Suggested by AI: One of each.");
    let count = |ui: &mut Ui, count: usize| {
        ui.click(RESOLVE);
        sees(ui, UNSEEN);
        let hint = format!("Suggestions of the AI in a.txt that nobody has looked at yet: {count}");
        assert!(told(ui).contains(&hint), "{}", told(ui));
        ui.press("escape");
        ui.wait(1);
    };
    count(&mut ui, 2);
    let field = ui.find(FIELD).bounds();
    // Into the third line, which is the second one of the first conflict.
    ui.click_at(gpui_kit::point(field.center().x, field.top() + gpui_kit::px(4. + 2.5 * 18.)));
    count(&mut ui, 1);
}

/// The keyboard goes on from where it was, and what the panel solves meanwhile is
/// not offered any more.
#[gpui_kit::test]
fn after_a_file_comes_the_next_one(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    solve(&mut ui, &model);
    ui.click("main, conflict 1: Lines: 2");
    ui.click("main, conflict 2: Lines: 1");
    ui.tab_to(RESOLVE);
    ui.press("enter");
    shows(&mut ui, "the next one", |ui| ui.focused().contains(&"Next: b.txt".into()));
    choose(&mut ui, "Both changed: b.txt", "Ours: main");
    until(ui.cx, "all are solved", |cx| repo.read_with(cx, |repo, _| repo.data().conflicts.is_empty()));
    shows(&mut ui, "the graph", |ui| !ui.has("Next: b.txt"));
    assert_eq!(repo.read_with(ui.cx, |repo, _| repo.solving().map(str::to_owned)), None);
}

/// Neither what is ticked nor what is typed while the AI works.
#[gpui_kit::test]
fn a_decision_is_never_changed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = host_with(BOTH);
    let path = conflicted(&place, "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    solve(&mut ui, &model);
    let gate = host.holds(ASKED);
    ui.click(ASK);
    until(ui.cx, "it is asked", |_| asked(&host) == 1);
    assert!(ui.has("The AI is working on conflicts: 2") && !ui.has(ASK));
    ui.click("main, conflict 1: Lines: 2");
    gate.open();
    sees(&mut ui, ASK);
    let mine = "one\nours 1\nours 2\ntwo\n3\n4\n5\nfour\nleft and right\nfive\n";
    assert_eq!(field(&mut ui), mine);
    assert!(told(&mut ui).contains("Suggested by AI: 1"));

    // The second is opened again and typed into; now only what is open is asked
    // about, and that is the first.
    ui.press("f7");
    ui.click("Reopen");
    ui.click("main, conflict 1: Lines: 2");
    assert_eq!(field(&mut ui), OPEN);
    let gate = host.holds(ASKED);
    ui.click(ASK);
    until(ui.cx, "it is asked", |_| asked(&host) == 2);
    // The way to it puts the caret there.
    ui.press("f7");
    ui.tab_to(FIELD);
    ui.write("by hand");
    gate.open();
    sees(&mut ui, ASK);
    assert_eq!(field(&mut ui), "one\nours 1\ntheirs 2\ntwo\n3\n4\n5\nfour\nby hand\nfive\n");
    // The caret is still behind what was typed.
    ui.write("!");
    assert!(field(&mut ui).contains("by hand!\n"));
}

#[gpui_kit::test]
fn an_answer_that_does_not_fit_leaves_it_open(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = host_with("");
    let path = conflicted(&place, "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    solve(&mut ui, &model);
    const UNUSABLE: &str = "The AI gave no answer for this one that can be used";
    for (at, (reply, seen)) in [
        ("Here you are: take ours.", UNUSABLE),
        ("```json\n{\"conflict\": 1, \"lines\": [\"ours", UNUSABLE),
        (r#"{"conflict": 7, "lines": ["x"]}"#, UNUSABLE),
        (r#"{"conflict": 1, "lines": ["<<<<<<< main"]}"#, UNUSABLE),
        (r#"{"conflict": 1, "lines": "x"}"#, UNUSABLE),
        (
            r#"{"conflict": 1, "undecided": true, "reason": "Both\nare \u202egood"}"#,
            "The AI could not decide this one: Both are",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        says(&host, reply);
        ui.click(ASK);
        until(ui.cx, "it is asked", |_| asked(&host) == at + 1);
        sees(&mut ui, ASK);
        assert!(ui.has("Conflict 1 of 2, 2 open"), "{reply}");
        assert_eq!(field(&mut ui), OPEN);
        let there = told(&mut ui);
        assert!(there.contains(seen) && !there.contains('\u{202e}'), "{there}");
    }
    // As the other buttons say it.
    host.answers("POST", ASKED, 500, json!({ "error": { "message": "out of order" } }));
    ui.click(ASK);
    shows(&mut ui, "what is wrong", |ui| told(ui).contains("out of order"));
    sees(&mut ui, ASK);
    assert_eq!(field(&mut ui), OPEN);
}

/// By Cancel, by closing the file, by starting again, by another profile, and
/// when there is nothing left to solve.
#[gpui_kit::test]
fn nobody_waits_for_an_answer_that_nobody_needs(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let provider = silent_provider();
    let path = conflicted(&place, "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let ask = |ui: &mut Ui| {
        sees(ui, ASK);
        ui.click(ASK);
        until(ui.cx, "it is asked", |_| provider.try_recv() == Ok("asked"));
    };
    let is_gone = |ui: &mut Ui| until(ui.cx, "nobody waits", |_| provider.try_recv() == Ok("gone"));
    solve(&mut ui, &model);
    ask(&mut ui);
    ui.click("Cancel");
    is_gone(&mut ui);
    assert!(ui.has(ASK) && field(&mut ui) == OPEN);

    ask(&mut ui);
    ui.click("Back to the graph");
    is_gone(&mut ui);
    solve(&mut ui, &model);

    ask(&mut ui);
    ui.click("Start again");
    sees(&mut ui, "Start again?");
    ui.press("enter");
    is_gone(&mut ui);
    sees(&mut ui, SIDES);

    ask(&mut ui);
    ui.click("main, conflict 1: Lines: 2");
    ui.click("main, conflict 2: Lines: 1");
    is_gone(&mut ui);
    assert!(ui.has("Conflict 2 of 2, all decided"));

    ui.click("Reopen");
    ask(&mut ui);
    let work = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    model.update(ui.cx, |model, cx| model.create_profile(work, cx).detach());
    is_gone(&mut ui);
}

/// The merge is given up in a terminal, and another one stops at the same file.
#[gpui_kit::test]
fn an_answer_about_another_conflict_goes_nowhere(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = host_with(BOTH);
    let path = conflicted(&place, "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    solve(&mut ui, &model);
    ui.click("main, conflict 1: Lines: 2");
    let mine = field(&mut ui);
    let gate = host.holds(ASKED);
    ui.click(ASK);
    until(ui.cx, "it is asked", |_| asked(&host) == 1);
    git(&path, &["merge", "--abort"]);
    commit(&path, "a.txt", "one\nnew\ntwo\n3\n4\n5\nfour\nnew\nfive\n", "Again");
    stops(&path);
    gate.open();
    sees(&mut ui, ASK);
    shows(&mut ui, "it says so", |ui| told(ui).contains("The answer of the AI was dropped"));
    assert_eq!(field(&mut ui), mine);

    // When GitGud has seen it, nothing can be asked about the old one either.
    refresh(&mut ui, &repo);
    shows(&mut ui, "it says so", |ui| told(ui).contains("This file is in another conflict now."));
    ui.click(ASK);
    wait(ui.cx, 200);
    assert_eq!((asked(&host), field(&mut ui)), (1, mine));
}

#[gpui_kit::test]
fn another_file_gets_nothing_of_the_answer(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = host_with(BOTH);
    let path = conflicted(&place, "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    solve(&mut ui, &model);
    let gate = host.holds(ASKED);
    ui.click(ASK);
    until(ui.cx, "it is asked", |_| asked(&host) == 1);
    ui.with(|_, cx| merge::open(&repo, "b.txt", cx));
    sees(&mut ui, "Result for b.txt");
    gate.open();
    wait(ui.cx, 300);
    assert_eq!(ui.find("Result for b.txt").value(), Some(OPEN));
    ui.with(|_, cx| merge::open(&repo, "a.txt", cx));
    sees(&mut ui, FIELD);
    assert_eq!(field(&mut ui), OPEN);
}

/// The same file, in the same conflict, in the next tab.
#[gpui_kit::test]
fn another_repository_gets_nothing_of_the_answer(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = host_with(BOTH);
    let paths = ["a", "b"].map(|name| conflicted_as(name, &place, "\n"));
    let (mut ui, model) = start(&place, &[&paths[1], &paths[0]], cx);
    solve(&mut ui, &model);
    let gate = host.holds(ASKED);
    ui.click(ASK);
    until(ui.cx, "it is asked", |_| asked(&host) == 1);
    let first = front(&mut ui, &model);
    let other = if first.read_with(ui.cx, |repo, _| repo.path() == paths[0]) { "b" } else { "a" };
    ui.click(other);
    is_read(&mut ui, &model);
    assert!(front(&mut ui, &model) != first);
    solve(&mut ui, &model);
    gate.open();
    wait(ui.cx, 300);
    // That it is done is said in every tab.
    shows(&mut ui, "it is done", |ui| told(ui).contains("Suggested by AI: 2"));
    assert_eq!(field(&mut ui), OPEN);
    assert!(!told(&mut ui).contains("One of each."));

    // It is where it was asked for, and in no file.
    ui.click(if other == "b" { "a" } else { "b" });
    is_read(&mut ui, &model);
    assert!(front(&mut ui, &model) == first);
    shows(&mut ui, "it is suggested", |ui| told(ui).contains("Suggested by AI: One of each."));
    assert!(field(&mut ui).contains("ours 1\ntheirs 2"));
    assert!(paths.iter().all(|path| read(path).contains("<<<<<<<")));
}

#[gpui_kit::test]
fn without_a_provider_the_settings_open(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = conflicted(&place, "\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    solve(&mut ui, &model);
    ui.click(ASK);
    sees(&mut ui, "Exit settings");
}

#[gpui_kit::test]
fn line_ends_are_those_of_the_file(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = host_with(
        "{\"conflict\": 1, \"lines\": [\"\\tnew 1\", \"new 2\"]}\n{\"conflict\": 2, \"lines\": []}",
    );
    let path = conflicted(&place, "\r\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    solve(&mut ui, &model);
    ui.click(ASK);
    sees(&mut ui, "Conflict 1 of 2, all decided");
    ui.press("ctrl-s");
    shows(&mut ui, "it is written", |_| !read(&path).contains("<<<<"));
    assert_eq!(read(&path), "one\r\n\tnew 1\r\nnew 2\r\ntwo\r\n3\r\n4\r\n5\r\nfour\r\nfive\r\n");
    assert!(git(&path, &["status", "--porcelain"]).contains("UU a.txt"), "it is not staged");
    assert_eq!(asked(&host), 1);
}

// ---- the field by itself ----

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

/// Text appears above the caret and below it, and whoever types goes on.
#[gpui_kit::test]
fn whoever_types_stays_in_place(cx: &mut TestAppContext) {
    let conflict = |n| format!("<<<<<<< main\nours {n}\n=======\ntheirs {n}\n>>>>>>> other\n");
    let marked = format!("{}middle\n{}{}", conflict(1), conflict(2), conflict(3));
    let merge = Merge::read(&marked, MARKER).unwrap();
    let (mut ui, view) =
        Ui::open(cx, |window, cx| Alone(cx.new(|cx| Solving::new(merge, "Result", None, window, cx))));
    let solving = view.read_with(ui.cx, |view, _| view.0.clone());
    ui.with(|window, cx| view.focus_handle(cx).focus(window, cx));
    ui.with(|_, cx| {
        let state = solving.read(cx).field().read(cx).state().clone();
        state.update(cx, |state, cx| state.set_selected_range(4..4, cx));
    });
    ui.write("X");
    ui.with(|window, cx| {
        let new = |n: usize| Said::Lines(vec![format!("a {n}"), format!("b {n}")], None);
        let said = (0..3).map(|at| (at, new(at))).collect();
        assert_eq!(solving.update(cx, |solving, cx| solving.suggest(said, window, cx)), 3);
    });
    ui.write("Y");
    solving.read_with(ui.cx, |solving, cx| {
        assert_eq!(solving.merge().result(), "a 0\nb 0\nmidXYdle\na 1\nb 1\na 2\nb 2\n");
        assert_eq!(solving.field().read(cx).text(cx), solving.merge().result());
        assert_eq!(solving.unseen(), 3);
    });
    // A tick in a side takes the place of a suggestion.
    ui.with(|window, cx| {
        solving.update(cx, |solving, cx| {
            solving.pick(1, window, cx, |merge| {
                merge.tick(1, Side::Ours, 0..1, true);
            });
            assert_eq!(solving.merge().conflicts()[1].state, State::Taken { lines: vec![(Side::Ours, 0)] });
            assert_eq!(solving.unseen(), 2);
        });
    });
}
