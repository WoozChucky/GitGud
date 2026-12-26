//! What waits for somebody: the banner of a merge, revert, cherry-pick or rebase,
//! the message for its commit, and what is asked before it ends. In
//! `app/ui/features/layout/stopped.test.tsx` are the same tests for the web
//! interface.

mod common;

use common::place::{commit, git, until, write, Place};
use common::whole::{shows, start};
use common::Ui;
use gitgud_native::app::AppModel;
use gpui_kit::{Entity, TestAppContext};

const SUMMARY: &str = "Commit summary";
const KEPT: &str = "Work that was in no commit was kept as a copy, for 30 days.";

/// `main` and `other` have both changed the same file. `other` has a new one
/// besides, and `main` waits in this operation.
fn waits(place: &Place, name: &str, args: &[&str]) -> String {
    let path = place.repo(name);
    commit(&path, "a.txt", "old\n", "Old");
    git(&path, &["checkout", "-q", "-b", "other"]);
    write(&path, "new.txt", "new\n");
    git(&path, &["add", "new.txt"]);
    commit(&path, "a.txt", "theirs\n", "Theirs");
    git(&path, &["checkout", "-q", "main"]);
    commit(&path, "a.txt", "ours\n", "Ours");
    let run = std::process::Command::new("git").args(args).current_dir(&path).output().unwrap();
    assert!(!run.status.success(), "it does not stop");
    path
}

fn sees(ui: &mut Ui, label: &str) {
    shows(ui, label, |ui| ui.has(label));
}

fn summary(ui: &mut Ui) -> String {
    ui.find(SUMMARY).value().unwrap_or_default().to_owned()
}

fn is_over(ui: &mut Ui, model: &Entity<AppModel>) {
    until(ui.cx, "it is over", |cx| {
        model.read_with(cx, |model, cx| {
            let repo = model.active().unwrap().read(cx);
            repo.data().stopped().is_none() && !repo.operations().is_any()
        })
    });
}

fn read(path: &str, file: &str) -> String {
    std::fs::read_to_string(format!("{path}/{file}")).unwrap()
}

fn stage(path: &str, text: &str) {
    write(path, "a.txt", text);
    git(path, &["add", "a.txt"]);
}

#[gpui_kit::test]
fn a_stopped_merge_and_revert_have_a_banner(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let merged = waits(&place, "merged", &["merge", "-q", "other"]);
    let reverted = waits(&place, "reverted", &["revert", "--no-edit", "main~1"]);
    let picked = waits(&place, "picked", &["cherry-pick", "other"]);
    let short = |path: &str, of: &str| git(path, &["rev-parse", "--short=7", of]);
    let banners = [
        (&merged, "Merging other".to_owned()),
        (&reverted, format!("Reverting {}", short(&reverted, "main~1"))),
        (&picked, format!("Cherry-picking {}", short(&picked, "other"))),
    ];
    for (path, banner) in banners {
        let (mut ui, _) = start(&place, &[path], cx);
        sees(&mut ui, &banner);
        assert_eq!(ui.find("Continue").disabled(), Some(true), "one file is in conflict");
        stage(path, "solved\n");
        shows(&mut ui, "it can go on", |ui| ui.find("Continue").disabled() != Some(true));
    }
}

/// Behind the button of the message, and later behind the bell.
#[gpui_kit::test]
fn what_an_abort_took_is_brought_back(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = waits(&place, "a", &["merge", "-q", "other"]);
    write(&path, "a.txt", "solved by hand\n");
    let into = std::path::PathBuf::from(place.repo("into"));
    let (mut ui, model) = start(&place, &[&path], cx);
    sees(&mut ui, "Abort");
    ui.click("Abort");
    sees(&mut ui, "Abort the merge?");
    ui.press("enter");
    is_over(&mut ui, &model);
    sees(&mut ui, KEPT);
    let folders = || {
        let all = std::fs::read_dir(&into).unwrap().map(|entry| entry.unwrap().path());
        all.filter(|path| path.to_string_lossy().contains("a-kept-")).collect::<Vec<_>>()
    };

    // Who changes his mind has nothing done.
    ui.click("Bring back");
    ui.cx.simulate_path_prompt_response(|_| None);
    ui.wait(1);
    assert!(folders().is_empty());

    ui.click("Notifications");
    ui.click("Bring back");
    let chosen = into.clone();
    ui.cx.simulate_path_prompt_response(move |options| {
        assert!(options.directories && !options.files);
        Some(vec![chosen])
    });
    shows(&mut ui, "it is back", |ui| {
        ui.elements()
            .iter()
            .any(|of| of.label().is_some_and(|label| label.starts_with("It is back in the folder ")))
    });
    let [folder] = &folders()[..] else { panic!("{:?}", folders()) };
    let text = std::fs::read_to_string(folder.join("folder/a.txt")).unwrap();
    assert_eq!(text, "solved by hand\n");
    assert_eq!(read(&path, "a.txt"), "ours\n", "what is there now stays");
}

