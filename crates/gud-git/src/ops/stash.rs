//! Stash operations (Phase 3 part 4).
//!
//! Probe-verified semantics that shape the UI:
//! - `stash push` with nothing to save exits 0 ("No local changes to
//!   save") and stashes nothing — the caller just refreshes the list.
//! - `stash apply` never consumes the entry; `stash pop` consumes it only
//!   on a clean apply.
//! - `stash pop` that conflicts exits 1, leaves unmerged entries, and
//!   **keeps the stash entry** ("The stash entry is kept…"). The flow is:
//!   resolve (the part 3 resolver) → `stash drop` explicitly. The UI must
//!   never auto-drop.
//! - Stash indexes (`stash@{N}`) shift when entries are dropped, so the
//!   list is always re-read after every mutation; indexes are never cached
//!   across operations.

use std::path::Path;

use serde::Serialize;

use crate::executor::{GitError, GitExecutor, GitRun};

/// One `git stash list` entry. `index` (`stash@{N}`) is only valid until
/// the next mutation — re-list after every push/pop/drop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StashEntry {
    pub index: String,
    /// oid of the stash commit.
    pub oid: String,
    /// git's default subject: `On <branch>: <msg>` (or `WIP on …`).
    pub subject: String,
}

/// Field/record separators, embedded as REAL control bytes (the graph.rs
/// lesson: `git log`-family commands interpret `%xHH`, but not every
/// consumer does — a literal byte always passes through untouched).
const STASH_FORMAT: &str = "--pretty=format:%gd\x1f%H\x1f%s\x1e";

/// `git stash list` parsed into entries. Empty list = `Ok(vec![])`.
pub async fn stash_list(exec: &GitExecutor, repo: &Path) -> Result<Vec<StashEntry>, GitError> {
    let run = exec.run_ok(repo, &["stash", "list", STASH_FORMAT]).await?;
    Ok(parse_list(&run.stdout))
}

/// The same when it is known that there is a stash: what `git stash list` itself
/// asks then, which is a process of its own.
pub(super) async fn stash_entries(exec: &GitExecutor, repo: &Path) -> Result<Vec<StashEntry>, GitError> {
    let args =
        ["log", "--no-show-signature", STASH_FORMAT, "--walk-reflogs", "--first-parent", "refs/stash", "--"];
    exec.plain().await.run_ok(repo, &args).await.map(|run| parse_list(&run.stdout))
}

fn parse_list(printed: &str) -> Vec<StashEntry> {
    let mut out = Vec::new();
    for rec in printed.split('\x1e') {
        let rec = rec.trim();
        if rec.is_empty() {
            continue;
        }
        // splitn keeps any stray separator inside the (last) subject.
        let mut it = rec.splitn(3, '\x1f');
        let index = it.next().unwrap_or("").trim().to_string();
        let oid = it.next().unwrap_or("").trim().to_string();
        let subject = it.next().unwrap_or("").to_string();
        if index.is_empty() {
            continue;
        }
        out.push(StashEntry { index, oid, subject });
    }
    out
}

/// `git stash push [-u] [-m msg]`. "No local changes to save" exits 0 with
/// nothing stashed — not an error; refresh the list.
pub async fn stash_push(
    exec: &GitExecutor,
    repo: &Path,
    message: Option<&str>,
    untracked: bool,
) -> Result<GitRun, GitError> {
    let mut args: Vec<&str> = vec!["stash", "push"];
    if untracked {
        args.push("--include-untracked");
    }
    if let Some(msg) = message.filter(|m| !m.trim().is_empty()) {
        args.push("-m");
        args.push(msg);
    }
    exec.run(repo, &args).await
}

/// `git stash apply <index>` — keeps the entry regardless of outcome.
pub async fn stash_apply(exec: &GitExecutor, repo: &Path, index: &str) -> Result<GitRun, GitError> {
    exec.run(repo, &["stash", "apply", index]).await
}

/// `git stash pop <index>` — consumes the entry only on a clean apply; a
/// conflict exits non-zero and keeps it.
pub async fn stash_pop(exec: &GitExecutor, repo: &Path, index: &str) -> Result<GitRun, GitError> {
    exec.run(repo, &["stash", "pop", index]).await
}

/// `git stash drop <index>` — explicit removal (the escape hatch after a
/// conflicted pop that the user has resolved).
pub async fn stash_drop(exec: &GitExecutor, repo: &Path, index: &str) -> Result<GitRun, GitError> {
    exec.run(repo, &["stash", "drop", index]).await
}
