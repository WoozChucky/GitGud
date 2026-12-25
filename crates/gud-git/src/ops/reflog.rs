//! Reflog operations (Phase 3 part 8).
//!
//! Probe-verified semantics (git 2.56.1.windows.1):
//! - BUILD QUIRK: `git log --format` does NOT expand `%(placeholder)`
//!   syntax in this Windows build (prints literally); legacy `%`
//!   specifiers work. `for-each-ref` placeholders are fine. So the
//!   reflog format below uses legacy specifiers only.
//! - `git log -g [<ref>]` walks the reflog of HEAD (default) or any
//!   ref, newest first. `%gs` carries the action ("commit: c2",
//!   "checkout: moving from X to Y", "merge …").
//! - Bad target / empty repo → exit 128 "bad revision" — callers
//!   treat that as "no reflog" (common right after `git init`).

use std::path::Path;

use serde::Serialize;

use crate::executor::{GitError, GitExecutor};

/// Legacy `%` specifiers (see module doc — `%(…)` is dead in this
/// build's `git log`). Real `\x1f` control byte between fields.
const REFLOG_FORMAT: &str = "--format=%H\x1f%gd\x1f%gs\x1f%ci";

/// One reflog entry from `git log -g`.
#[derive(Debug, Clone, Serialize)]
pub struct ReflogEntry {
    /// Full oid of the commit the entry points at (rescue target).
    pub oid: String,
    /// `%gd` selector, e.g. `HEAD@{0}` / `feature@{1}`.
    pub selector: String,
    /// `%gs` action text, e.g. "commit: c2", "checkout: moving from …".
    pub subject: String,
    /// `%ci` committer date of the entry's commit.
    pub date: String,
}

/// Parse `git log -g` output (one record per line, 4 fields on `\x1f`).
fn parse_reflog(text: &str) -> Vec<ReflogEntry> {
    let mut out = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\x1f').collect();
        if f.len() != 4 {
            continue; // malformed — skip (forward-compat)
        }
        out.push(ReflogEntry {
            oid: f[0].to_string(),
            selector: f[1].to_string(),
            subject: f[2].to_string(),
            date: f[3].to_string(),
        });
    }
    out
}

/// Reflog entries for HEAD (`target` None) or the given ref, newest
/// first. Exit 128 on bad ref / empty repo (caller's call how to show).
pub async fn reflog(
    exec: &GitExecutor,
    repo: &Path,
    target: Option<&str>,
) -> Result<Vec<ReflogEntry>, GitError> {
    let mut args: Vec<&str> = vec!["log", "-g"];
    match target.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => args.push(t),
        None => args.push("HEAD"),
    }
    // A file can have the name of a branch.
    args.extend([REFLOG_FORMAT, "--"]);
    let run = exec.run_ok(repo, &args).await?;
    Ok(parse_reflog(&run.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_records() {
        let text = "aaa111\x1fHEAD@{0}\x1fcommit: c2\x1f2026-12-21 23:21:22 +0000\n\
bbb222\x1fHEAD@{1}\x1fcheckout: moving from feature to main\x1f2026-12-21 23:21:20 +0000\n";
        let es = parse_reflog(text);
        assert_eq!(es.len(), 2);
        assert_eq!(es[0].oid, "aaa111");
        assert_eq!(es[0].selector, "HEAD@{0}");
        assert_eq!(es[0].subject, "commit: c2");
        assert_eq!(es[1].selector, "HEAD@{1}");
    }

    #[test]
    fn empty_and_malformed_skipped() {
        assert!(parse_reflog("").is_empty());
        assert!(parse_reflog("too\x1ffew\x1ffields\n").is_empty());
    }
}
