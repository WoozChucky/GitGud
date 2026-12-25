//! Worktree operations (Phase 3 part 6).
//!
//! Probe-verified semantics that shape the UI (git 2.56.1):
//! - `worktree list --porcelain`: blank-line-separated records; the MAIN
//!   worktree is always listed first; other record order is directory-read
//!   order (not stable) — never cache or rely on it.
//! - `worktree add <path>` with neither `-b` nor a commit-ish creates a
//!   NEW BRANCH named after the directory basename (git 2.56; older gits
//!   detach). Missing parent directories are created.
//! - A branch checked out in one worktree cannot be checked out in
//!   another: exit 128 "already used by worktree at …".
//! - `worktree remove` keeps the branch (only the checkout + admin entry
//!   go); dirty trees need `--force`; the main worktree is refused.
//! - Hand-deleted worktree directories show a `prunable <reason>` line
//!   until `worktree prune` clears them.

use std::path::Path;

use serde::Serialize;

use crate::executor::{GitError, GitExecutor, GitRun};

/// One `git worktree list --porcelain` record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorktreeInfo {
    /// Absolute path, forward slashes (git's own output format).
    pub path: String,
    pub head_oid: String,
    /// None = detached HEAD.
    pub branch: Option<String>,
    /// Stale-reason when the directory was removed by hand; None = fine.
    pub prunable: Option<String>,
    /// True for the repository's main worktree (always the first record).
    pub is_main: bool,
}

/// Parse `git worktree list --porcelain` output. Records are separated by
/// blank lines; unknown keys (`bare`, future fields) are ignored.
fn parse_porcelain(text: &str) -> Vec<WorktreeInfo> {
    let mut out = Vec::new();
    for rec in text.split("\n\n") {
        let mut path: Option<String> = None;
        let mut head = String::new();
        let mut branch: Option<String> = None;
        let mut prunable: Option<String> = None;
        for line in rec.lines() {
            let (key, val) = match line.split_once(' ') {
                Some(kv) => kv,
                None => (line, ""),
            };
            match key {
                "worktree" => path = Some(val.to_string()),
                "HEAD" => head = val.to_string(),
                "branch" => {
                    // Values carry the full ref: strip refs/heads/.
                    branch = Some(val.strip_prefix("refs/heads/").unwrap_or(val).to_string());
                }
                "detached" => branch = None,
                "prunable" => prunable = Some(val.to_string()),
                _ => {} // bare, etc.
            }
        }
        if let Some(path) = path.filter(|p| !p.is_empty()) {
            out.push(WorktreeInfo { path, head_oid: head, branch, prunable, is_main: false });
        }
    }
    // Git lists the main worktree first (probe-verified); mark it here so
    // the parser stays the single source of ordering truth.
    if let Some(first) = out.first_mut() {
        first.is_main = true;
    }
    out
}

/// `git worktree list --porcelain` parsed into entries.
pub async fn worktree_list(exec: &GitExecutor, repo: &Path) -> Result<Vec<WorktreeInfo>, GitError> {
    let run = exec.plain().await.run_ok(repo, &["worktree", "list", "--porcelain"]).await?;
    Ok(parse_porcelain(&run.stdout))
}

/// `git worktree add [-b <branch>] [--detach] <path> [<start-point>]`.
///
/// `branch` creates a new branch; `start_point` is the commit-ish to base
/// on (None = current HEAD). With neither `branch` nor `start_point` git
/// 2.56 creates a branch named after the directory basename. Non-zero exits
/// (branch-in-use, existing non-empty dir) surface as [`GitError::Failed`].
pub async fn worktree_add(
    exec: &GitExecutor,
    repo: &Path,
    path: &str,
    branch: Option<&str>,
    start_point: Option<&str>,
    detach: bool,
) -> Result<GitRun, GitError> {
    let mut args: Vec<&str> = vec!["worktree", "add"];
    if let Some(b) = branch.filter(|b| !b.trim().is_empty()) {
        args.push("-b");
        args.push(b);
    }
    if detach {
        args.push("--detach");
    }
    args.push(path);
    if let Some(sp) = start_point.filter(|s| !s.trim().is_empty()) {
        args.push(sp);
    }
    exec.run_ok(repo, &args).await
}

/// `git worktree remove [--force] <path>`. The branch survives removal;
/// dirty trees need `force` (git refuses otherwise).
pub async fn worktree_remove(
    exec: &GitExecutor,
    repo: &Path,
    path: &str,
    force: bool,
) -> Result<GitRun, GitError> {
    let mut args: Vec<&str> = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(path);
    exec.run_ok(repo, &args).await
}

/// `git worktree prune` — clears admin entries for hand-deleted
/// worktree directories.
pub async fn worktree_prune(exec: &GitExecutor, repo: &Path) -> Result<GitRun, GitError> {
    exec.run_ok(repo, &["worktree", "prune"]).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_records() {
        let text = "worktree C:/repo\nHEAD aaa111\nbranch refs/heads/main\n\n\
worktree C:/repo-wt\nHEAD bbb222\ndetached\n\n\
worktree C:/repo-old\nHEAD ccc333\nbranch refs/heads/gone\nprunable gitdir file points to non-existent location\n";
        let wts = parse_porcelain(text);
        assert_eq!(wts.len(), 3);
        assert_eq!(wts[0].path, "C:/repo");
        assert_eq!(wts[0].branch.as_deref(), Some("main"));
        assert!(wts[0].is_main);
        assert_eq!(wts[1].branch, None); // detached
        assert!(!wts[1].is_main);
        assert_eq!(wts[2].branch.as_deref(), Some("gone"));
        assert_eq!(wts[2].prunable.as_deref(), Some("gitdir file points to non-existent location"));
    }

    #[test]
    fn empty_and_bare_records_handled() {
        assert!(parse_porcelain("").is_empty());
        // Bare repos carry a `bare` key and no worktree path in some git
        // versions; a record without `worktree` is skipped.
        let wts = parse_porcelain("bare\nHEAD ddd444\n");
        assert!(wts.is_empty());
    }
}
