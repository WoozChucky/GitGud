use std::rc::Rc;

use gpui::{
    deferred, div, prelude::*, px, AnyView, App, FocusHandle, KeyDownEvent, Pixels, Role, ScrollHandle,
    SharedString, Window,
};
use gpui_base::{FocusTrapElement as _, TestSupportExt as _};

use crate::theme::tokens;
use crate::ui::in_sight;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModalId(pub(super) u64);

impl ModalId {
    pub(crate) const NONE: Self = Self(0);
}

/// A dialog that is not open yet. While it is, nothing behind it can be
/// reached with the mouse or the keyboard.
pub struct Modal {
    label: SharedString,
    view: AnyView,
    first: FocusHandle,
    width: Pixels,
    gap: Pixels,
    /// The dialog has this height, whatever is in it, as far as there is room.
    height: Option<Pixels>,
    escape: bool,
    on_escape: Option<OnEscape>,
    backdrop: Option<OnBackdrop>,
    flat: bool,
}

type OnEscape = Rc<dyn Fn(&mut Window, &mut App)>;
/// Whether a press beside the dialog closes it now.
type OnBackdrop = Rc<dyn Fn(&App) -> bool>;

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
            height: None,
            escape: true,
            on_escape: None,
            backdrop: None,
            flat: false,
        }
    }

    pub(super) fn first(&self) -> FocusHandle {
        self.first.clone()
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

    /// The same height for whatever it shows. What does not fit has to scroll
    /// by itself then.
    pub fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    /// Without a shadow, as the questions of Git are.
    pub fn flat(mut self) -> Self {
        self.flat = true;
        self
    }

    /// What Escape does instead of closing it.
    pub fn on_escape(mut self, on_escape: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_escape = Some(Rc::new(on_escape));
        self
    }

    /// Escape does not close it, because that would lose work.
    pub fn no_escape(mut self) -> Self {
        self.escape = false;
        self
    }

    /// A press beside it closes it.
    pub fn close_on_backdrop(self) -> Self {
        self.close_on_backdrop_if(|_| true)
    }

    /// The same, for a dialog where it can lose something: asked at each press.
    pub fn close_on_backdrop_if(mut self, closes: impl Fn(&App) -> bool + 'static) -> Self {
        self.backdrop = Some(Rc::new(closes));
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
    scroll: ScrollHandle,
}

impl OpenModal {
    /// Whoever opens it has to put the focus there.
    pub fn new(id: ModalId, modal: Modal, before: Option<FocusHandle>, cx: &mut App) -> Self {
        Self { id, before, modal, focus: cx.focus_handle(), scroll: ScrollHandle::new() }
    }

    pub fn first(&self) -> &FocusHandle {
        &self.modal.first
    }

    pub fn element(&self, layer: usize, window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
        let tokens = tokens(cx);
        let Modal { width, height, gap, escape, flat, .. } = self.modal;
        let (on_escape, backdrop) = (self.modal.on_escape.clone(), self.modal.backdrop.clone());
        let (id, focus) = (self.id, self.focus.clone());
        let room = window.viewport_size();
        let card = div()
            .id("dialog")
            .test_support()
            .role(Role::Dialog)
            .aria_label(self.modal.label.clone())
            .occlude()
            .w(width)
            .max_w(room.width * if height.is_some() { 0.92 } else { 0.9 })
            .map(|this| match height {
                Some(height) => this.h(height.min(room.height * 0.86)),
                None => this.max_h(room.height - px(16.)),
            })
            .flex()
            .flex_col()
            .gap(gap)
            .px(px(20.))
            .py(px(18.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .bg(tokens.bg_alt)
            .border_1()
            .border_color(tokens.border)
            .rounded(tokens.radius_lg)
            .when(!flat, |this| this.shadow(tokens.shadow_menu.boxes()))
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
                if backdrop.as_ref().is_some_and(|closes| closes(cx)) {
                    window.defer(cx, move |window, cx| super::close_modal(id, window, cx));
                }
            })
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    // Also one that does not close: nothing behind it may.
                    cx.stop_propagation();
                    if let Some(on_escape) = on_escape.clone() {
                        window.defer(cx, move |window, cx| on_escape(window, cx));
                    } else if escape {
                        window.defer(cx, move |window, cx| super::close_modal(id, window, cx));
                    }
                }
            })
            .child(card)
            .child(in_sight(&self.scroll))
            .focus_trap(("modal", id.0), &self.focus);
        deferred(scrim).with_priority(layer)
    }
}

/// The parts most dialogs have.
pub(crate) fn title(text: SharedString, cx: &App) -> impl IntoElement {
    let tokens = tokens(cx);
    div().text_size(px(14.)).font_weight(gpui::FontWeight::BOLD).text_color(tokens.accent).child(text)
}

pub(crate) fn message(text: SharedString, cx: &App) -> impl IntoElement {
    let line = div().id("message").test_support().role(Role::Label).aria_label(text.clone());
    line.text_color(tokens(cx).fg_dim).child(text)
}

pub(crate) fn actions() -> gpui::Div {
    div().flex().justify_end().gap(px(8.))
}
