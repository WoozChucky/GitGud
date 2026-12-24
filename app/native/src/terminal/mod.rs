//! The shells at the bottom. Task 7 fills this file.

use gpui::{div, prelude::*, Context, Entity, Window};

use crate::app::RepoState;

pub struct TerminalView {
    _repo: Entity<RepoState>,
}

impl TerminalView {
    pub fn new(repo: &Entity<RepoState>, _: &mut Context<Self>) -> Self {
        Self { _repo: repo.clone() }
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
