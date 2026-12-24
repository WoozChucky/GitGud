//! The message of the next commit. Task 5 fills this folder.

use gpui::{div, prelude::*, Context, Entity, Window};

use crate::app::RepoState;

pub struct Composer {
    _repo: Entity<RepoState>,
}

impl Composer {
    pub fn new(repo: &Entity<RepoState>, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self { _repo: repo.clone() }
    }
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
