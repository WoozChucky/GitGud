use gud_git::{StatusReport, StoppedKind};
use gud_i18n::Texts;
use gud_store::ConfirmSettings;
use gud_ui_core::changes::split;
use gud_ui_core::composer::*;
use gud_ui_core::drafts::CommitDraft;

use crate::{conflicted, modified, status, untracked};

fn draft(summary: &str, amend: bool) -> CommitDraft {
    CommitDraft { summary: summary.into(), amend, ..CommitDraft::default() }
}

fn files(staged: usize, unstaged: usize, conflicted: usize) -> Files {
    Files { staged, unstaged, conflicted, ends: None }
}

#[test]
fn the_button_says_what_it_will_do() {
    let texts = Texts::new("en");
    let says = |amend, files: Files| label(&draft("x", amend), &files).text(&texts);
    assert_eq!(says(false, files(0, 0, 0)), "Commit");
    assert_eq!(says(false, files(2, 3, 0)), "Commit 2 staged");
    assert_eq!(says(false, files(0, 3, 0)), "Stage all and commit (3)");
    assert_eq!(says(true, files(0, 3, 0)), "Amend commit");
    assert_eq!(says(true, files(2, 3, 0)), "Amend commit");
}

#[test]
fn everything_is_staged_first_when_nothing_is() {
    assert!(stage_first(&draft("x", false), &files(0, 2, 0)));
    assert!(!stage_first(&draft("x", false), &files(1, 2, 0)));
    assert!(!stage_first(&draft("x", false), &files(0, 0, 0)));
    assert!(!stage_first(&draft("x", true), &files(0, 2, 0)));
}

#[test]
fn it_is_ready_with_a_message_and_something_to_commit() {
    let ready = |draft: &CommitDraft, files, committing| ready(draft, &files, committing);
    assert_eq!(ready(&draft("x", false), files(1, 0, 0), false), Ok(()));
    assert_eq!(ready(&draft("x", false), files(0, 1, 0), false), Ok(()));
    assert_eq!(ready(&draft("x", true), files(0, 0, 0), false), Ok(()));
    assert_eq!(ready(&draft(" \n", false), files(1, 0, 0), false), Err(Blocked::NoMessage));
    assert_eq!(ready(&draft("x", false), files(0, 0, 0), false), Err(Blocked::Nothing));
    assert_eq!(ready(&draft("x", false), files(1, 0, 0), true), Err(Blocked::Committing));
}

/// Git waits for the commit of a cherry-pick or revert too, but not for an empty one.
#[test]
fn the_button_ends_what_waits() {
    let texts = Texts::new("en");
    for (kind, says) in [
        (StoppedKind::Merge, "Commit merge"),
        (StoppedKind::CherryPick, "Commit cherry-pick"),
        (StoppedKind::Revert, "Commit revert"),
    ] {
        let files = |staged, unstaged| Files { ends: Some(kind), ..files(staged, unstaged, 0) };
        assert_eq!(label(&draft("x", false), &files(2, 3)).text(&texts), says);
        assert_eq!(ready(&draft("x", false), &files(2, 3), false), Ok(()));
        assert_eq!(ready(&draft("x", true), &files(2, 3), false), Err(Blocked::Amends));
        let is_empty = ready(&draft("x", false), &files(0, 3), false).is_err();
        assert_eq!(is_empty, kind != StoppedKind::Merge, "{says}");
    }
}

/// A merge that took everything from ours has nothing staged and is a commit all
/// the same. What else is changed must not get into it unseen.
#[test]
fn a_merge_is_committed_without_other_changes() {
    let texts = Texts::new("en");
    let merge = |staged, unstaged, conflicted| Files {
        ends: Some(StoppedKind::Merge),
        ..files(staged, unstaged, conflicted)
    };
    for files in [merge(0, 0, 0), merge(0, 3, 0)] {
        assert_eq!(ready(&draft("x", false), &files, false), Ok(()));
        assert!(!stage_first(&draft("x", false), &files));
        assert_eq!(label(&draft("x", false), &files).text(&texts), "Commit merge");
        assert_eq!(scope(&draft("x", false), &files), None);
    }
    assert_eq!(ready(&draft("x", false), &merge(0, 0, 1), false), Err(Blocked::Conflicts(1)));
    assert_eq!(ready(&draft("", false), &merge(0, 0, 0), false), Err(Blocked::NoMessage));
}

/// Git refuses to commit while a file is in conflict, so the button does not
/// count such files and says why it waits.
#[test]
fn conflicts_come_first() {
    let report = status(vec![conflicted("a"), modified("b", "M."), untracked("c")]);
    let files = Files::from(&split(&report));
    assert_eq!((files.staged, files.unstaged, files.conflicted), (1, 1, 1));
    let reason = ready(&draft("x", false), &files, false).unwrap_err();
    assert_eq!(reason, Blocked::Conflicts(1));
    assert_eq!(reason.reason().unwrap().text(&Texts::new("en")), "Conflicted files left: 1");
    assert!(ready(&draft("x", true), &files, false).is_err());
}

#[test]
fn the_ai_describes_what_would_be_committed() {
    assert_eq!(scope(&draft("", true), &files(1, 1, 0)), Some("amend"));
    assert_eq!(scope(&draft("", false), &files(1, 1, 0)), Some("staged"));
    assert_eq!(scope(&draft("", false), &files(0, 1, 0)), Some("all"));
    assert_eq!(scope(&draft("", false), &files(0, 0, 1)), None);
}

#[test]
fn the_length_is_counted_as_on_the_web() {
    assert_eq!(length(""), None);
    assert_eq!(length(&"a".repeat(72)), Some((72, false)));
    assert_eq!(length(&"é".repeat(73)), Some((73, true)));
    assert_eq!(length("🎉"), Some((2, false)));
}

#[test]
fn only_what_is_switched_on_is_asked_and_only_where_it_matters() {
    let texts = Texts::new("en");
    let on = ConfirmSettings { default_branch_commit: true, ..ConfirmSettings::default() };
    let off = ConfirmSettings { amend: false, detached_head_commit: false, ..ConfirmSettings::default() };
    let ask = |amend, branch: Option<&str>, confirm: &ConfirmSettings| {
        let report = StatusReport { branch: branch.map(str::to_owned), ..status(vec![]) };
        questions(&draft("x", amend), Some(&report), Some(confirm))
            .iter()
            .map(|q| q.title.text(&texts))
            .collect::<Vec<_>>()
    };
    assert_eq!(ask(true, None, &on), ["Amend commit", "Detached HEAD"]);
    assert_eq!(ask(true, Some("main"), &on), ["Amend commit", "Default branch"]);
    assert_eq!(ask(false, Some("master"), &on), ["Default branch"]);
    assert!(ask(false, Some("mainline"), &on).is_empty());
    assert!(ask(true, None, &off).is_empty());
    assert!(ask(false, Some("main"), &ConfirmSettings::default()).is_empty());
    // Nothing is known yet.
    assert!(questions(&draft("x", true), None, None).is_empty());
    assert!(questions(&draft("x", false), None, Some(&on)).is_empty());
    // The usual OK, which is not red.
    let detached = StatusReport { branch: None, ..status(vec![]) };
    let questions = questions(&draft("x", true), Some(&detached), Some(&on));
    assert!(questions.iter().all(|question| question.yes.is_none() && !question.danger));
}
