//! Where HEAD and the branches have been.

mod common;

use common::place::{commit, git, until, Place};
use common::whole::{shows, start};
use common::Ui;
use gitgud_native::app::AppModel;
use gitgud_native::reflog;
use gpui_kit::test::{ElementSnapshot, TestEventExt as _};
use gpui_kit::{Entity, MouseButton, TestAppContext};
use gud_ui_core::repo::Scope;

fn open(ui: &mut Ui, model: &Entity<AppModel>) {
    ui.with(|window, cx| {
        let repo = model.read(cx).active().cloned().unwrap();
        reflog::open(&repo, window, cx);
    });
    ui.wait(0);
}

fn has_entry(ui: &mut Ui, text: &str) -> bool {
    ui.elements().iter().any(|element| element.label().is_some_and(|label| label.contains(text)))
}

fn entry(ui: &mut Ui, text: &str) -> ElementSnapshot {
    let found = ui.elements().into_iter().find(|element| element.label().is_some_and(|it| it.contains(text)));
    found.unwrap_or_else(|| panic!("{text} is not there"))
}

/// All that a screen reader gets, with the lines of the change.
fn change(ui: &mut Ui) -> String {
    ui.with(|window, _| window.debug_a11y_tree_json()).unwrap()
}

#[gpui_kit::test]
fn the_reflog_of_head_and_of_a_branch(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    git(&path, &["branch", "topic"]);
    git(&path, &["checkout", "-q", "topic"]);
    commit(&path, "b.txt", "b\n", "On the topic");
    git(&path, &["checkout", "-q", "main"]);
    // A file with the name of a branch is no reason to fail.
    common::place::write(&path, "topic", "x\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    open(&mut ui, &model);
    shows(&mut ui, "HEAD has moved", |ui| has_entry(ui, "HEAD@{0} checkout: moving from topic to main"));
    assert!(has_entry(&mut ui, "commit: On the topic"));

    // They can come after the dialog.
    until(ui.cx, "the branches are read", |cx| {
        model.read_with(cx, |model, cx| {
            model.active().is_some_and(|repo| repo.read(cx).data().branches.is_some())
        })
    });
    ui.click("Which ref's reflog to show");
    ui.press("down");
    ui.press("down");
    ui.press("enter");
    shows(&mut ui, "the branch was committed to", |ui| has_entry(ui, "topic@{0} commit: On the topic"));
    assert!(!has_entry(&mut ui, "checkout: moving"), "that was not the branch");
    ui.press("escape");
    assert!(!has_entry(&mut ui, "topic@{0}"));
}

#[gpui_kit::test]
fn an_entry_shows_its_change(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    commit(&path, "lost.txt", "found again\n", "To be lost");
    git(&path, &["reset", "-q", "--hard", "HEAD~1"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    open(&mut ui, &model);
    shows(&mut ui, "it is there", |ui| has_entry(ui, "commit: To be lost"));
    // The keyboard is on the list already.
    ui.press("down");
    ui.press("down");
    shows(&mut ui, "what it changed", |ui| change(ui).contains("found again"));
    assert!(change(&mut ui).contains("lost.txt"));

    // And it can be brought back.
    let at = entry(&mut ui, "commit: To be lost").bounds().center();
    ui.with(|window, cx| window.pointer_down(at, MouseButton::Right, cx));
    ui.with(|window, cx| window.pointer_up(at, MouseButton::Right, cx));
    ui.click("Create branch here…");
    shows(&mut ui, "the form", |ui| ui.has("Create"));
    ui.write("rescued");
    ui.press("enter");
    until(ui.cx, "the branch is there", |_| {
        let mut run = std::process::Command::new("git");
        let run = run.current_dir(&path).args(["log", "-1", "--format=%s", "rescued"]).output().unwrap();
        String::from_utf8_lossy(&run.stdout).contains("To be lost")
    });
}

#[gpui_kit::test]
fn an_entry_whose_commit_is_gone_says_so(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, model) = start(&place, &[&path], cx);
    let oid = commit(&path, "gone.txt", "gone\n", "To be gone");
    open(&mut ui, &model);
    shows(&mut ui, "it is there", |ui| has_entry(ui, "commit: To be gone"));
    let object = format!("{path}/.git/objects/{}/{}", &oid[..2], &oid[2..]);
    std::fs::rename(&object, format!("{path}/moved-away")).unwrap();
    ui.press("down");
    shows(&mut ui, "Git says what is wrong", |ui| change(ui).contains("bad object"));
}

#[gpui_kit::test]
fn a_repository_without_a_reflog_says_so(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.empty_repo("new");
    let (mut ui, model) = start(&place, &[&path], cx);
    open(&mut ui, &model);
    shows(&mut ui, "there is none", |ui| ui.has("No reflog entries."));
}

/// The dialog is there before the branches, and one that is shown goes away.
#[gpui_kit::test]
fn the_choice_follows_the_branches(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, model) = start(&place, &[&path], cx);
    open(&mut ui, &model);
    git(&path, &["branch", "late"]);
    let refresh = |ui: &mut Ui| {
        ui.with(|_, cx| {
            let repo = model.read(cx).active().cloned().unwrap();
            repo.update(cx, |repo, cx| drop(repo.refresh(Scope::All, cx)));
        });
    };
    let has_branch = |ui: &mut Ui| {
        model.read_with(ui.cx, |model, cx| {
            let repo = model.active().unwrap().read(cx);
            repo.facts().branches.iter().any(|branch| branch.name == "late")
        })
    };
    refresh(&mut ui);
    shows(&mut ui, "the branch is read", has_branch);
    ui.click("Which ref's reflog to show");
    ui.press("down");
    ui.press("enter");
    shows(&mut ui, "its past", |ui| has_entry(ui, "late@{0}"));
    git(&path, &["branch", "-D", "late"]);
    refresh(&mut ui);
    shows(&mut ui, "that of HEAD again", |ui| has_entry(ui, "HEAD@{0}"));
    assert_eq!(ui.find("Which ref's reflog to show").value(), Some("HEAD"));
}
