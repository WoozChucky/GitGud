//! The box in which a commit is written.

use gud_git::{StatusReport, Stopped, StoppedKind};
use gud_store::ConfirmSettings;

use crate::changes::Split;
use crate::drafts::CommitDraft;
use crate::{t, Label, Question};

/// Longer first lines are cut off in many places.
pub const SUMMARY_LENGTH: usize = 72;

/// How many files there are to commit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Files {
    pub staged: usize,
    pub unstaged: usize,
    /// Not in the other two.
    pub conflicted: usize,
    /// The merge, cherry-pick or revert that waits for the commit.
    pub ends: Option<StoppedKind>,
}

impl From<&Split> for Files {
    fn from(split: &Split) -> Self {
        let Split { unstaged, staged, conflicted, .. } = split;
        Files { staged: staged.len(), unstaged: unstaged.len(), conflicted: conflicted.len(), ends: None }
    }
}

impl Files {
    pub fn new(split: &Split, stopped: Option<&Stopped>) -> Self {
        // A rebase goes on with commits of its own, and between two others nothing
        // waits for one.
        let waits = stopped.filter(|stopped| stopped.kind != StoppedKind::Rebase && stopped.oid.is_some());
        Files { ends: waits.map(|stopped| stopped.kind), ..Files::from(split) }
    }
}

/// Nothing is staged, so the commit takes everything. Amending may change only
/// the message, and what is solved can be all as ours had it: other changes are no
/// part of a merge, cherry-pick or revert.
pub fn stage_first(draft: &CommitDraft, files: &Files) -> bool {
    files.staged == 0 && files.unstaged > 0 && !draft.amend && files.ends.is_none()
}

/// Why the button waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    Committing,
    /// Git makes no commit while files are in conflict.
    Conflicts(usize),
    /// Nor does it amend one while it waits for another one.
    Amends,
    NoMessage,
    Nothing,
}

impl Blocked {
    /// What to tell. The others are plain to see.
    pub fn reason(&self) -> Option<Label> {
        match self {
            Blocked::Conflicts(files) => Some(t("tabs.changes.conflictsLeft").with("n", files)),
            Blocked::Amends => Some(t("conflicts.noAmend")),
            Blocked::Committing | Blocked::NoMessage | Blocked::Nothing => None,
        }
    }
}

pub fn ready(draft: &CommitDraft, files: &Files, committing: bool) -> Result<(), Blocked> {
    if committing {
        Err(Blocked::Committing)
    } else if files.conflicted > 0 {
        Err(Blocked::Conflicts(files.conflicted))
    } else if draft.amend && files.ends.is_some() {
        Err(Blocked::Amends)
    } else if draft.summary.trim().is_empty() {
        Err(Blocked::NoMessage)
    } else if scope(draft, files).is_none() && files.ends != Some(StoppedKind::Merge) {
        Err(Blocked::Nothing)
    } else {
        Ok(())
    }
}

/// What the button says.
pub fn label(draft: &CommitDraft, files: &Files) -> Label {
    match files.ends {
        Some(StoppedKind::Merge) => return t("conflicts.commitMerge"),
        Some(StoppedKind::CherryPick) => return t("conflicts.commitPick"),
        Some(StoppedKind::Revert) => return t("conflicts.commitRevert"),
        Some(StoppedKind::Rebase) | None => {}
    }
    if draft.amend {
        t("tabs.changes.commitAmend")
    } else if stage_first(draft, files) {
        t("tabs.changes.stageAndCommit").with("n", files.unstaged)
    } else if files.staged > 0 {
        t("tabs.changes.commitFiles").with("n", files.staged)
    } else {
        t("tabs.changes.commit")
    }
}

/// What a message written by the AI describes: the files that the button would
/// commit, as `Core::ai_generate_commit_message` calls them.
pub fn scope(draft: &CommitDraft, files: &Files) -> Option<&'static str> {
    if draft.amend {
        Some("amend")
    } else if files.staged > 0 {
        Some("staged")
    } else if stage_first(draft, files) {
        Some("all")
    } else {
        None
    }
}

/// The length beside the first line, and whether it is too long. The web
/// interface counts in units of UTF-16, and so does this.
pub fn length(summary: &str) -> Option<(usize, bool)> {
    let length = summary.encode_utf16().count();
    (length > 0).then_some((length, length > SUMMARY_LENGTH))
}

/// What to ask before the commit, one after the other. Ask before anything is
/// staged, so that a no leaves everything as it was.
pub fn questions(
    draft: &CommitDraft,
    status: Option<&StatusReport>,
    confirm: Option<&ConfirmSettings>,
) -> Vec<Question> {
    let Some(confirm) = confirm else { return Vec::new() };
    let mut questions = Vec::new();
    if draft.amend && confirm.amend {
        questions.push(Question::new(t("modal.confirmAmend"), t("toasts.confirmAmend")));
    }
    match status.map(|status| status.branch.as_deref()) {
        Some(None) if confirm.detached_head_commit => {
            questions.push(Question::new(t("modal.confirmDetached"), t("toasts.confirmDetached")));
        }
        Some(Some(branch @ ("main" | "master"))) if confirm.default_branch_commit => {
            let message = t("toasts.confirmDefaultBranch").with("branch", branch);
            questions.push(Question::new(t("modal.confirmDefaultBranch"), message));
        }
        _ => {}
    }
    questions
}
