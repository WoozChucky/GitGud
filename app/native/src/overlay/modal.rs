use gpui::{
    deferred, div, prelude::*, px, AnyView, App, FocusHandle, KeyDownEvent, Pixels, Role, SharedString,
    Window,
};
use gpui_base::{FocusTrapElement as _, TestSupportExt as _};

use super::layer;
use crate::theme::tokens;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModalId(pub(super) u64);

impl ModalId {
    pub(super) const NONE: Self = Self(0);
}

/// A dialog that is not open yet. While it is, nothing behind it can be
/// reached with the mouse or the keyboard.
pub struct Modal {
    label: SharedString,
    view: AnyView,
    first: FocusHandle,
    width: Pixels,
    gap: Pixels,
    escape: bool,
    backdrop: bool,
}

impl Modal {
    /// `label` is its name for screen readers. The focus goes to `first`, which
    /// a control in the view has to track, and back to where it was when the
    /// dialog closes.
    pub fn new(label: impl Into<SharedString>, view: impl Into<AnyView>, first: FocusHandle) -> Self {
        Self {
            label: label.into(),
            view: view.into(),
            first,
            width: px(420.),
            gap: px(10.),
            escape: true,
            backdrop: false,
        }
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    /// Between the parts of the dialog, which stand in a column.
    pub fn gap(mut self, gap: Pixels) -> Self {
        self.gap = gap;
        self
    }

    /// Escape does not close it, because that would lose work.
    pub fn no_escape(mut self) -> Self {
        self.escape = false;
        self
    }

    /// A press beside it closes it.
    pub fn close_on_backdrop(mut self) -> Self {
        self.backdrop = true;
        self
    }
}

pub(super) struct OpenModal {
    pub id: ModalId,
    /// What had the focus.
    pub before: Option<FocusHandle>,
    modal: Modal,
    /// Has the focus when none of its controls does, so that keys still reach
    /// the dialog.
    pub focus: FocusHandle,
}

impl OpenModal {
    pub fn new(id: ModalId, modal: Modal, window: &mut Window, cx: &mut App) -> Self {
        let before = window.focused(cx);
        modal.first.focus(window, cx);
        Self { id, before, modal, focus: cx.focus_handle() }
    }

    /// The dialog as the one with this number from below.
    pub fn element(&self, at: usize, window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
        let tokens = tokens(cx);
        let Modal { width, gap, escape, backdrop, .. } = self.modal;
        let (id, focus) = (self.id, self.focus.clone());
        let room = window.viewport_size();
        let card = div()
            .id("dialog")
            .test_support()
            .role(Role::Dialog)
            .aria_label(self.modal.label.clone())
            .occlude()
            .w(width)
            .max_w(room.width * 0.9)
            .max_h(room.height - px(16.))
            .flex()
            .flex_col()
            .gap(gap)
            .px(px(20.))
            .py(px(18.))
            .overflow_y_scroll()
            .bg(tokens.bg_alt)
            .border_1()
            .border_color(tokens.border)
            .rounded(tokens.radius_lg)
            .shadow(tokens.shadow_menu.boxes())
            // A press on a text of the dialog must not leave the keyboard
            // without a place.
            .on_any_mouse_down(move |_, window, cx| {
                if !window.default_prevented() {
                    focus.focus(window, cx);
                    window.prevent_default();
                }
            })
            .child(self.modal.view.clone());
        let scrim = crate::ui::text(cx)
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(tokens.scrim)
            .occlude()
            .on_any_mouse_down(move |_, window, cx| {
                window.prevent_default();
                if backdrop {
                    window.defer(cx, move |window, cx| super::close_modal(id, window, cx));
                }
            })
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    // Also one that does not close: nothing behind it may.
                    cx.stop_propagation();
                    if escape {
                        window.defer(cx, move |window, cx| super::close_modal(id, window, cx));
                    }
                }
            })
            .child(card)
            .focus_trap(("modal", id.0), &self.focus);
        deferred(scrim).with_priority(layer::MODAL * (at + 1))
    }
}

/// The parts most dialogs have.
pub(super) fn title(text: SharedString, cx: &App) -> impl IntoElement {
    let tokens = tokens(cx);
    div().text_size(px(14.)).font_weight(gpui::FontWeight::BOLD).text_color(tokens.accent).child(text)
}

pub(super) fn message(text: SharedString, cx: &App) -> impl IntoElement {
    div().text_color(tokens(cx).fg_dim).child(text)
}

pub(super) fn actions() -> gpui::Div {
    div().flex().justify_end().gap(px(8.))
}
