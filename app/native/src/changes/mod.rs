//! Changed files, the files of a commit, and conflicts: what is in the right
//! pane below its head.
//!
//! Each list of files is one stop for Tab. Which line the keyboard is on is in
//! the model ([`files::Hand`]), because a line that is scrolled away does not
//! exist and could not keep the focus.

mod compact;
mod files;
mod rows;
mod working;

use gpui::{div, prelude::*, App, Context, Entity, Window};

use crate::app::RepoState;

pub(crate) use compact::Compact;
pub use working::ChangesView;

/// Before the first window: the keys of this folder.
pub fn init(_: &mut App) {}

/// A commit. Another one has a view of its own, which begins at the top.
pub struct CommitView {
    _repo: Entity<RepoState>,
    _oid: String,
}

impl CommitView {
    pub fn new(repo: &Entity<RepoState>, oid: &str, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self { _repo: repo.clone(), _oid: oid.to_owned() }
    }
}

impl Render for CommitView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The files that are in conflict, above the rest of the pane. It is there as
/// long as there are any.
pub struct ConflictsView {
    _repo: Entity<RepoState>,
}

impl ConflictsView {
    pub fn new(repo: &Entity<RepoState>, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self { _repo: repo.clone() }
    }
}

impl Render for ConflictsView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
