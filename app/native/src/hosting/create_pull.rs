//! A pull request for a branch that the remote has.

use gpui::{App, Entity, Window};
use gud_ui_core::links::pull_request_url;

use crate::app::{actions, RepoState};

/// Asks for the details. On the website of the host for now.
pub fn open(repo: &Entity<RepoState>, remote: &str, branch: &str, _: &mut Window, cx: &mut App) {
    let facts = repo.read(cx).facts();
    let remote = facts.remotes.iter().find(|one| one.name == remote);
    let url = remote.and_then(|remote| pull_request_url(remote, None, branch));
    actions::open_web(url, cx);
}
