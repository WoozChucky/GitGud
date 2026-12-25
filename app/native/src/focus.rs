//! The pull requests of all open repositories, on a page of their own.

use gpui::{div, prelude::*, App, Context, FocusHandle, Focusable, Role, Window};
use gpui_base::TestSupportExt as _;

use crate::hosting::not_yet;
use crate::texts::Translate as _;
use crate::ui::IconName;

/// Whether the button for it can be used.
pub const IS_THERE: bool = false;

pub struct FocusView {
    focus: FocusHandle,
}

impl FocusView {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { focus: cx.focus_handle() }
    }
}

/// What has the keyboard when the page opens.
impl Focusable for FocusView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FocusView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("focus-view")
            .test_support()
            .role(Role::Region)
            .aria_label(cx.t("tabs.focusTitle"))
            .track_focus(&self.focus)
            .size_full()
            .child(not_yet(IconName::Focus))
    }
}
