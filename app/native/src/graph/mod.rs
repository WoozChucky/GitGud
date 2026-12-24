//! The commits with their lanes. Task 4 fills this file.

use gpui::{div, prelude::*, Context, Entity, Window};

use crate::app::RepoState;

pub struct GraphView {
    _repo: Entity<RepoState>,
}

impl GraphView {
    pub fn new(repo: &Entity<RepoState>, _: &mut Context<Self>) -> Self {
        Self { _repo: repo.clone() }
    }
}

impl Render for GraphView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
