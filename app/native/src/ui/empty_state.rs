use gpui::{div, prelude::*, px, App, ClickEvent, ElementId, Role, SharedString, Window};
use gpui_base::TestSupportExt as _;

use super::press::{OnClick, Press};
use super::{paragraph, Icon, IconName};
use crate::theme::tokens;

/// Says why there is nothing, and what to do about it.
#[derive(IntoElement)]
pub struct EmptyState {
    icon: IconName,
    title: SharedString,
    hint: Option<SharedString>,
    action: Option<(ElementId, SharedString, OnClick)>,
    tooltip: Option<SharedString>,
    compact: bool,
}

impl EmptyState {
    pub fn new(icon: IconName, title: impl Into<SharedString>) -> Self {
        Self { icon, title: title.into(), hint: None, action: None, tooltip: None, compact: false }
    }

    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn action(
        mut self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((id.into(), label.into(), Box::new(on_click)));
        self
    }

    /// What its button says under the mouse.
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// For a section of the sidebar or a short list.
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = tokens(cx);
        let small = self.compact;
        let or = |full: f32, compact: f32| px(if small { compact } else { full });
        let hint_size = if small { tokens.text_xs } else { tokens.text_sm };
        let action = self.action.map(|(id, label, on_click)| {
            let mut press = Press::new(id, label.clone());
            press.on_click = Some(on_click);
            press.tooltip = self.tooltip;
            press
                .element(1., tokens.radius_sm)
                .mt(px(4.))
                .px(px(12.))
                .py(px(6.))
                .bg(tokens.btn_bg)
                .border_1()
                .border_color(tokens.border)
                .rounded(tokens.radius_sm)
                .text_size(tokens.text_md)
                .text_color(tokens.fg_soft)
                .hover(|style| style.bg(tokens.btn_bg_hover).border_color(tokens.accent))
                .active(|style| style.bg(tokens.btn_bg_active))
                .child(label)
        });
        div()
            .id(self.title.clone())
            .test_support()
            .role(Role::Group)
            .aria_label(self.title.clone())
            .flex()
            .flex_col()
            .items_center()
            .gap(or(5., 3.))
            .py(or(22., 10.))
            .px(or(14., 8.))
            .text_center()
            .text_color(tokens.fg_faint)
            .child(div().opacity(0.85).child(Icon::new(self.icon).size(or(26., 20.))))
            .child(
                div()
                    .text_size(if small { tokens.text_sm } else { tokens.text_md })
                    .font_weight(tokens.medium)
                    .text_color(tokens.fg_dim)
                    .child(self.title),
            )
            // Forty times the width of a zero.
            .children(
                self.hint.map(|hint| paragraph(hint).max_w(hint_size * 0.539 * 40.).text_size(hint_size)),
            )
            .children(action)
    }
}
