//! Buttons with less room than those of `ui`, for heads of lists, rows of
//! conflicts and the commit box.

use gpui::{prelude::*, px, App, ClickEvent, ElementId, Hsla, Pixels, SharedString, Window};

use crate::theme::tokens;
use crate::ui::{lit_when, Press};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    Ghost,
    /// Commits.
    Success,
    /// Takes something back.
    Danger,
}

#[derive(IntoElement)]
pub struct Compact {
    press: Press,
    kind: Kind,
    room: (f32, f32),
    size: Option<Pixels>,
    dim: bool,
    link: bool,
    wide: bool,
}

impl Compact {
    /// `room` is left at the sides, and above and below.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, room: (f32, f32)) -> Self {
        let press = Press::new(id, label);
        Self { press, kind: Kind::Plain, room, size: None, dim: false, link: false, wide: false }
    }

    /// Without a frame.
    pub fn ghost(mut self) -> Self {
        self.kind = Kind::Ghost;
        self
    }

    /// As wide as its place.
    pub fn success(mut self) -> Self {
        self.kind = Kind::Success;
        self.wide = true;
        self
    }

    pub fn danger(mut self) -> Self {
        self.kind = Kind::Danger;
        self
    }

    /// Only as wide as its text.
    pub fn fit(mut self) -> Self {
        self.wide = false;
        self
    }

    /// Of the text; without it that of small texts.
    pub fn size(mut self, size: Pixels) -> Self {
        self.size = Some(size);
        self
    }

    /// Its text is paler until the mouse is on it.
    pub fn dim(mut self) -> Self {
        self.dim = true;
        self
    }

    /// It leads somewhere: paler, and with the accent under the mouse.
    pub fn link(mut self) -> Self {
        self.link = true;
        self.dim()
    }

    /// The keyboard has another way to do the same.
    pub fn mouse_only(mut self) -> Self {
        self.press.mouse_only = true;
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.press.tooltip = Some(text.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.press.disabled = disabled;
        self
    }

    pub fn on_click(mut self, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.press.on_click = Some(Box::new(on_click));
        self
    }
}

impl RenderOnce for Compact {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = tokens(cx);
        let none = gpui::transparent_black();
        let (disabled, label) = (self.press.disabled, self.press.label.clone());
        // At rest, under the mouse, and pressed.
        let (bg, border): ([Hsla; 3], [Hsla; 2]) = match self.kind {
            Kind::Plain => {
                ([tokens.btn_bg, tokens.btn_bg_hover, tokens.btn_bg_active], [tokens.border, tokens.accent])
            }
            Kind::Ghost => ([none, tokens.wash_white, tokens.wash_white], [none, none]),
            Kind::Success => (
                [tokens.btn_success_bg, tokens.btn_success_bg_hover, tokens.btn_success_bg_hover],
                [tokens.btn_success_border, tokens.green],
            ),
            Kind::Danger => ([none, tokens.wash_diff_del, tokens.wash_diff_del], [tokens.border, tokens.red]),
        };
        let text = match self.kind {
            _ if self.link => [tokens.fg_dim, tokens.accent],
            Kind::Success => [tokens.green, tokens.green],
            Kind::Danger => [tokens.red, tokens.red],
            Kind::Ghost => [tokens.fg_dim, tokens.fg],
            Kind::Plain => [if self.dim { tokens.fg_dim } else { tokens.fg }, tokens.fg],
        };
        self.press
            .element(1., tokens.radius_sm)
            .justify_center()
            .gap(px(6.))
            .px(px(self.room.0))
            .py(px(self.room.1))
            .border_1()
            .border_color(border[0])
            .rounded(tokens.radius_sm)
            .bg(bg[0])
            .text_color(text[0])
            .text_size(self.size.unwrap_or(tokens.text_sm))
            .whitespace_nowrap()
            .when(self.wide, |this| this.w_full())
            .when(self.kind == Kind::Success, |this| this.font_weight(tokens.medium))
            .hover(lit_when(!disabled, |style| style.bg(bg[1]).border_color(border[1]).text_color(text[1])))
            .when(!disabled, |this| this.active(|style| style.bg(bg[2])))
            .child(label)
    }
}
