use gpui::{prelude::*, px, App, ElementId, FocusHandle, Role, SharedString, Toggled, Window};
use gpui_base::{A11yDisabledExt as _, TestSupportExt as _};

use super::press::{focus_of, is_ringed, ring, Shown};
use super::{Icon, IconName};
use crate::theme::tokens;

type OnChange = Box<dyn Fn(&bool, &mut Window, &mut App)>;

/// A box to tick, with its text, which can be clicked too.
#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    label: SharedString,
    checked: bool,
    disabled: bool,
    focus: Option<FocusHandle>,
    on_change: Option<OnChange>,
    shown: Shown,
}

impl Checkbox {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, checked: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            checked,
            disabled: false,
            focus: None,
            on_change: None,
            shown: Shown::Real,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// Told what it is to be from now on.
    pub fn on_change(mut self, on_change: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(on_change));
        self
    }

    pub fn shown(mut self, shown: Shown) -> Self {
        self.shown = shown;
        self
    }
}

impl RenderOnce for Checkbox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = tokens(cx);
        let focus = self.focus.unwrap_or_else(|| focus_of(&self.id, window, cx));
        let ringed = self.shown == Shown::Focused || (!self.disabled && is_ringed(&focus, window, cx));
        let checked = self.checked;
        let tick = gpui::div()
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(15.))
            .rounded(px(2.))
            .border_1()
            .border_color(if checked { tokens.accent } else { tokens.fg_faint })
            .bg(if checked { tokens.accent } else { tokens.bg_input })
            .when(checked, |this| {
                this.child(Icon::new(IconName::Check).size(px(13.)).colour(tokens.on_accent))
            })
            .when(ringed, |this| this.child(ring(1., px(2.), cx)));
        gpui::div()
            .id(self.id)
            .test_support()
            .role(Role::CheckBox)
            .aria_label(self.label.clone())
            .aria_toggled(if checked { Toggled::True } else { Toggled::False })
            .flex()
            .items_center()
            .gap(px(8.))
            .map(|this| {
                if self.disabled {
                    return this.opacity(0.55);
                }
                let this = this.track_focus(&focus.tab_stop(true)).cursor_pointer();
                match self.on_change {
                    Some(on_change) => this.on_click(move |event, window, cx| {
                        // Enter is for the form, as on the web page.
                        if !matches!(event, gpui::ClickEvent::Keyboard(key) if key.button == gpui::KeyboardButton::Enter) {
                            on_change(&!checked, window, cx);
                        }
                    }),
                    None => this,
                }
            })
            .child(tick)
            .child(gpui::div().min_w_0().child(self.label))
            .a11y_disabled(self.disabled)
    }
}
