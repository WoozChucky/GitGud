//! Cherry-pick operations (Phase 3 part 4).
//!
//! A cherry-pick that stops on a conflict behaves like the rebase stop:
//! `.git/CHERRY_PICK_HEAD` records the picked commit and unmerged index
//! entries appear. The part 3 conflict resolver is operation-agnostic, so
//! it serves cherry-pick with zero changes — resolve, then
//! `cherry_pick_continue`.
//!
//! Probe-verified difference from rebase: **`cherry-pick --continue` does
//! NOT open an editor** (the commit reuses the preserved message), so the
//! editor hub is deliberately not wired here.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::executor::{GitError, GitExecutor, GitRun};

/// Cherry-pick in-progress state, read from the git dir (resolved via
/// `git rev-parse --absolute-git-dir`, so linked worktrees work — the
/// `rebase_status` pattern).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CherryPickStatus {
    pub in_progress: bool,
    /// oid recorded in `.git/CHERRY_PICK_HEAD` while a pick is stopped.
    pub picked_oid: Option<String>,
}

/// `git cherry-pick <sha>...`. A conflict stop exits non-zero and stays in
/// progress — that's a state the UI shows, not an error; the caller
/// inspects [`cherry_pick_status`]. Merge commits need `-m N` (out of
/// scope; git's own error surfaces).
pub async fn cherry_pick(exec: &GitExecutor, repo: &Path, commits: &[&str]) -> Result<GitRun, GitError> {
    let mut args: Vec<&str> = vec!["cherry-pick"];
    args.extend(commits.iter().copied());
    exec.run(repo, &args).await
}

/// Continue after resolving a conflict (stage the resolution first). No
/// editor is launched (probe-verified). A further conflict stop exits
/// non-zero and stays in progress.
pub async fn cherry_pick_continue(exec: &GitExecutor, repo: &Path) -> Result<GitRun, GitError> {
    exec.run(repo, &["cherry-pick", "--continue"]).await
}

/// Abort: restores the pre-pick state and clears cherry-pick state.
pub async fn cherry_pick_abort(exec: &GitExecutor, repo: &Path) -> Result<GitRun, GitError> {
    exec.run(repo, &["cherry-pick", "--abort"]).await
}

/// Cherry-pick state from `.git/CHERRY_PICK_HEAD`.
pub async fn cherry_pick_status(exec: &GitExecutor, repo: &Path) -> Result<CherryPickStatus, GitError> {
    let run = exec.run_ok(repo, &["rev-parse", "--absolute-git-dir"]).await?;
    let git_dir = PathBuf::from(run.stdout.trim());
    let head = git_dir.join("CHERRY_PICK_HEAD");
    if let Ok(content) = std::fs::read_to_string(&head) {
        let oid = content.trim().to_string();
        if !oid.is_empty() {
            return Ok(CherryPickStatus { in_progress: true, picked_oid: Some(oid) });
        }
    }
    Ok(CherryPickStatus { in_progress: false, picked_oid: None })
}
