//! Where HEAD and the branches have been.

mod common;

use common::place::{commit, git, until, wait, Place};
use common::whole::{shows, start};
use common::Ui;
use gitgud_native::app::AppModel;
use gitgud_native::reflog;
use gpui_kit::test::{ElementSnapshot, TestEventExt as _};
use gpui_kit::{Entity, MouseButton, TestAppContext};
use gud_store::ProfileDraft;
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

/// Git calls a program for each text it compares, which waits as long as there
/// is a file `hold`. Each call leaves a line behind.
fn slow_diffs(path: &str) {
    let script = "echo call >> .git/calls\nwhile [ -e .git/hold ]; do sleep 0.05; done\ncat \"$1\"\necho over >> .git/calls\n";
    common::place::write(path, ".git/slow.sh", script);
    common::place::write(path, ".git/info/attributes", "*.slow diff=slow\n");
    git(path, &["config", "diff.slow.textconv", "sh .git/slow.sh"]);
}

fn calls(path: &str, what: &str) -> usize {
    let calls = std::fs::read_to_string(format!("{path}/.git/calls")).unwrap_or_default();
    calls.lines().filter(|line| *line == what).count()
}

/// Whoever goes on with the arrows does not wait for each of them.
#[gpui_kit::test]
fn the_arrows_load_the_change_where_they_stop(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    slow_diffs(&path);
    for number in 1..=4 {
        commit(&path, &format!("{number}.slow"), &format!("text {number}\n"), &format!("Add {number}"));
    }
    let (mut ui, model) = start(&place, &[&path], cx);
    open(&mut ui, &model);
    shows(&mut ui, "it is there", |ui| has_entry(ui, "commit: Add 1"));
    for _ in 0..4 {
        ui.press("down");
    }
    shows(&mut ui, "the last one", |ui| change(ui).contains("text 1"));
    assert_eq!(calls(&path, "call"), 1);
    // From one end to the other.
    let chosen = |ui: &mut Ui| {
        let all = ui.elements();
        let chosen = all.iter().filter(|one| one.selected() == Some(true)).filter_map(|one| one.label());
        chosen.filter(|label| label.contains("HEAD@")).map(str::to_owned).collect::<Vec<_>>()
    };
    for (key, entry) in [("home", "HEAD@{0} commit: Add 4"), ("end", "HEAD@{4} commit (initial): First")] {
        ui.press(key);
        assert_eq!(chosen(&mut ui), [entry], "{key}");
    }
    // The mouse says at once what it wants.
    let at = entry(&mut ui, "commit: Add 3").bounds().center();
    ui.click_at(at);
    until(ui.cx, "it is asked for", |_| calls(&path, "call") == 2);
}

#[gpui_kit::test]
fn a_late_change_does_not_replace_another(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    slow_diffs(&path);
    commit(&path, "late.slow", "comes late\n", "Late");
    commit(&path, "fast.txt", "comes at once\n", "Fast");
    let (mut ui, model) = start(&place, &[&path], cx);
    open(&mut ui, &model);
    shows(&mut ui, "it is there", |ui| has_entry(ui, "commit: Late"));
    common::place::write(&path, ".git/hold", "");
    let press = |ui: &mut Ui, text: &str| {
        let at = entry(ui, text).bounds().center();
        ui.click_at(at);
    };
    press(&mut ui, "commit: Late");
    until(ui.cx, "it is asked for", |_| calls(&path, "call") == 1);
    press(&mut ui, "commit: Fast");
    shows(&mut ui, "the other", |ui| change(ui).contains("comes at once"));
    std::fs::remove_file(format!("{path}/.git/hold")).unwrap();
    until(ui.cx, "the first is over", |_| calls(&path, "over") == 1);
    wait(ui.cx, 200);
    assert!(change(&mut ui).contains("comes at once") && !change(&mut ui).contains("comes late"));
}

