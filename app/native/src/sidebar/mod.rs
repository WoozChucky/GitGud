//! Branches, remotes, stashes and what else a repository has. Task 8 fills this
//! folder.

use gpui::{div, prelude::*, App, Context, Entity, Window};

use crate::app::RepoState;
use crate::theme::tokens;

/// Before the first window: the keys of this folder.
pub fn init(_: &mut App) {}

pub struct SidebarView {
    _repo: Entity<RepoState>,
}

impl SidebarView {
    pub fn new(repo: &Entity<RepoState>, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self { _repo: repo.clone() }
    }
}

impl Render for SidebarView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(tokens(cx).bg_alt)
    }
}
