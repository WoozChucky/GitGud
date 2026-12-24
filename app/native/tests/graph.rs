//! The graph in the middle: what is read for it, and what the user does there.

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use common::place::{commit, git, until, Place};
use gitgud_native::app::{AppModel, RepoState};
use gpui_kit::{Entity, TestAppContext};
use gud_ui_core::repo::Scope;

fn open(model: &Entity<AppModel>, path: &str, cx: &mut TestAppContext) -> Entity<RepoState> {
    model.update(cx, |model, cx| model.open(path, cx));
    until(cx, "the repository is read", |cx| {
        model.read_with(cx, |model, cx| {
            model.repo(path).is_some_and(|repo| {
                let repo = repo.read(cx);
                repo.data().graph.is_some() && repo.data().stashes.is_some() && !repo.is_reading_history()
            })
        })
    });
    model.read_with(cx, |model, _| model.repo(path).unwrap().clone())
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
    until(cx, "it is read again", |cx| {
        done.get() && repo.read_with(cx, |repo, _| !repo.is_reading_history())
    });
}

/// A line of commits, by `git fast-import`: quicker than one Git for each.
fn many_commits(path: &str, count: usize) {
    use std::io::Write as _;
    use std::process::{Command, Stdio};
    let mut git = Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = git.stdin.take().unwrap();
    for at in 0..count {
        let text = format!("Commit {at}");
        let time = 1_700_000_000 + at;
        writeln!(
            input,
            "commit refs/heads/main\ncommitter A <a@b> {time} +0000\ndata {}\n{text}",
            text.len()
        )
        .unwrap();
    }
    drop(input);
    assert!(git.wait().unwrap().success());
}

// ---- reading ----

#[gpui_kit::test]
fn the_history_is_only_read_again_when_it_has_changed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let path = place.repo("a");
    let repo = open(&model, &path, cx);
    let history =
        |cx: &mut TestAppContext| repo.read_with(cx, |repo, _| repo.data().history.clone().unwrap());
    let before = history(cx);
    let drawn = Rc::new(Cell::new(0));
    let of = drawn.clone();
    let _watching = cx.update(|cx| cx.observe(&repo, move |_, _| of.set(of.get() + 1)));
    refresh(&repo, cx);
    assert!(Arc::ptr_eq(&before, &history(cx)));
    assert_eq!(drawn.get(), 0, "and nothing is drawn");

    commit(&path, "a.txt", "two\n", "Second");
    refresh(&repo, cx);
    assert_eq!(history(cx).len(), 2);
    repo.update(cx, |repo, cx| repo.set_hidden(&["refs/heads/none"], true, cx));
    refresh(&repo, cx);
    assert_eq!(history(cx).len(), 2);
}

#[gpui_kit::test]
fn a_commit_far_down_can_be_selected_and_stays_so(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let path = place.empty_repo("a");
    many_commits(&path, 3000);
    let repo = open(&model, &path, cx);
    let old = git(&path, &["rev-parse", "main~2500"]);
    repo.update(cx, |repo, cx| {
        assert!(repo.commit(&old).is_none() && repo.has_commit(&old), "not one of the newest");
        assert!(repo.go_to_commit(&old, cx));
        assert_eq!(repo.commit(&old).unwrap().subject, "Commit 499");
        assert!(!repo.go_to_commit(&"0".repeat(40), cx));
    });
    // Something new, while the user looks at the old.
    git(&path, &["tag", "new"]);
    repo.update(cx, |repo, _| repo.set_reach(2600));
    refresh(&repo, cx);
    repo.read_with(cx, |repo, _| assert_eq!(repo.view().commit(), Some(old.as_str())));

    // Without it, it cannot be selected.
    git(&path, &["update-ref", "refs/heads/main", "main~2600"]);
    git(&path, &["tag", "-d", "new"]);
    refresh(&repo, cx);
    repo.read_with(cx, |repo, _| {
        assert_eq!(repo.view().commit(), None);
        assert!(repo.commit(&old).is_none());
    });
}
