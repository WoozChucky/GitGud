//! Branches, remotes, stashes and what else a repository has. Task 8 fills this
//! folder.

use gpui::{div, prelude::*, Context, Entity, Window};

use crate::app::RepoState;

pub struct SidebarView {
    _repo: Entity<RepoState>,
}

impl SidebarView {
    pub fn new(repo: &Entity<RepoState>, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self { _repo: repo.clone() }
    }
}

impl Render for SidebarView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
