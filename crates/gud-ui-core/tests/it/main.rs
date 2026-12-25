//! One program for all tests, because linking each file alone takes longer than
//! running it.

mod changes;
mod composer;
mod create_pull;
mod drafts;
mod history;
mod hosting;
mod interfaces;
mod links;
mod menus;
mod news;
mod notices;
mod repo;
mod stopped;
mod sync;
mod tabs;
mod texts;
mod trackers;
mod updates;

use gud_git::{StatusEntry, StatusReport};

/// A commit id that is easy to tell from others.
pub fn oid(n: u64) -> String {
    format!("{n:040x}")
}

/// On `main`, which follows `origin/main`, at commit 1.
pub fn status(entries: Vec<StatusEntry>) -> StatusReport {
    StatusReport {
        head_oid: Some(oid(1)),
        branch: Some("main".into()),
        upstream: Some("origin/main".into()),
        entries,
        ..StatusReport::default()
    }
}

pub fn untracked(path: &str) -> StatusEntry {
    StatusEntry::Untracked { path: path.into() }
}

pub fn modified(path: &str, xy: &str) -> StatusEntry {
    StatusEntry::Modified { path: path.into(), xy: xy.into() }
}

pub fn renamed(from: &str, to: &str, xy: &str) -> StatusEntry {
    StatusEntry::Renamed { path: to.into(), orig_path: from.into(), xy: xy.into(), score: "R100".into() }
}

/// Git writes one like a renamed file, with `status.renames=copies`.
pub fn copied(from: &str, to: &str) -> StatusEntry {
    StatusEntry::Renamed { path: to.into(), orig_path: from.into(), xy: "C.".into(), score: "C100".into() }
}

pub fn conflicted(path: &str) -> StatusEntry {
    StatusEntry::Conflicted { path: path.into(), xy: "UU".into() }
}
