//! The settings of the profile, on a page of their own.

mod ai;
mod edit;
mod general;
mod integrations;
mod interface_row;
mod parts;
mod profile;
mod remembered;
mod sign_in;
mod tools;

use gpui::{
    div, prelude::*, px, AnyView, App, ClickEvent, Context, Entity, FocusHandle, Focusable, Role,
    ScrollHandle, SharedString, Subscription, Window,
};
use gpui_base::{Scrollbar, TestSupportExt as _};
use gud_ui_core::history::SettingsTab;

use self::ai::AiTab;
use self::edit::EditTab;
use self::general::GeneralTab;
use self::integrations::IntegrationsTab;
use self::profile::ProfileTab;
use self::tools::ToolsTab;
pub use self::interface_row::interface_row;
use crate::app::{AppModel, Page};
use crate::shell::about;
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{in_sight, one_line, paragraph, room_for_bar, Icon, IconName, Press, SCROLLBAR};

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Whether the buttons that lead to them can be used.
pub const IS_THERE: bool = true;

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

const TABS: [(SettingsTab, IconName); 6] = [
    (SettingsTab::Profile, IconName::Person),
    (SettingsTab::General, IconName::Sliders),
    (SettingsTab::Edit, IconName::Pencil),
    (SettingsTab::Tools, IconName::Wrench),
    (SettingsTab::Ai, IconName::Sparkle),
    (SettingsTab::Integrations, IconName::Plug),
];

/// Made anew for every profile. Escape closes it, which the window sees to.
pub struct SettingsView {
    model: Entity<AppModel>,
    tab: SettingsTab,
    /// None while the settings cannot be read: what is not the user's must not
    /// be changed.
    shown: Option<AnyView>,
    exit: FocusHandle,
    scroll: ScrollHandle,
    has_bar: bool,
    _changes: Subscription,
}

fn made(tab: SettingsTab, window: &mut Window, cx: &mut App) -> AnyView {
    match tab {
        SettingsTab::Profile => cx.new(|cx| ProfileTab::new(window, cx)).into(),
        SettingsTab::General => cx.new(|cx| GeneralTab::new(window, cx)).into(),
        SettingsTab::Edit => cx.new(EditTab::new).into(),
        SettingsTab::Tools => cx.new(|cx| ToolsTab::new(window, cx)).into(),
        SettingsTab::Ai => cx.new(|cx| AiTab::new(window, cx)).into(),
        SettingsTab::Integrations => cx.new(|cx| IntegrationsTab::new(window, cx)).into(),
    }
}

impl SettingsView {
    pub fn new(tab: SettingsTab, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = AppModel::get(cx);
        let changes = cx.observe_in(&model, window, |this, _, window, cx| {
            this.fill(window, cx);
            cx.notify();
        });
        let mut this = Self {
            model,
            tab,
            shown: None,
            exit: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            has_bar: false,
            _changes: changes,
        };
        this.fill(window, cx);
        this
    }

    fn fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_there = self.model.read(cx).has_settings();
        if is_there != self.shown.is_some() {
            self.shown = is_there.then(|| made(self.tab, window, cx));
        }
    }

    /// Another tab of it, chosen here or from elsewhere.
    pub fn show(&mut self, tab: SettingsTab, window: &mut Window, cx: &mut Context<Self>) {
        if tab != self.tab {
            (self.tab, self.shown) = (tab, None);
            self.scroll.set_offset(Default::default());
            self.fill(window, cx);
            cx.notify();
        }
    }

    fn nav(&self, name: &str, cx: &App) -> impl IntoElement {
        let tokens = tokens(cx);
        let item =
            |id: &'static str, icon: IconName, label: SharedString, is_shown: bool, focus, press: OnClick| {
                let mut item = Press::new(id, label.clone());
                (item.focus, item.on_click) = (focus, Some(press));
                item.tooltip = (id == "exit-settings").then(|| cx.t("settings.closeTitle"));
                item.element(1., tokens.radius_sm)
                    .w_full()
                    .gap(px(9.))
                    .px(px(11.))
                    .py(px(8.))
                    .rounded(tokens.radius_sm)
                    .text_size(tokens.text_md)
                    .map(|this| match is_shown {
                        true => this.bg(tokens.wash_selected).aria_selected(true),
                        false => this.hover(|style| style.bg(tokens.wash_row)),
                    })
                    .child(Icon::new(icon).size(px(14.)).colour(tokens.fg_dim))
                    .child(div().flex_1().min_w_0().child(label))
            };
        let exit = |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            AppModel::get(cx).update(cx, |model, cx| model.close_settings(cx));
        };
        let about = |_: &ClickEvent, window: &mut Window, cx: &mut App| about::open(window, cx);
        let tabs = TABS.map(|(tab, icon)| {
            let press = Box::new(move |_: &ClickEvent, _: &mut Window, cx: &mut App| open(tab, cx));
            let key = title(tab);
            item(key, icon, cx.t(key), tab == self.tab, None, press)
        });
        div()
            .id("settings-nav")
            .test_support()
            .role(Role::Navigation)
            .aria_label(cx.t("repoHeader.settingsTitle"))
            .flex_none()
            .w(px(230.))
            .h_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(10.))
            .py(px(12.))
            .bg(tokens.bg_alt)
            .border_r_1()
            .border_color(tokens.border)
            .child(item(
                "exit-settings",
                IconName::Back,
                cx.t("settings.exit"),
                false,
                Some(self.exit.clone()),
                Box::new(exit),
            ))
            .child(
                paragraph(texts(cx).with("profiles.settingsOf", &[("name", &name)]))
                    .mt(px(12.))
                    .mx(px(10.))
                    .mb(px(6.))
                    .text_size(tokens.text_sm)
                    .text_color(tokens.fg_faint),
            )
            .children(tabs)
            .child(div().flex_1())
            .child(item("about", IconName::Info, cx.t("about.settings"), false, None, Box::new(about)))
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
        let name = one_line(self.model.read(cx).profile().map_or("", |profile| &profile.name));
        let applies = div()
            .flex()
            .items_center()
            .gap(px(7.))
            .mb(px(22.))
            .text_color(tokens.fg_dim)
            .child(Icon::new(IconName::Person).size(px(13.)))
            .child(paragraph(texts(cx).with("profiles.appliesTo", &[("name", &name)])));
        let title = cx.t(title(self.tab));
        let heading = div()
            .id("title")
            .role(Role::Heading)
            .aria_label(title.clone())
            .mb(px(6.))
            .text_size(px(20.))
            .font_weight(tokens.semibold)
            .child(title);
        let body = div()
            .id("settings-body")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .pt(px(22.))
            .pb(px(48.))
            .pl(px(32.))
            .pr(px(32.) + if self.has_bar { SCROLLBAR } else { px(0.) })
            .child(div().max_w(px(720.)).child(heading).child(applies).children(self.shown.clone()));
        let scroll = self.scroll.clone();
        let look = room_for_bar(
            self.has_bar,
            move |_, _| scroll.max_offset().y > px(0.),
            |this, bar| this.has_bar = bar,
            cx,
        );
        div()
            .id("settings-view")
            .test_support()
            .role(Role::Region)
            .aria_label(cx.t("repoHeader.settingsTitle"))
            .size_full()
            .flex()
            .bg(tokens.bg)
            .child(self.nav(&name, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(body)
                    .child(look)
                    .child(in_sight(&self.scroll))
                    .child(Scrollbar::vertical(&self.scroll)),
            )
    }
}
