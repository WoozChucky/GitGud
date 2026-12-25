//! Solving the conflicts of a file. It takes the place of the graph, as a file
//! that is open does.

mod paint;
pub mod result;
pub mod solving;

use gpui::{div, prelude::*, App, Context, Entity, FocusHandle, Focusable, Window};

use crate::app::RepoState;

/// Before the first window: the keys of this folder.
pub fn init(cx: &mut App) {
    result::init(cx);
}

/// The file whose conflicts are being solved. While there is one, the
/// repository shows a [`MergeView`].
pub fn file(_: &RepoState) -> Option<&str> {
    None
}

pub struct MergeView {
    focus: FocusHandle,
}

impl MergeView {
    pub fn new(_: &Entity<RepoState>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { focus: cx.focus_handle() }
    }
}

impl Focusable for MergeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MergeView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().track_focus(&self.focus)
    }
}
