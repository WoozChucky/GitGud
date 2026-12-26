//! A merge, revert, cherry-pick or rebase that waits for somebody: what is said
//! about it, how it goes on, and what to ask before it ends.

use gud_git::ops::ending::{How, Losses, Why, Work};
use gud_git::ops::{BroughtBack, Marked, Named, Reason};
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

/// What a side is called: its branch, or else the commit.
fn name(side: &Named) -> Option<&str> {
    side.branch.as_deref().or(side.oid.as_deref().map(|oid| short(Some(oid)))).filter(|name| !name.is_empty())
}

/// What is going on, with the names of its branches as `name` and `into`.
pub fn title(stopped: &Stopped) -> Label {
    let oid = stopped.oid.as_deref();
    let theirs = name(&stopped.theirs);
    let what = match (stopped.kind, oid) {
        (StoppedKind::Merge | StoppedKind::Rebase, _) => theirs.unwrap_or(short(oid)),
        (StoppedKind::CherryPick | StoppedKind::Revert, _) => short(oid),
    };
    let both = |label: Label, into: &str| label.with("name", what).with("into", into);
    match (stopped.kind, oid, name(&stopped.ours)) {
        (StoppedKind::CherryPick, None, _) => t("merge.stopped.pickingMore"),
        (StoppedKind::Revert, None, _) => t("merge.stopped.revertingMore"),
        (StoppedKind::Merge, _, Some(into)) => both(t("conflicts.merging"), into),
        (StoppedKind::Rebase, _, Some(into)) => both(t("conflicts.rebasing"), into),
        (StoppedKind::CherryPick, _, Some(into)) => both(t("conflicts.picking"), into),
        (StoppedKind::Revert, _, Some(into)) => both(t("conflicts.reverting"), into),
        (StoppedKind::Rebase, _, None) => t("tabs.branches.rebasing").with("branch", what),
        (StoppedKind::Merge, _, None) => t("merge.stopped.merging").with("name", what),
        (StoppedKind::CherryPick, _, None) => t("tabs.changes.cherryPicking").with("oid", what),
        (StoppedKind::Revert, _, None) => t("merge.stopped.reverting").with("oid", what),
    }
}

/// What to call ours and theirs where one of them is chosen. In a rebase they are
/// the other way round, which only the names tell.
pub fn sides(stopped: Option<&Stopped>) -> [Label; 2] {
    let plain = [t("tabs.changes.ours"), t("tabs.changes.theirs")];
    let Some(stopped) = stopped else { return plain };
    let [ours, theirs] = plain;
    let theirs = match (stopped.kind, name(&stopped.theirs)) {
        // It brings back what was there before that commit.
        (StoppedKind::Revert, _) => match stopped.oid.as_deref() {
            Some(oid) => t("conflicts.theirsBefore").with("name", short(Some(oid))),
            None => theirs,
        },
        (_, Some(name)) => t("conflicts.theirs").with("name", name),
        (_, None) => theirs,
    };
    [name(&stopped.ours).map_or(ours, |name| t("conflicts.ours").with("name", name)), theirs]
}

/// Which of the buttons below the commit box is the main one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Main {
    /// Makes the commit that a merge, cherry-pick or revert waits for, or any other
    /// one when nothing waits.
    Commit,
    /// Goes on. A commit can be made before all the same.
    Continue,
    /// Leaves the commit out, as nothing is left of it.
    Skip,
}

pub fn main(stopped: Option<&Stopped>, files: &Files) -> Main {
    match stopped {
        Some(stopped) if next(stopped, files) == Next::Skip => Main::Skip,
        Some(_) if files.ends.is_none() => Main::Continue,
        _ => Main::Commit,
    }
}

/// What the button says that takes everything back.
pub fn abort(kind: StoppedKind) -> Label {
    match kind {
        StoppedKind::Merge => t("conflicts.abortMerge"),
        StoppedKind::CherryPick => t("conflicts.abortPick"),
        StoppedKind::Revert => t("conflicts.abortRevert"),
        StoppedKind::Rebase => t("conflicts.abortRebase"),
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

/// What to ask when no copy can be made of a solved file that goes back into conflict.
pub fn before_undo(path: &str) -> Question {
    let hint = t("conflicts.undoHint").with("path", path);
    Question::new(t("conflicts.undoAsk"), hint).danger(t("conflicts.undo"))
}

/// What marking all files as solved has done. The files of `unsaved` and `unseen`
/// were not even tried: with work that is in no file, and with suggestions of the
/// AI that nobody has looked at.
pub fn marked(marked: &Marked, unsaved: &[String], unseen: &[String]) -> Vec<Label> {
    let left = |reason: Reason| {
        list(marked.left.iter().filter(move |(_, why)| *why == reason).map(|(path, _)| path.clone()))
    };
    let done = marked.done.len();
    let said = [
        (done > 0).then(|| t("conflicts.marked").with("n", done)),
        left(Reason::HasMarkers).map(|files| t("conflicts.leftMarkers").with("files", files)),
        left(Reason::Choose).map(|files| t("conflicts.leftChoose").with("files", files)),
        list(unsaved.iter().cloned()).map(|files| t("conflicts.leftUnsaved").with("files", files)),
        list(unseen.iter().cloned()).map(|files| t("conflicts.leftUnseen").with("files", files)),
        left(Reason::Unreadable).map(|files| t("conflicts.leftUnreadable").with("files", files)),
        left(Reason::OtherConflict).map(|files| t("conflicts.leftOther").with("files", files)),
    ];
    said.into_iter().flatten().collect()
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
