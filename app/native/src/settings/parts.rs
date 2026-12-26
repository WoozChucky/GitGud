//! What the tabs of the settings are made of.

use std::rc::Rc;

use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Div, ElementId, Entity, Focusable as _, Hsla, Role,
    SharedString, Subscription, Window,
};
use gpui_base::TestSupportExt as _;
use gud_store::UiSettings;

use crate::app::{settings, AppModel};
use crate::texts::Words;
use crate::theme::tokens;
use crate::ui::{
    capital, one_line, tooltip, Checkbox, Icon, IconName, Saved, Select, SelectEvent, SelectOption,
    SettingRow, SettingText,
};

pub fn change(change: impl FnOnce(&mut UiSettings), cx: &mut App) {
    AppModel::get(cx).update(cx, |model, cx| model.change_settings(change, cx));
}

/// The same for a text, which is told how it ended.
pub fn save(change: impl FnOnce(&mut UiSettings), cx: &mut App) -> Saved {
    AppModel::get(cx).update(cx, |model, cx| model.save_settings(change, cx))
}

/// Nothing typed means the usual one.
pub fn or_none(text: String) -> Option<String> {
    Some(text).filter(|text| !text.is_empty())
}

type Now<T> = Rc<dyn Fn(&App) -> T>;

/// One of several options. What they are and which it is now is looked up
/// again whenever something has changed, also the language.
pub struct Choice {
    label: Words,
    pub select: Entity<Select>,
    now: Now<(Vec<SelectOption>, SharedString)>,
    _chosen: Subscription,
}

impl Choice {
    pub fn new<V: 'static>(
        label: Words,
        now: impl Fn(&App) -> (Vec<SelectOption>, SharedString) + 'static,
        choose: impl Fn(&mut V, SharedString, &mut Window, &mut Context<V>) + 'static,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let (options, value) = now(cx);
        let select = cx.new(|cx| Select::new(label.clone(), options, &value, cx).fill());
        let chosen = cx.subscribe_in(&select, window, move |this, select, _: &SelectEvent, window, cx| {
            choose(this, select.read(cx).value(), window, cx);
        });
        Self { label, select, now: Rc::new(now), _chosen: chosen }
    }

    pub fn follow(&self, cx: &mut App) {
        let (options, value) = (self.now)(cx);
        self.select.update(cx, |select, cx| select.set_options(options, &value, cx));
    }

    pub fn row(&self, cx: &App) -> SettingRow {
        let row = SettingRow::new(self.label.get(cx)).is_for(&self.select.focus_handle(cx));
        row.child(self.select.clone())
    }
}

/// A text that shows what is stored now.
pub struct Line {
    label: Words,
    pub field: Entity<SettingText>,
    now: Now<SharedString>,
}

impl Line {
    pub fn new<V: 'static>(
        label: Words,
        now: impl Fn(&App) -> SharedString + 'static,
        save: impl Fn(String, &mut App) -> Saved + 'static,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let value = now(cx);
        let field = cx.new(|cx| SettingText::new(label.clone(), value, save, window, cx));
        Self { label, field, now: Rc::new(now) }
    }

    /// With several lines.
    pub fn area<V: 'static>(
        label: Words,
        now: impl Fn(&App) -> SharedString + 'static,
        save: impl Fn(String, &mut App) -> Saved + 'static,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let value = now(cx);
        let field = cx.new(|cx| SettingText::area(label.clone(), value, save, window, cx));
        Self { label, field, now: Rc::new(now) }
    }

    /// Of the settings of the interface. Without a text the usual one counts.
    pub fn setting<V: 'static>(
        label: Words,
        of: fn(&mut UiSettings) -> &mut Option<String>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let now = move |cx: &App| {
            let value = of(&mut UiSettings::clone(&settings(cx))).take();
            value.unwrap_or_default().into()
        };
        Self::new(label, now, move |text, cx| save(|ui| *of(ui) = or_none(text), cx), window, cx)
    }

    pub fn placeholder(self, text: impl Into<Words>, window: &mut Window, cx: &mut App) -> Self {
        self.field.update(cx, |field, cx| field.set_placeholder(text, window, cx));
        self
    }

    pub fn required(self, cx: &mut App) -> Self {
        self.field.update(cx, |field, _| field.set_required(true));
        self
    }

    pub fn follow(&self, window: &mut Window, cx: &mut App) {
        let value = (self.now)(cx);
        self.field.update(cx, |field, cx| field.set(value, window, cx));
    }

    /// Tries again what could not be saved.
    pub fn save(&self, window: &mut Window, cx: &mut App) {
        self.field.update(cx, |field, cx| field.save(window, cx));
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.field.focus_handle(cx).focus(window, cx);
    }

    pub fn row(&self, cx: &App) -> SettingRow {
        self.row_as(self.label.get(cx), cx)
    }

    /// Where another word is enough beside it.
    pub fn row_as(&self, label: SharedString, cx: &App) -> SettingRow {
        SettingRow::new(label).is_for(&self.field.focus_handle(cx)).child(self.field.clone())
    }
}

/// A setting that is on or off, below the others and not beside its name.
pub fn check(
    id: impl Into<ElementId>,
    label: SharedString,
    is_on: bool,
    set: fn(&mut UiSettings, bool),
) -> impl IntoElement {
    let check = Checkbox::new(id, capital(&label), is_on);
    div().py(px(6.)).child(check.on_change(move |on, _, cx| change(|ui| set(ui, *on), cx)))
}

/// Buttons below what they belong to.
pub fn buttons() -> Div {
    div().flex().flex_wrap().items_center().gap(px(8.)).mt(px(8.))
}

/// Something with a name, what there is to say about it, and buttons at its end,
/// which are the children.
pub fn card(
    id: ElementId,
    picture: Option<AnyElement>,
    name: &str,
    about: &[(SharedString, Hsla)],
    cx: &App,
) -> impl ParentElement + IntoElement + use<> {
    let tokens = tokens(cx);
    let said: Vec<_> = about.iter().map(|(text, _)| text.as_ref()).collect();
    let lines = about.iter().enumerate().map(|(at, (text, colour))| {
        // Only the last one can be long.
        let is_last = at + 1 == about.len();
        let tip = tooltip(text.trim_start_matches(['\u{a0}', '·', ' ']).to_owned());
        let text = div().id(("about", at)).text_color(*colour).child(text.clone());
        let text = if is_last { text.tooltip(tip) } else { text };
        if is_last {
            text.min_w_0().truncate()
        } else {
            text.flex_none()
        }
    });
    let main = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .id("name")
                .truncate()
                .font_weight(gpui::FontWeight::BOLD)
                .tooltip(tooltip(one_line(name)))
                .child(one_line(name)),
        )
        .child(div().flex().text_size(tokens.text_md).children(lines));
    div()
        .id(id)
        .test_support()
        .role(Role::Group)
        .aria_label(one_line(name))
        .aria_description(said.concat())
        .flex()
        .items_center()
        .gap(px(10.))
        .mb(px(8.))
        .px(px(12.))
        .py(px(10.))
        .bg(tokens.bg_alt)
        .border_1()
        .border_color(tokens.border)
        .rounded(tokens.radius_md)
        .children(picture)
        .child(main)
}

pub fn card_icon(icon: IconName, cx: &App) -> AnyElement {
    Icon::new(icon).size(px(18.)).colour(tokens(cx).fg_dim).into_any_element()
}
