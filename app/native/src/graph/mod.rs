//! The commits with their lanes. It stays while a file covers it, so that it is
//! where it was afterwards. Task 4 fills this folder.

use gpui::{div, prelude::*, Context, Entity, Window};

use crate::app::RepoState;

pub struct GraphView {
    _repo: Entity<RepoState>,
}

impl GraphView {
    pub fn new(repo: &Entity<RepoState>, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self { _repo: repo.clone() }
    }
}

impl Render for GraphView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
