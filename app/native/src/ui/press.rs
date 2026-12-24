//! What everything that can be pressed has in common: a name and a role for
//! screen readers, the ring that shows the keyboard where it is, a tooltip,
//! and that nothing happens while it is disabled.

use gpui::{
    div, prelude::*, px, AnyView, App, ClickEvent, Div, ElementId, FocusHandle, Hsla, Pixels, Role,
    SharedString, Toggled, Window,
};
use gpui_base::{A11yDisabledExt, TestSupportExt as _};

use crate::theme::tokens;

pub type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// How much is left of what is disabled.
pub const DISABLED: f32 = 0.45;

/// How a control looks, apart from what the mouse and the keyboard do to it.
/// The gallery shows all of them at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shown {
    /// As it is.
    #[default]
    Real,
    Hovered,
    Pressed,
    Focused,
}

/// The outline of what has the focus, two pixels wide and one pixel away, for
/// a control with the given border. Its parent has to be `relative`.
pub fn ring(border: f32, radius: Pixels, cx: &App) -> Div {
    outline(border, 1., 2., radius, cx)
}

/// An outline `gap` pixels away. GPUI has none, so this is an element of its
/// own, which takes no room.
pub fn outline(border: f32, gap: f32, width: f32, radius: Pixels, cx: &App) -> Div {
    let out = gap + width;
    div()
        .absolute()
        .inset(px(-out - border))
        .border(px(width))
        .border_color(tokens(cx).accent)
        .rounded(radius + px(out))
}

/// Whether to draw a ring: the focus is there and was not put there by the
/// mouse.
pub fn is_ringed(focus: &FocusHandle, window: &Window) -> bool {
    focus.is_focused(window) && window.last_input_was_keyboard()
}

/// The focus of an element that nobody else keeps one for.
pub fn focus_of(id: &ElementId, window: &mut Window, cx: &mut App) -> FocusHandle {
    let key = ElementId::from((id.clone(), "focus"));
    window.use_keyed_state(key, cx, |_, cx| cx.focus_handle()).read(cx).clone()
}

/// The parts of a control that is not drawn yet.
pub struct Press {
    pub id: ElementId,
    /// Its name, also for a button that shows only an icon.
    pub label: SharedString,
    pub role: Role,
    pub disabled: bool,
    /// It has colours of its own for being disabled, and is not made paler.
    pub is_painted_disabled: bool,
    /// For a button that stays pressed.
    pub pressed: Option<bool>,
    pub tooltip: Option<SharedString>,
    pub focus: Option<FocusHandle>,
    /// The keyboard has another way to do the same, and passes this by.
    pub mouse_only: bool,
    pub on_click: Option<OnClick>,
    pub shown: Shown,
}

impl Press {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            role: Role::Button,
            disabled: false,
            is_painted_disabled: false,
            pressed: None,
            tooltip: None,
            focus: None,
            mouse_only: false,
            on_click: None,
            shown: Shown::Real,
        }
    }

    /// The element, with a ring that fits its border and its corners. If it can
    /// be disabled, `a11y_disabled` has to come last: it hides the rest.
    pub fn element(
        self,
        border: f32,
        radius: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> impl StatefulInteractiveElement + ParentElement + Styled + IntoElement + A11yDisabledExt {
        let focus = self.focus.unwrap_or_else(|| focus_of(&self.id, window, cx));
        let ringed = self.shown == Shown::Focused || (!self.disabled && is_ringed(&focus, window));
        div()
            .id(self.id)
            .test_support()
            .role(self.role)
            .aria_label(self.label)
            .when_some(self.pressed, |this, pressed| {
                this.aria_toggled(if pressed { Toggled::True } else { Toggled::False })
            })
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .when_some(self.tooltip, |this, text| this.tooltip(tooltip(text)))
            .map(|this| {
                if self.disabled {
                    let paler = if self.is_painted_disabled { 1. } else { DISABLED };
                    return this.opacity(paler).cursor_default();
                }
                let this = this.cursor_pointer();
                let this = if self.mouse_only { this } else { this.track_focus(&focus.tab_stop(true)) };
                match self.on_click {
                    Some(on_click) => this.on_click(on_click),
                    None => this,
                }
            })
            .when(ringed, |this| this.child(ring(border, radius, cx)))
    }
}

/// The colours of a control in one state.
#[derive(Clone, Copy)]
pub struct Paint {
    pub bg: Hsla,
    pub border: Hsla,
    pub text: Hsla,
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        super::text(cx)
            .max_w(px(480.))
            .px(px(8.))
            .py(px(4.))
            .bg(tokens.bg_alt)
            .border_1()
            .border_color(tokens.border)
            .rounded(tokens.radius_sm)
            .text_size(tokens.text_md)
            .child(self.0.clone())
    }
}

/// For `.tooltip(…)` of an element.
pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Tooltip(text.clone())).into()
}
