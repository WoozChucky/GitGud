//! The commits with their lanes. It stays while a file covers it, so that it is
//! where it was afterwards. Task 4 fills this folder.

use gpui::{div, prelude::*, App, Context, Entity, Window};

use crate::app::RepoState;

/// Before the first window: the keys of this folder.
pub fn init(_: &mut App) {}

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
