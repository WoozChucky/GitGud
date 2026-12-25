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
//! - `%gd` says either the number of an entry or, with `--date`, when it was
//!   made. Nothing else has that time: `%ci` is the commit's, which can be years
//!   older than a checkout of it. So Git is asked twice.
//! - Bad target / empty repo → exit 128 "bad revision" — callers
//!   treat that as "no reflog" (common right after `git init`).

use std::path::Path;

use serde::Serialize;

use crate::executor::{GitError, GitExecutor};

/// Legacy `%` specifiers (see module doc — `%(…)` is dead in this
/// build's `git log`). Real `\x1f` control byte between fields.
const REFLOG_FORMAT: &str = "--format=%H\x1f%gd\x1f%gs";

/// One reflog entry from `git log -g`.
#[derive(Debug, Clone, Serialize)]
pub struct ReflogEntry {
    /// Full oid of the commit the entry points at (rescue target).
    pub oid: String,
    /// `%gd` selector, e.g. `HEAD@{0}` / `feature@{1}`.
    pub selector: String,
    /// `%gs` action text, e.g. "commit: c2", "checkout: moving from …".
    pub subject: String,
    /// When the entry was made, as `2026-12-21 23:21:22 +0000`. Empty when that
    /// is not known.
    pub date: String,
}

/// Parse `git log -g` output (one record per line, 3 fields on `\x1f`).
fn parse_reflog(text: &str) -> Vec<ReflogEntry> {
    let mut out = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\x1f').collect();
        if f.len() != 3 {
            continue; // malformed — skip (forward-compat)
        }
        out.push(ReflogEntry {
            oid: f[0].to_string(),
            selector: f[1].to_string(),
            subject: f[2].to_string(),
            date: String::new(),
        });
    }
    out
}

/// Gives the entries their times. `timed` are the same ones, with the time in the
/// place of the number. When something has happened between the two questions,
/// one list has more at its top, so they are compared from the oldest on.
fn add_times(entries: &mut [ReflogEntry], timed: &[ReflogEntry]) {
    for (entry, timed) in entries.iter_mut().rev().zip(timed.iter().rev()) {
        let time = timed.selector.rsplit_once("@{").and_then(|(_, time)| time.strip_suffix('}'));
        if (&entry.oid, &entry.subject) == (&timed.oid, &timed.subject) {
            entry.date = time.unwrap_or_default().to_string();
        }
    }
}

/// Reflog entries for HEAD (`target` None) or the given ref, newest
/// first. Exit 128 on bad ref / empty repo (caller's call how to show).
pub async fn reflog(
    exec: &GitExecutor,
    repo: &Path,
    target: Option<&str>,
) -> Result<Vec<ReflogEntry>, GitError> {
    let target = target.map(str::trim).filter(|t| !t.is_empty()).unwrap_or("HEAD");
    // A file can have the name of a branch.
    let numbered = ["log", "-g", target, REFLOG_FORMAT, "--"];
    let timed = ["log", "-g", "--date=iso", target, REFLOG_FORMAT, "--"];
    let (numbered, timed) = tokio::join!(exec.run_ok(repo, &numbered), exec.run_ok(repo, &timed));
    let mut entries = parse_reflog(&numbered?.stdout);
    // Without the times the entries are still of use.
    if let Ok(timed) = timed {
        add_times(&mut entries, &parse_reflog(&timed.stdout));
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_records() {
        let text = "aaa111\x1fHEAD@{0}\x1fcommit: c2\n\
bbb222\x1fHEAD@{1}\x1fcheckout: moving from feature to main\n";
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
        assert!(parse_reflog("too\x1ffew\n").is_empty());
    }

    #[test]
    fn times_go_to_their_entries() {
        let mut entries = parse_reflog("b\x1fmain@{0}\x1fcommit: b\na\x1fmain@{1}\x1fcommit: a\n");
        let time = |time: &str| format!("main@{{2026-12-21 23:21:{time} +0100}}");
        // Something was committed after the numbers were read.
        let timed = [("c", "30"), ("b", "20"), ("a", "10")];
        let timed: String =
            timed.iter().map(|(id, at)| format!("{id}\x1f{}\x1fcommit: {id}\n", time(at))).collect();
        add_times(&mut entries, &parse_reflog(&timed));
        let dates: Vec<_> = entries.iter().map(|entry| entry.date.as_str()).collect();
        assert_eq!(dates, ["2026-12-21 23:21:20 +0100", "2026-12-21 23:21:10 +0100"]);
        assert_eq!(entries[0].selector, "main@{0}");

        // What cannot be told stays unknown.
        let mut other = parse_reflog("x\x1fmain@{0}\x1fcommit: x\n");
        add_times(&mut other, &parse_reflog(&timed));
        assert_eq!(other[0].date, "");
    }
}
