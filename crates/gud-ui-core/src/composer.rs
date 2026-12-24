//! The box in which a commit is written.

use gud_git::StatusReport;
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
}

impl From<&Split> for Files {
    fn from(split: &Split) -> Self {
        let without = |files: usize| files.saturating_sub(split.conflicted);
        Files {
            staged: without(split.staged.len()),
            unstaged: without(split.unstaged.len()),
            conflicted: split.conflicted,
        }
    }
}

/// Nothing is staged, so the commit takes everything. Amending may change only
/// the message.
pub fn stage_first(draft: &CommitDraft, files: &Files) -> bool {
    files.staged == 0 && files.unstaged > 0 && !draft.amend
}

/// Why the button waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    Committing,
    /// Git makes no commit while files are in conflict.
    Conflicts(usize),
    NoMessage,
    Nothing,
}

impl Blocked {
    /// What to tell. The others are plain to see.
    pub fn reason(&self) -> Option<Label> {
        match self {
            Blocked::Conflicts(files) => Some(t("tabs.changes.conflictsLeft").with("n", files)),
            Blocked::Committing | Blocked::NoMessage | Blocked::Nothing => None,
        }
    }
}

pub fn ready(draft: &CommitDraft, files: &Files, committing: bool) -> Result<(), Blocked> {
    if committing {
        Err(Blocked::Committing)
    } else if files.conflicted > 0 {
        Err(Blocked::Conflicts(files.conflicted))
    } else if draft.summary.trim().is_empty() {
        Err(Blocked::NoMessage)
    } else if scope(draft, files).is_none() {
        Err(Blocked::Nothing)
    } else {
        Ok(())
    }
}

/// What the button says.
pub fn label(draft: &CommitDraft, files: &Files) -> Label {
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
    } else if files.unstaged > 0 {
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