/// So many entries that they come after those of HEAD.
#[gpui_kit::test]
fn a_late_list_does_not_replace_another(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    git(&path, &["branch", "topic"]);
    let oid = git(&path, &["rev-parse", "HEAD"]);
    let line = format!("{oid} {oid} Test <test@example.com> 1767225600 +0000\tof the branch\n");
    common::place::write(&path, ".git/logs/refs/heads/topic", &line.repeat(100_000));
    let (mut ui, model) = start(&place, &[&path], cx);
    until(ui.cx, "the branches are read", |cx| {
        model.read_with(cx, |model, cx| {
            model.active().is_some_and(|repo| repo.read(cx).data().branches.is_some())
        })
    });
    open(&mut ui, &model);
    let choose = |ui: &mut Ui, key: &str| {
        ui.click("Which ref's reflog to show");
        ui.press("escape");
        ui.press(key);
    };
    let begin = std::time::Instant::now();
    choose(&mut ui, "end");
    shows(&mut ui, "the long one", |ui| has_entry(ui, "topic@{0} of the branch"));
    let takes = begin.elapsed();
    choose(&mut ui, "home");
    shows(&mut ui, "the short one", |ui| has_entry(ui, "HEAD@{0}"));
    // The long one is asked for, and before it comes the short one.
    choose(&mut ui, "end");
    choose(&mut ui, "home");
    wait(ui.cx, takes.as_millis() as u64 * 2);
    assert!(has_entry(&mut ui, "HEAD@{0}") && !has_entry(&mut ui, "topic@{0}"));
}

/// A branch is made, or something is taken back: that is the newest entry.
#[gpui_kit::test]
fn what_happens_meanwhile_is_added(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    commit(&path, "b.txt", "of the second\n", "Second");
    let (mut ui, model) = start(&place, &[&path], cx);
    open(&mut ui, &model);
    shows(&mut ui, "it is there", |ui| has_entry(ui, "HEAD@{0} commit: Second"));
    let at = entry(&mut ui, "commit: Second").bounds().center();
    ui.click_at(at);
    shows(&mut ui, "its change", |ui| change(ui).contains("of the second"));
    git(&path, &["reset", "-q", "--hard", "HEAD~1"]);
    let repo = model.read_with(ui.cx, |model, _| model.active().cloned().unwrap());
    ui.with(|_, cx| repo.update(cx, |repo, cx| drop(repo.refresh(Scope::All, cx))));
    shows(&mut ui, "the way back", |ui| has_entry(ui, "HEAD@{0} reset: moving to HEAD~1"));
    let chosen: Vec<_> = ui.elements().into_iter().filter(|one| one.selected() == Some(true)).collect();
    let chosen: Vec<_> =
        chosen.iter().filter_map(|one| one.label()).filter(|it| it.contains("HEAD@")).collect();
    assert!(matches!(chosen[..], [one] if one.contains("HEAD@{1} commit: Second")), "{chosen:?}");
    assert!(change(&mut ui).contains("of the second"), "it stays");
}

/// HEAD moves without going to another commit.
#[gpui_kit::test]
fn a_branch_at_the_same_commit_is_an_entry_too(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    git(&path, &["branch", "topic"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = model.read_with(ui.cx, |model, _| model.active().cloned().unwrap());
    until(ui.cx, "all is read", |cx| repo.read_with(cx, |repo, _| repo.data().branches.is_some()));
    open(&mut ui, &model);
    shows(&mut ui, "it is there", |ui| has_entry(ui, "HEAD@{0}"));
    git(&path, &["checkout", "-q", "topic"]);
    ui.with(|_, cx| repo.update(cx, |repo, cx| drop(repo.refresh(Scope::All, cx))));
    shows(&mut ui, "the new one", |ui| has_entry(ui, "HEAD@{0} checkout: moving from main to topic"));
}

/// The next profile has other repositories.
#[gpui_kit::test]
fn it_closes_with_its_profile(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    let (mut ui, model) = start(&place, &[&path], cx);
    open(&mut ui, &model);
    shows(&mut ui, "it is there", |ui| has_entry(ui, "HEAD@{0}"));
    let work = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    model.update(ui.cx, |model, cx| model.create_profile(work, cx).detach());
    shows(&mut ui, "it is closed", |ui| !has_entry(ui, "HEAD@{0}"));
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
