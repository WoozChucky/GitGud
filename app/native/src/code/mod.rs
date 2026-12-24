//! The file that is open in the middle: `RepoState::view` says which, and it may
//! become another one. Task 6 fills this folder.

use gpui::{div, prelude::*, App, Context, Entity, Window};

// In the dependencies already for whoever fills this folder.
use gud_diff as _;
use gud_highlight as _;

use crate::app::RepoState;

/// Before the first window: the keys of this folder.
pub fn init(_: &mut App) {}

pub struct CodeView {
    _repo: Entity<RepoState>,
}

impl CodeView {
    pub fn new(repo: &Entity<RepoState>, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self { _repo: repo.clone() }
    }
}

impl Render for CodeView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
