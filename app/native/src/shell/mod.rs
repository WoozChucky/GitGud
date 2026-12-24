//! What is around the views: the bar at the top, tabs, panes and the status
//! line. Step 4 of Task 2 fills this file; until then the window is empty.

use gpui::{div, prelude::*, App, Context, Entity, FocusHandle, Focusable, Subscription, Window};

use crate::app::AppModel;

pub struct Shell {
    focus: FocusHandle,
    _model: Entity<AppModel>,
    _changes: Subscription,
}

impl Shell {
    pub fn new(model: &Entity<AppModel>, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            _model: model.clone(),
            _changes: cx.observe(model, |_, _, cx| cx.notify()),
        }
    }
}

impl Focusable for Shell {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().track_focus(&self.focus)
    }
}
