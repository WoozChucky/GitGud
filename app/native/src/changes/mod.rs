//! What changed in the working tree. Task 5 fills this file.

use gpui::{div, prelude::*, Context, Entity, Window};

use crate::app::RepoState;

pub struct ChangesView {
    _repo: Entity<RepoState>,
}

impl ChangesView {
    pub fn new(repo: &Entity<RepoState>, _: &mut Context<Self>) -> Self {
        Self { _repo: repo.clone() }
    }
}

impl Render for ChangesView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
