//! Tag operations (Phase 3 part 7).
//!
//! Probe-verified semantics that shape the UI (git 2.56.1):
//! - Lightweight tags resolve to commits (`objecttype commit`); annotated
//!   tags are their own objects (`objecttype tag`) with a tagger date.
//! - `%(subject)` is the tag message (annotated) or the tagged commit's
//!   subject (lightweight) — always one line.
//! - Re-tagging an existing tag without `-f` fails with "already exists".
//! - `tag -d` deletes LOCAL tags only (remote untouched).
//! - Pushing a bare tag name without `--tags`/refspec is a no-op trap;
//!   the app only uses `--tags` (push all) or explicit refspecs.

use std::path::Path;

use serde::Serialize;

use crate::executor::{GitError, GitExecutor, GitRun};

/// One tag from `git for-each-ref refs/tags`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TagInfo {
    /// Bare tag name (`refname:short`).
    pub name: String,
    /// True for annotated tags (own tag object); false = lightweight.
    pub annotated: bool,
    /// Of the tagged commit, never of the tag object: that one is in no graph.
    pub oid: String,
    /// Tag message subject (annotated) or the commit's subject (lightweight).
    pub subject: String,
    /// `creatordate:iso8601`, verbatim (`YYYY-MM-DD HH:MM:SS +ZZZZ`).
    pub date: String,
}

/// All local tags, sorted by name (for-each-ref orders by full refname).
pub async fn tags(exec: &GitExecutor, repo: &Path) -> Result<Vec<TagInfo>, GitError> {
    super::lists::read_refs(&exec.plain(), repo, &["refs/tags"]).await.map(|refs| refs.tags)
}

/// `git tag [-f] [-a -m <message>] <name> [<target>]`.
///
/// `message` None → lightweight tag; `target` None → HEAD (git default).
/// `force` overwrites an existing tag (without it git errors 128).
pub async fn create_tag(
    exec: &GitExecutor,
    repo: &Path,
    name: &str,
    target: Option<&str>,
    message: Option<&str>,
    force: bool,
) -> Result<GitRun, GitError> {
    let mut args: Vec<&str> = vec!["tag"];
    if force {
        args.push("-f");
    }
    if let Some(m) = message.filter(|m| !m.trim().is_empty()) {
        args.push("-a");
        args.push("-m");
        args.push(m);
    }
    args.push(name);
    if let Some(t) = target.filter(|t| !t.trim().is_empty()) {
        args.push(t);
    }
    exec.run_ok(repo, &args).await
}

/// `git tag -d <name>` — LOCAL only; the remote copy (if any) survives.
pub async fn delete_tag(exec: &GitExecutor, repo: &Path, name: &str) -> Result<GitRun, GitError> {
    exec.run_ok(repo, &["tag", "-d", name]).await
}

/// `git push [--tags] [<remote>]` — pushes ALL local tags.
/// `remote` "" → git's default push remote.
pub async fn push_tags(exec: &GitExecutor, repo: &Path, remote: &str) -> Result<GitRun, GitError> {
    let mut args: Vec<&str> = vec!["push", "--tags"];
    if !remote.trim().is_empty() {
        args.push(remote);
    }
    exec.run_ok(repo, &args).await
}
