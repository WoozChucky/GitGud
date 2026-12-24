//! The commit message and its buttons. Task 5 fills this file.

use gpui::{div, prelude::*, Context, Entity, Window};

use crate::app::RepoState;

pub struct ComposerView {
    _repo: Entity<RepoState>,
}

impl ComposerView {
    pub fn new(repo: &Entity<RepoState>, _: &mut Context<Self>) -> Self {
        Self { _repo: repo.clone() }
    }
}

impl Render for ComposerView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
