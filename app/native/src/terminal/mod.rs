//! The shells of a repository, below the graph. It is made when the panel is
//! opened for the first time and stays while the tab is open; the splitter above
//! it (`gg.terminal.height`) is part of it. Task 7 fills this folder.

use gpui::{div, prelude::*, App, Context, Entity, Window};

use crate::app::RepoState;

/// Before the first window: the keys of this folder.
pub fn init(_: &mut App) {}

pub struct TerminalView {
    _repo: Entity<RepoState>,
}

impl TerminalView {
    pub fn new(repo: &Entity<RepoState>, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self { _repo: repo.clone() }
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