/// In all four, with what goes with them.
#[gpui_kit::test]
fn aborting_asks_first(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let kinds: [(&str, &[&str], &str); 4] = [
        ("merged", &["merge", "-q", "other"], "Abort the merge?"),
        ("reverted", &["revert", "--no-edit", "main~1"], "Abort the revert?"),
        ("picked", &["cherry-pick", "other"], "Abort the cherry-pick?"),
        ("rebased", &["rebase", "-q", "other"], "Abort the rebase?"),
    ];
    for (name, args, question) in kinds {
        let path = waits(&place, name, args);
        write(&path, "a.txt", "solved by hand\n");
        write(&path, "own.txt", "own work\n");
        git(&path, &["add", "own.txt"]);
        let (mut ui, model) = start(&place, &[&path], cx);
        sees(&mut ui, "Abort");
        ui.click("Abort");
        sees(&mut ui, question);
        let labels: Vec<_> = ui.elements().iter().filter_map(|of| of.label().map(str::to_owned)).collect();
        let is_said = |label: &String| label.contains("keeps a copy") && label.ends_with(":\na.txt");
        assert!(labels.iter().any(is_said), "{question} {labels:#?}");
        ui.press("escape");
        assert!(!git(&path, &["status", "--short"]).is_empty(), "nothing was done");
        ui.click("Abort");
        sees(&mut ui, question);
        ui.press("enter");
        is_over(&mut ui, &model);
        assert_eq!(git(&path, &["log", "-1", "--format=%s", "main"]), "Ours", "{name}");
        assert_eq!(summary(&mut ui), "", "the message of what is over");
        // Git alone would have thrown this one away.
        assert_eq!(read(&path, "own.txt"), "own work\n", "{name}");
    }
}

#[gpui_kit::test]
fn the_message_of_the_merge_is_there_but_never_over_an_own_one(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = waits(&place, "a", &["merge", "-q", "other"]);
    let (mut ui, _) = start(&place, &[&path], cx);
    shows(&mut ui, "the message", |ui| summary(ui) == "Merge branch 'other'");
    ui.click(SUMMARY);
    ui.press("ctrl-a");
    ui.write("My own");
    git(&path, &["merge", "--abort"]);
    shows(&mut ui, "it ended", |ui| !ui.has("Merging other"));
    assert_eq!(summary(&mut ui), "My own");
    let run = std::process::Command::new("git").args(["merge", "other"]).current_dir(&path).output().unwrap();
    assert!(!run.status.success());
    sees(&mut ui, "Merging other");
    assert_eq!(summary(&mut ui), "My own");

    // Going on would take the one of Git, so it says so.
    stage(&path, "solved\n");
    shows(&mut ui, "it can go on", |ui| ui.find("Continue").disabled() != Some(true));
    ui.click("Continue");
    sees(&mut ui, "Use the message from Git?");
    ui.press("escape");
    assert_eq!(git(&path, &["log", "-1", "--format=%s"]), "Ours");
}

#[gpui_kit::test]
fn continue_and_commit_make_the_same_commit(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let mut made = Vec::new();
    for (name, button) in [("a", "Continue"), ("b", "Commit 2 staged")] {
        let path = waits(&place, name, &["merge", "-q", "other"]);
        let (mut ui, model) = start(&place, &[&path], cx);
        shows(&mut ui, "the message", |ui| summary(ui) == "Merge branch 'other'");
        stage(&path, "solved\n");
        shows(&mut ui, "it is ready", |ui| ui.has(button) && ui.find(button).disabled() != Some(true));
        ui.click(button);
        is_over(&mut ui, &model);
        shows(&mut ui, "the box is empty", |ui| summary(ui).is_empty());
        let subjects = ["log", "-1", "--format=%B%an%ae"];
        let parents = ["log", "--format=%s", "HEAD^1", "HEAD^2"];
        made.push((git(&path, &subjects), git(&path, &parents), git(&path, &["rev-parse", "HEAD^{tree}"])));
    }
    assert_eq!(made[0], made[1]);
}

/// Then nothing is staged, and what else is changed is no part of the merge.
#[gpui_kit::test]
fn a_merge_that_took_only_ours_can_be_committed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = waits(&place, "a", &["merge", "-q", "other"]);
    git(&path, &["rm", "-q", "-f", "new.txt"]);
    write(&path, "b.txt", "something else\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    sees(&mut ui, "Merging other");
    ui.click("Ours");
    shows(&mut ui, "it is ready", |ui| ui.has("Commit") && ui.find("Commit").disabled() != Some(true));
    ui.click("Commit");
    is_over(&mut ui, &model);
    assert_eq!(git(&path, &["log", "-1", "--format=%s"]), "Merge branch 'other'");
    assert_eq!(git(&path, &["diff", "--name-only", "HEAD^1", "HEAD"]), "");
    assert_eq!(git(&path, &["status", "--short"]), "?? b.txt");
}

#[gpui_kit::test]
fn an_empty_pick_offers_to_skip(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = waits(&place, "a", &["cherry-pick", "other"]);
    git(&path, &["rm", "-q", "-f", "new.txt"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    sees(&mut ui, "Continue");
    assert!(!ui.has("Skip"));
    ui.click("Ours");
    sees(&mut ui, "Skip");
    assert!(!ui.has("Continue"), "Git would refuse that");
    ui.click("Skip");
    is_over(&mut ui, &model);
    assert_eq!(git(&path, &["log", "-1", "--format=%s"]), "Ours");
    shows(&mut ui, "the box is empty", |ui| summary(ui).is_empty());
}

/// The banner goes by itself, and so does the message of Git.
#[gpui_kit::test]
fn the_window_of_another_program_ended_it(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = waits(&place, "a", &["merge", "-q", "other"]);
    let (mut ui, _) = start(&place, &[&path], cx);
    shows(&mut ui, "the message", |ui| summary(ui) == "Merge branch 'other'");
    git(&path, &["merge", "--abort"]);
    shows(&mut ui, "it is over", |ui| !ui.has("Merging other"));
    assert_eq!(summary(&mut ui), "");
    assert!(!ui.has("Abort"));
}
