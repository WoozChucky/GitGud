//! A merge, revert, cherry-pick or rebase that waits for somebody: what is said
//! about it, how it goes on, and what to ask before it ends.

use gud_git::ops::ending::{How, Losses, Why, Work};
use gud_git::ops::BroughtBack;
use gud_git::{Stopped, StoppedKind};

use crate::composer::Files;
use crate::drafts::{split_message, CommitDraft};
use crate::{t, Label, Question};

/// So many files and commits are named in a question. More would push its
/// buttons out of the window.
const NAMED: usize = 8;

fn short(oid: Option<&str>) -> &str {
    let oid = oid.unwrap_or_default();
    oid.get(..7).unwrap_or(oid)
}

pub fn title(stopped: &Stopped) -> Label {
    let oid = stopped.oid.as_deref();
    let theirs = stopped.theirs.branch.as_deref();
    match (stopped.kind, oid) {
        (StoppedKind::Rebase, _) => t("tabs.branches.rebasing").with("branch", theirs.unwrap_or_default()),
        (StoppedKind::Merge, _) => t("merge.stopped.merging").with("name", theirs.unwrap_or(short(oid))),
        (StoppedKind::CherryPick, Some(_)) => t("tabs.changes.cherryPicking").with("oid", short(oid)),
        (StoppedKind::CherryPick, None) => t("merge.stopped.pickingMore"),
        (StoppedKind::Revert, Some(_)) => t("merge.stopped.reverting").with("oid", short(oid)),
        (StoppedKind::Revert, None) => t("merge.stopped.revertingMore"),
    }
}

/// How it goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// So many files are still in conflict.
    Solve(usize),
    Continue,
    /// Nothing is left of the commit that is reverted or applied. Git makes no
    /// commit of that, and waits until it is left out.
    Skip,
}

pub fn next(stopped: &Stopped, files: &Files) -> Next {
    let is_one = matches!(stopped.kind, StoppedKind::CherryPick | StoppedKind::Revert);
    match files.conflicted {
        0 if is_one && stopped.oid.is_some() && files.staged == 0 => Next::Skip,
        0 => Next::Continue,
        conflicted => Next::Solve(conflicted),
    }
}

pub fn hint(stopped: &Stopped, next: Next) -> Label {
    match next {
        Next::Solve(files) => t("tabs.changes.conflictsLeft").with("n", files),
        Next::Skip => t("merge.stopped.empty"),
        Next::Continue if stopped.oid.is_none() && stopped.kind != StoppedKind::Rebase => {
            t("merge.stopped.more")
        }
        Next::Continue => t("tabs.changes.readyToContinue"),
    }
}

/// The message for the box: what Git has prepared. A rebase has its own way to
/// ask for messages.
pub fn message(stopped: &Stopped) -> Option<&str> {
    let is_wanted = stopped.kind != StoppedKind::Rebase && stopped.oid.is_some();
    is_wanted.then_some(&*stopped.message).filter(|message| !message.trim().is_empty())
}

/// Going on commits with the message that Git has prepared. The one in the box
/// can be another one, which somebody has typed for this or for something else.
pub fn before_continue(stopped: &Stopped, draft: &CommitDraft) -> Option<Question> {
    let prepared = split_message(message(stopped)?).join();
    let typed = draft.message();
    if typed.is_empty() || typed == prepared {
        return None;
    }
    let title = prepared.lines().next().unwrap_or_default();
    let hint = t("merge.stopped.otherMessageHint").with("message", title);
    Some(Question::new(t("merge.stopped.otherMessage"), hint).yes(t("common.continue")))
}

/// What to ask before it ends, and below that what goes with it.
pub fn before_end(kind: StoppedKind, how: How, losses: &Losses) -> (Question, Vec<Label>) {
    let question = match (how, kind) {
        (How::Skip, _) => Question::new(t("merge.stopped.skipAsk"), t("merge.stopped.skipHint"))
            .yes(t("merge.stopped.skip")),
        (How::Abort, kind) => {
            let title = match kind {
                StoppedKind::Merge => t("merge.stopped.abortMerge"),
                StoppedKind::Revert => t("merge.stopped.abortRevert"),
                StoppedKind::CherryPick => t("merge.stopped.abortPick"),
                StoppedKind::Rebase => t("merge.stopped.abortRebase"),
            };
            Question::new(title, t("merge.stopped.abortHint")).danger(t("common.abort"))
        }
    };
    let is_kept = |path: &str| !losses.not_kept.iter().any(|not| not.path == path);
    let files = |is_ignored: bool| {
        let files = losses.files.iter().filter(move |file| (file.work == Work::InTheWay) == is_ignored);
        files.map(|file| file.path.clone()).filter(|path| is_kept(path))
    };
    let commits = losses.commits.iter().map(|commit| {
        format!("{} {}", short(commit.oid.as_deref()), commit.subject.as_deref().unwrap_or_default())
    });
    let without =
        |why: Why| list(losses.not_kept.iter().filter(move |not| not.why == why).map(|not| not.path.clone()));
    let said = [
        list(commits.chain(files(false))).map(|files| t("merge.stopped.kept").with("files", files)),
        list(files(true)).map(|files| t("merge.stopped.ignored").with("files", files)),
        without(Why::TooLarge).map(|files| t("merge.stopped.tooLarge").with("files", files)),
        without(Why::Repository).map(|files| t("merge.stopped.repository").with("files", files)),
        without(Why::Name).map(|files| t("merge.stopped.name").with("files", files)),
    ];
    (question, said.into_iter().flatten().collect())
}

/// Where a copy is after it was brought back.
pub fn brought_back(back: &BroughtBack) -> Vec<Label> {
    let mut said = vec![t("notices.broughtBack").with("folder", &back.folder)];
    said.extend(back.branch.as_ref().map(|branch| t("notices.broughtBackBranch").with("branch", branch)));
    let renamed = list(back.renamed.iter().map(|one| format!("{} → {}", one.path, one.to)));
    said.extend(renamed.map(|files| t("notices.broughtBackRenamed").with("files", files)));
    said
}

fn list(names: impl Iterator<Item = String>) -> Option<String> {
    let mut names: Vec<String> = names.collect();
    let more = names.len().saturating_sub(NAMED);
    if more > 1 {
        names.truncate(NAMED);
        names.push(format!("… (+{more})"));
    }
    (!names.is_empty()).then(|| names.join("\n"))
}
