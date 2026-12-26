//! History-mutating ops behind the commit context menu: the
//! three reset modes, revert and merge.
//!
//! All wrap single git invocations; a conflict stop from `revert` or
//! `merge` exits non-zero and stays in progress like the cherry-pick stop,
//! so the part 3 conflict resolver (operation-agnostic) serves them
//! unchanged.

use std::path::Path;

use crate::executor::{GitError, GitExecutor, GitRun};

/// `git reset --<mode> <oid>` with mode restricted to git's three reset
/// modes (soft/mixed/hard). Anything else is a caller bug, not git's
/// problem: reject before spawning.
pub async fn reset_to(exec: &GitExecutor, repo: &Path, oid: &str, mode: &str) -> Result<GitRun, GitError> {
    let flag = match mode {
        "soft" => "--soft",
        "mixed" => "--mixed",
        "hard" => "--hard",
        other => return Err(GitError::InvalidArg(format!("unknown reset mode: {other}"))),
    };
    exec.run_ok(repo, &["reset", flag, oid]).await
}

/// `git merge <oid>` into the checked-out branch (the commit-menu "Merge
/// into current branch"). Fast-forward where possible, like plain git;
/// a conflict stop stays in progress (MERGE_HEAD) for the resolver.
/// `ff_only` restricts the merge to fast-forwards (the branch-drag menu's
/// "Fast-forward X to Y"): a non-ff merge then fails with git's own
/// "Not possible to fast-forward" message instead of rewriting history.
pub async fn merge_commit(
    exec: &GitExecutor,
    repo: &Path,
    oid: &str,
    ff_only: bool,
) -> Result<GitRun, GitError> {
    if ff_only {
        exec.run(repo, &["merge", "--ff-only", oid]).await
    } else {
        exec.run(repo, &["merge", oid]).await
    }
}

/// `git revert --no-edit <oid>` — the reversing commit reuses git's default
/// message, so no editor is launched (the menu action must not block on
/// one). Merge commits need a mainline: pass `Some(1)` from the UI after
/// its confirm.
pub async fn revert_commit(
    exec: &GitExecutor,
    repo: &Path,
    oid: &str,
    mainline: Option<u32>,
) -> Result<GitRun, GitError> {
    let mut args: Vec<String> = vec!["revert".into(), "--no-edit".into()];
    if let Some(m) = mainline {
        args.push("-m".into());
        args.push(m.to_string());
    }
    args.push(oid.into());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    exec.run(repo, &refs).await
}
