//! The settings of the profile, on a page of their own.

use gpui::{div, prelude::*, px, App, Context, FocusHandle, Focusable, Role, Window};
use gpui_base::TestSupportExt as _;
use gud_ui_core::history::SettingsTab;

use crate::app::{AppModel, Page};
use crate::hosting::not_yet;
use crate::texts::Translate as _;
use crate::theme::tokens;
use crate::ui::{Button, IconName};

/// Whether the buttons that lead to them can be used.
pub const IS_THERE: bool = false;

/// Shows them, from wherever.
pub fn open(tab: SettingsTab, cx: &mut App) {
    AppModel::get(cx).update(cx, |model, cx| model.show_page(Page::Settings(tab), cx));
}

pub fn title(tab: SettingsTab) -> &'static str {
    match tab {
        SettingsTab::Profile => "profiles.tab",
        SettingsTab::General => "settings.tabGeneral",
        SettingsTab::Edit => "settings.tabEdit",
        SettingsTab::Tools => "settings.tabTools",
        SettingsTab::Ai => "settings.tabAi",
        SettingsTab::Integrations => "settings.tabIntegrations",
    }
}

/// Made anew for every profile. Escape closes it, which the window sees to.
pub struct SettingsView {
    tab: SettingsTab,
    exit: FocusHandle,
}

impl SettingsView {
    pub fn new(tab: SettingsTab, _: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { tab, exit: cx.focus_handle() }
    }

    /// Another tab of it, chosen here or from elsewhere.
    pub fn show(&mut self, tab: SettingsTab, _: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        cx.notify();
    }
}

/// What has the keyboard when the page opens: the way out.
impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.exit.clone()
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let exit = Button::new("exit-settings", cx.t("settings.exit"))
            .icon(IconName::Back)
            .tooltip(cx.t("settings.closeTitle"))
            .track_focus(&self.exit)
            .on_click(|_, _, cx| AppModel::get(cx).update(cx, |model, cx| model.close_settings(cx)));
        let nav = div().flex_none().w(px(230.)).h_full().px(px(10.)).py(px(12.)).bg(tokens.bg_alt);
        let body = div().flex_1().min_w_0().h_full().pt(px(22.)).px(px(32.));
        let title = div().text_size(px(20.)).font_weight(tokens.semibold).child(cx.t(title(self.tab)));
        div()
            .id("settings-view")
            .test_support()
            .role(Role::Region)
            .aria_label(cx.t("repoHeader.settingsTitle"))
            .size_full()
            .flex()
            .child(nav.border_r_1().border_color(tokens.border).child(exit))
            .child(body.child(title).child(not_yet(IconName::Sliders)))
    }
}
