//! What waits for somebody: the head and the buttons of a merge, revert, cherry-pick
//! or rebase, the message for its commit, and what is asked before it ends.

mod common;

use common::place::{commit, git, until, write, Place};
use common::whole::{choose, shows, start};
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
fn what_has_stopped_is_named_and_can_be_committed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let merged = waits(&place, "merged", &["merge", "-q", "other"]);
    let reverted = waits(&place, "reverted", &["revert", "--no-edit", "main~1"]);
    let picked = waits(&place, "picked", &["cherry-pick", "other"]);
    let short = |path: &str, of: &str| git(path, &["rev-parse", "--short=7", of]);
    let banners = [
        (&merged, "Merging other into main".to_owned(), "merge"),
        (&reverted, format!("Reverting {} on main", short(&reverted, "main~1")), "revert"),
        (&picked, format!("Cherry-picking {} onto main", short(&picked, "other")), "cherry-pick"),
    ];
    for (path, banner, kind) in banners {
        let commit = format!("Commit {kind}");
        let (mut ui, _) = start(&place, &[path], cx);
        sees(&mut ui, &banner);
        assert_eq!(ui.find(&commit).disabled(), Some(true), "one file is in conflict");
        assert!(ui.has(&format!("Abort {kind}")));
        stage(path, "solved\n");
        shows(&mut ui, "it can be committed", |ui| ui.find(&commit).disabled() != Some(true));
        assert!(!ui.has("Continue"), "that would be another way to do the same");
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
    sees(&mut ui, "Abort merge");
    ui.click("Abort merge");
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
        let abort = question.replace("the ", "").replace('?', "");
        sees(&mut ui, &abort);
        ui.click(&abort);
        sees(&mut ui, question);
        let labels: Vec<_> = ui.elements().iter().filter_map(|of| of.label().map(str::to_owned)).collect();
        let is_said = |label: &String| label.contains("keeps a copy") && label.ends_with(":\na.txt");
        assert!(labels.iter().any(is_said), "{question} {labels:#?}");
        ui.press("escape");
        assert!(!git(&path, &["status", "--short"]).is_empty(), "nothing was done");
        ui.click(&abort);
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
    shows(&mut ui, "it ended", |ui| !ui.has("Merging other into main"));
    assert_eq!(summary(&mut ui), "My own");
    let run = std::process::Command::new("git").args(["merge", "other"]).current_dir(&path).output().unwrap();
    assert!(!run.status.success());
    sees(&mut ui, "Merging other into main");
    assert_eq!(summary(&mut ui), "My own");

    // The box is what counts: nothing else makes the commit.
    stage(&path, "solved\n");
    shows(&mut ui, "it is ready", |ui| ui.find("Commit merge").disabled() != Some(true));
    ui.click("Commit merge");
    shows(&mut ui, "it is over", |ui| !ui.has("Merging other into main"));
    assert_eq!(git(&path, &["log", "-1", "--format=%s%p"]).split(' ').count(), 3, "with both parents");
    assert!(git(&path, &["log", "-1", "--format=%s"]).starts_with("My own"));
}

/// Git alone would have made the same commits.
#[gpui_kit::test]
fn the_commit_is_that_of_git(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let kinds: [(&str, &[&str]); 3] = [
        ("merge", &["merge", "-q", "other"]),
        ("revert", &["revert", "--no-edit", "main~1"]),
        ("cherry-pick", &["cherry-pick", "other"]),
    ];
    for (kind, args) in kinds {
        let [path, by_git] = ["", " by git"].map(|which| waits(&place, &format!("{kind}{which}"), args));
        stage(&by_git, "solved\n");
        git(&by_git, &["-c", "core.editor=true", kind, "--continue"]);
        let (mut ui, model) = start(&place, &[&path], cx);
        shows(&mut ui, "the message", |ui| !summary(ui).is_empty());
        stage(&path, "solved\n");
        let button = format!("Commit {kind}");
        shows(&mut ui, "it is ready", |ui| ui.has(&button) && ui.find(&button).disabled() != Some(true));
        ui.click(&button);
        is_over(&mut ui, &model);
        shows(&mut ui, "the box is empty", |ui| summary(ui).is_empty());
        let made = [&path, &by_git].map(|path| {
            // The names of the commits differ: they were not made at the same time.
            let log = git(path, &["log", "-1", "--format=%B%an%ae"]);
            let log: String = log.split(' ').filter(|word| word.len() < 40).collect();
            let all = ["log", "--format=%s", "HEAD"];
            (log, git(path, &all), git(path, &["rev-parse", "HEAD^{tree}"]))
        });
        assert_eq!(made[0], made[1], "{kind}");
    }
}

/// Then nothing is staged, and what else is changed is no part of the merge.
#[gpui_kit::test]
fn a_merge_that_took_only_ours_can_be_committed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = waits(&place, "a", &["merge", "-q", "other"]);
    git(&path, &["rm", "-q", "-f", "new.txt"]);
    write(&path, "b.txt", "something else\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    sees(&mut ui, "Merging other into main");
    choose(&mut ui, "Both changed: a.txt", "Ours: main");
    shows(&mut ui, "it is ready", |ui| ui.find("Commit merge").disabled() != Some(true));
    ui.click("Commit merge");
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
    sees(&mut ui, "Commit cherry-pick");
    assert!(!ui.has("Skip"));
    choose(&mut ui, "Both changed: a.txt", "Ours: main");
    sees(&mut ui, "Skip");
    assert!(!ui.has("Continue") && !ui.has("Commit cherry-pick"), "Git would refuse that");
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
    shows(&mut ui, "it is over", |ui| !ui.has("Merging other into main"));
    assert_eq!(summary(&mut ui), "");
    assert!(!ui.has("Abort merge"));
}
