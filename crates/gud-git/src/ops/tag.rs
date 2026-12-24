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

/// `for-each-ref` record fields: name, objecttype, oid, oid of what an annotated
/// tag points to, subject, date.
/// Real control bytes (the `\x1f` escape below is the byte, not the
/// literal text) — git's `--format` does NOT interpret `\x` escapes.
const TAG_FORMAT: &str =
    "--format=%(refname:short)\x1f%(objecttype)\x1f%(objectname)\x1f%(*objectname)\x1f%(subject)\x1f%(creatordate:iso8601)";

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

/// Parse `for-each-ref` tag output (one record per line).
fn parse_tags(text: &str) -> Vec<TagInfo> {
    let mut out = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\x1f').collect();
        if f.len() != 6 {
            continue; // malformed / unexpected — skip (forward-compat)
        }
        out.push(TagInfo {
            name: f[0].to_string(),
            annotated: f[1] == "tag",
            oid: if f[3].is_empty() { f[2] } else { f[3] }.to_string(),
            subject: f[4].to_string(),
            date: f[5].to_string(),
        });
    }
    out
}

/// All local tags, sorted by name (for-each-ref orders by full refname).
pub async fn tags(exec: &GitExecutor, repo: &Path) -> Result<Vec<TagInfo>, GitError> {
    // Lossy for the subject, which may be in an undeclared encoding.
    let run = exec.run_ok_lossy(repo, &["for-each-ref", "refs/tags", TAG_FORMAT]).await?;
    Ok(parse_tags(&run.stdout))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_for_each_ref_records() {
        let text = "v1\x1fcommit\x1faaa111\x1f\x1fc1 subject\x1f2026-12-21 23:17:27 +0000\n\
v2\x1ftag\x1fbbb222\x1faaa111\x1fsecond release\x1f2026-12-21 23:17:28 +0000\n";
        let ts = parse_tags(text);
        assert_eq!(ts.len(), 2);
        assert_eq!(ts[0].name, "v1");
        assert!(!ts[0].annotated);
        assert_eq!(ts[0].oid, "aaa111");
        assert_eq!(ts[0].subject, "c1 subject");
        assert_eq!(ts[1].name, "v2");
        assert!(ts[1].annotated);
        assert_eq!(ts[1].oid, "aaa111", "the commit, not the tag");
        assert_eq!(ts[1].subject, "second release");
    }

    #[test]
    fn empty_and_malformed_records_skipped() {
        assert!(parse_tags("").is_empty());
        // A line with the wrong field count is skipped, not panicked on.
        let ts = parse_tags("only-three\x1ffields\x1fhere\n");
        assert!(ts.is_empty());
    }
}
