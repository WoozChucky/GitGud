//! Changed files, the files of a commit, and conflicts: what is in the right
//! pane below its head. Task 5 fills this folder.

use gpui::{div, prelude::*, App, Context, Entity, Window};

use crate::app::RepoState;

/// Before the first window: the keys of this folder.
pub fn init(_: &mut App) {}

pub struct ChangesView {
    _repo: Entity<RepoState>,
}

impl ChangesView {
    pub fn new(repo: &Entity<RepoState>, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self { _repo: repo.clone() }
    }
}

impl Render for ChangesView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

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
