//! Whose workspace this is, its open repositories, and what belongs to the
//! whole program.

mod drag;

use std::collections::HashMap;

use gpui::{
    div, prelude::*, px, App, ClickEvent, Context, Entity, FocusHandle, KeyDownEvent, MouseButton, Pixels,
    Point, Role, ScrollHandle, SharedString, Subscription, Window,
};
use gpui_base::TestSupportExt as _;
use gud_app::external::ExternalTarget;
use gud_ui_core::history::SettingsTab;
use gud_ui_core::tabs::repo_name;

use self::drag::{Drag, Dragged};
use super::bell::Bell;
use super::profile_menu;
use super::repo_dialog::{self, Tab};
use crate::app::{actions, AppModel, Page};
use crate::overlay::{self, Menu, MenuItem};
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    is_ringed, lit_when, steady, tooltip, Anchor, Icon, IconButton, IconName, Press, Spinner, Tool,
};
use crate::{focus, settings};

pub struct TopBar {
    model: Entity<AppModel>,
    bell: Entity<Bell>,
    profile: Anchor,
    is_profile_open: bool,
    strip: ScrollHandle,
    /// Of each tab, by its path.
    focus: HashMap<String, FocusHandle>,
    /// What the strip was scrolled for.
    shown: (Option<String>, usize),
    /// The paths of the tabs, as the strip knows their places.
    drawn: Vec<String>,
    drag: Option<Drag>,
    _changes: [Subscription; 2],
}

/// What a tab shows.
struct Shown {
    path: String,
    label: SharedString,
    /// The folder it is in, when another tab has the same name.
    twin: Option<SharedString>,
    title: SharedString,
    is_under: bool,
    is_active: bool,
    is_missing: bool,
    /// It is on its way to another place, or goes along.
    is_dragged: bool,
    busy: Option<SharedString>,
    changes: usize,
}

impl TopBar {
    pub fn new(
        model: &Entity<AppModel>,
        bell: Entity<Bell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            model: model.clone(),
            bell,
            profile: Anchor::default(),
            is_profile_open: false,
            strip: ScrollHandle::new(),
            focus: HashMap::new(),
            shown: (None, 0),
            drawn: Vec::new(),
            drag: None,
            _changes: [
                cx.observe_in(model, window, |this, _, window, cx| {
                    this.check_drag(window, cx);
                    cx.notify();
                }),
                cx.observe_window_activation(window, |this, window, cx| {
                    if !window.is_window_active() {
                        this.give_up(window, cx);
                    }
                }),
            ],
        }
    }

    fn tabs(&self, dragged: &[String], cx: &App) -> Vec<Shown> {
        let model = self.model.read(cx);
        let (tabs, texts) = (model.tabs(), texts(cx));
        // A page belongs to none of them.
        let front = tabs.active().filter(|_| model.page() == Page::Repositories);
        let shown = tabs.tabs().iter().map(|tab| {
            let label = tabs.label(&tab.path);
            let is_twin =
                tabs.tabs().iter().any(|other| other.path != tab.path && tabs.label(&other.path) == label);
            let folder = tab.path.trim_end_matches(['/', '\\']).rfind(['/', '\\']);
            let twin = folder.filter(|_| is_twin).and_then(|end| tab.path.get(..end)).map(repo_name);
            let parent = tab.parent.as_ref().filter(|parent| tabs.get(parent).is_some());
            let title = match parent {
                Some(parent) => {
                    let of = texts.with("repoTabs.submoduleOf", &[("name", &tabs.label(parent))]);
                    format!("{of}\n{}", tab.path)
                }
                None => tab.path.clone(),
            };
            let repo = model.repo(&tab.path).map(|repo| repo.read(cx));
            let operation = repo.and_then(|repo| repo.doing()).map(|(operation, _)| operation);
            Shown {
                label: label.into(),
                twin: twin.map(|folder| folder.to_owned().into()),
                title: title.into(),
                is_under: parent.is_some(),
                is_active: front == Some(&tab.path),
                is_missing: tabs.is_missing(&tab.path),
                is_dragged: dragged.contains(&tab.path),
                busy: operation.map(|operation| operation.title().text(&texts).into()),
                changes: model.changes(&tab.path),
                path: tab.path.clone(),
            }
        });
        shown.collect()
    }

    fn open_menu(&self, path: &str, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let model = self.model.read(cx);
        let is_favorite = model.library().favorites.iter().any(|favorite| favorite == path);
        let is_alone = model.tabs().tabs().len() < 2;
        let [is_first, is_last] = [true, false].map(|back| model.tabs().step(path, back).is_none());
        let on = |act: fn(&str, &mut Window, &mut App)| {
            let path = path.to_owned();
            move |window: &mut Window, cx: &mut App| act(&path, window, cx)
        };
        let star = if is_favorite { cx.t("mgmt.unstarTitle") } else { cx.t("mgmt.starTitle") };
        let (this, path_of) = (self.model.clone(), path.to_owned());
        let mut items = vec![
            MenuItem::new(cx.t("menu.setAlias"), on(actions::set_alias)),
            MenuItem::new(star, move |_, cx| {
                this.update(cx, |model, cx| model.set_favorite(&path_of, !is_favorite, cx));
            }),
            MenuItem::new(
                cx.t("repoHeader.openExplorer"),
                on(|path, _, cx| actions::open_externally(path, ExternalTarget::Explorer, None, cx)),
            ),
            MenuItem::new(cx.t("menu.copyPath"), on(|path, _, cx| actions::copy(path, cx))),
        ];
        if !is_alone {
            let all =
                |fetching| move |window: &mut Window, cx: &mut App| actions::all_repos(fetching, window, cx);
            items.push(MenuItem::new(cx.t("mgmt.fetchAll"), all(true)).separated());
            items.push(MenuItem::new(cx.t("mgmt.pullAll"), all(false)));
            let bar = cx.entity();
            let step = |back| {
                let (bar, path) = (bar.clone(), path.to_owned());
                move |_: &mut Window, cx: &mut App| bar.update(cx, |bar, cx| bar.step_tab(&path, back, cx))
            };
            let left = MenuItem::new(cx.t("menu.moveTabLeft"), step(true));
            items.push(left.disabled(is_first).separated());
            items.push(MenuItem::new(cx.t("menu.moveTabRight"), step(false)).disabled(is_last));
        }
        let close = on(|path, _, cx| AppModel::get(cx).update(cx, |model, cx| model.close(path, cx)));
        items.push(MenuItem::new(cx.t("menu.closeTab"), close).separated());
        if !is_alone {
            let others =
                on(|path, _, cx| AppModel::get(cx).update(cx, |model, cx| model.close_others(path, cx)));
            items.push(MenuItem::new(cx.t("menu.closeOtherTabs"), others));
        }
        window.defer(cx, move |window, cx| {
            overlay::open_menu(Menu::new(at, items), window, cx);
        });
    }

    /// Moves a tab past one neighbour, and into sight.
    fn step_tab(&mut self, path: &str, back: bool, cx: &mut Context<Self>) {
        let Some(gap) = self.model.read(cx).tabs().step(path, back) else { return };
        self.model.update(cx, |model, cx| model.move_tab(path, gap, cx));
        let tabs = self.model.read(cx).tabs().tabs();
        if let Some(at) = tabs.iter().position(|tab| tab.path == path) {
            self.strip.scroll_to_item(at);
        }
    }

    /// The same for the tab that shows the keyboard, else for the one in front.
    pub(super) fn step(&mut self, back: bool, window: &Window, cx: &mut Context<Self>) {
        let focused = self.focus.iter().find(|(_, focus)| is_ringed(focus, window, cx));
        let model = self.model.read(cx);
        let active = model.tabs().active().filter(|_| model.page() == Page::Repositories);
        if let Some(path) = focused.map(|(path, _)| path.as_str()).or(active).map(str::to_owned) {
            self.step_tab(&path, back, cx);
        }
    }

    fn on_key(&mut self, at: usize, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let path =
            |this: &Self, at: usize| this.model.read(cx).tabs().tabs().get(at).map(|tab| tab.path.clone());
        let Some(here) = path(self, at) else { return };
        let keystroke = &event.keystroke;
        let neighbour = match keystroke.key.as_str() {
            _ if keystroke.modifiers.control || keystroke.modifiers.alt => return,
            "delete" => {
                self.model.update(cx, |model, cx| model.close(&here, cx));
                None
            }
            "right" => path(self, at + 1),
            "left" => at.checked_sub(1).and_then(|at| path(self, at)),
            key if key == "menu" || (key == "f10" && keystroke.modifiers.shift) => {
                if let Some(bounds) = self.strip.bounds_for_item(at) {
                    self.open_menu(&here, bounds.bottom_left() + self.strip.offset(), window, cx);
                }
                None
            }
            _ => return,
        };
        cx.stop_propagation();
        if let Some(focus) = neighbour.and_then(|path| self.focus.get(&path).cloned()) {
            focus.focus(window, cx);
        }
    }

    fn tab(
        &mut self,
        at: usize,
        shown: Shown,
        is_before_under: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tokens = tokens(cx);
        let focus = self.focus.entry(shown.path.clone()).or_insert_with(|| cx.focus_handle()).clone();
        let ringed = is_ringed(&focus, window, cx);
        let Shown { path, label, twin, title, is_under, is_active, is_missing, is_dragged, busy, changes } =
            shown;
        let group = SharedString::from(format!("tab-{path}"));

        let model = self.model.clone();
        let closing = path.clone();
        let mut close = Press::new("close", cx.t("repoTabs.closeTitle"));
        close.tooltip = Some(close.label.clone());
        close.on_click = Some(Box::new(move |_, _, cx| {
            cx.stop_propagation();
            model.update(cx, |model, cx| model.close(&closing, cx));
        }));
        // Reached with Delete on the tab, not with Tab.
        close.mouse_only = true;
        let close = close
            .element(0., tokens.radius_sm)
            .p(px(3.))
            .rounded(tokens.radius_sm)
            .text_color(tokens.fg_dim)
            .when(!is_active, |this| this.opacity(0.).group_hover(group.clone(), |style| style.opacity(1.)))
            .hover(|style| style.bg(tokens.btn_bg_hover))
            // Who presses this does not take the tab away.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(Icon::new(IconName::Cross).size(px(10.)));

        let count = match busy {
            Some(busy) => Some(
                div().id("busy").tooltip(tooltip(busy)).child(Spinner::new("spinner")).into_any_element(),
            ),
            None if changes > 0 => {
                let about = texts(cx).with("repoTabs.nChanges", &[("n", &changes)]);
                let count = div()
                    .id("changes")
                    .tooltip(tooltip(about))
                    .flex_none()
                    .min_w(px(17.))
                    .px(px(5.))
                    .rounded(tokens.radius_pill)
                    .bg(tokens.bg_raised)
                    .text_color(tokens.amber)
                    .text_size(tokens.text_xs)
                    .line_height(px(16.))
                    .text_center()
                    .child(changes.to_string());
                Some(count.into_any_element())
            }
            None => None,
        };

        let border = tokens.border;
        let edge = || div().absolute().top_0().bottom_0().w(px(1.)).border_l_1().border_color(border);
        let dragged = Dragged { path: path.clone(), label: label.clone() };
        let (opened, bar) = (path.clone(), cx.weak_entity());
        div()
            .id(SharedString::from(path.clone()))
            .test_support()
            .role(Role::Tab)
            .aria_label(label.clone())
            .aria_selected(is_active)
            .track_focus(&focus.tab_stop(true))
            .group(group)
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .h_full()
            .max_w(px(230.))
            .gap(px(7.))
            .pl(px(if is_under { 9. } else { 13. } + if at == 0 { 1. } else { 0. }))
            .pr(px(7.))
            .pb(px(2.))
            .cursor_pointer()
            .text_color(if is_active { tokens.fg } else { tokens.fg_dim })
            .when(is_under, |this| this.bg(tokens.bg_alt))
            .when(is_active, |this| this.bg(tokens.bg))
            .hover(lit_when(!is_active, |style| style.bg(tokens.wash_white).text_color(tokens.fg)))
            .when(is_missing, |this| this.opacity(0.55))
            .when(is_dragged, |this| this.opacity(0.45))
            .tooltip(tooltip(title))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.model.update(cx, |model, cx| model.open(&opened, cx));
            }))
            .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.is_middle_click() {
                    this.model.update(cx, |model, cx| model.close(&path, cx));
                } else if event.is_right_click() {
                    this.open_menu(&path, event.position(), window, cx);
                }
            }))
            .on_key_down(cx.listener(move |this, event, window, cx| this.on_key(at, event, window, cx)))
            .on_drag(dragged, move |dragged, grabbed, window, cx| dragged.pick_up(&bar, grabbed, window, cx))
            .child(steady())
            .children(is_under.then(|| Icon::new(IconName::Submodule).size(px(13.)).colour(tokens.accent)))
            .child(
                div().min_w_0().flex().gap(px(4.)).child(div().min_w_0().truncate().child(label)).children(
                    twin.map(|folder| div().min_w_0().truncate().text_color(tokens.fg_dim).child(folder)),
                ),
            )
            .children(count)
            .child(close)
            .when(at == 0, |this| this.child(edge().left_0()))
            .child(edge().right_0().when(is_before_under, |this| this.border_dashed()))
            .when(is_active, |this| {
                this.child(div().absolute().left_0().right_0().bottom_0().h(px(2.)).bg(tokens.accent))
            })
            .when(ringed, |this| {
                this.child(div().absolute().inset_0().border_2().border_color(tokens.accent))
            })
    }

    fn open_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_profile_open {
            return overlay::close_menu_later(window, cx);
        }
        let items = profile_menu::items(&self.model, cx);
        self.is_profile_open = true;
        cx.notify();
        let this = cx.weak_entity();
        let closed = move |_: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.is_profile_open = false;
                cx.notify();
            });
        };
        let below = self.profile.bounds();
        window.defer(cx, move |window, cx| actions::open_menu_below(below, items, closed, window, cx));
    }

    fn switcher(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let model = self.model.read(cx);
        let is_switching = model.is_switching();
        let profile = model.profile()?;
        let (name, badge) = (SharedString::from(profile.name.clone()), profile_menu::badge(profile, cx));
        let tokens = tokens(cx);
        let mut press = Press::new("profile", name.clone());
        press.tooltip = Some(cx.t("profiles.switchTitle"));
        press.disabled = is_switching;
        press.on_click = Some(Box::new(cx.listener(|this, _, window, cx| this.open_profiles(window, cx))));
        let arrow = match is_switching {
            true => Spinner::new("switching").into_any_element(),
            false => Icon::new(IconName::Down).size(px(11.)).colour(tokens.fg_dim).into_any_element(),
        };
        let button = press
            .element(1., tokens.radius_sm)
            .aria_expanded(self.is_profile_open)
            .h(px(28.))
            .gap(px(7.))
            .pl(px(5.))
            .pr(px(8.))
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(tokens.radius_sm)
            .text_size(tokens.text_md)
            .text_color(tokens.fg)
            .hover(|style| style.bg(tokens.wash_white))
            .child(badge)
            .child(div().max_w(px(140.)).truncate().font_weight(tokens.medium).child(name))
            .child(arrow);
        Some(self.profile.around(button))
    }
}

impl Render for TopBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let (dragged, line) = self.drawn_drag(window, cx);
        let tabs = self.tabs(&dragged, cx);
        self.drawn = tabs.iter().map(|tab| tab.path.clone()).collect();
        let active = tabs.iter().position(|tab| tab.is_active);
        self.focus.retain(|path, _| tabs.iter().any(|tab| tab.path == *path));
        let shown = (active.and_then(|at| tabs.get(at)).map(|tab| tab.path.clone()), tabs.len());
        if shown != self.shown {
            if let Some(active) = active {
                self.strip.scroll_to_item(active);
            }
            self.shown = shown;
        }
        let under: Vec<bool> = tabs.iter().skip(1).map(|tab| tab.is_under).chain([false]).collect();
        let tabs: Vec<_> = tabs
            .into_iter()
            .zip(under)
            .enumerate()
            .map(|(at, (tab, under))| self.tab(at, tab, under, window, cx))
            .collect();
        let home = self.model.clone();
        let model = self.model.read(cx);
        let page = model.page();
        let is_home = active.is_none() && page == Page::Repositories;
        let has_tabs = !model.tabs().tabs().is_empty();
        let in_settings = matches!(page, Page::Settings(_));
        // Pressed again, each leads back to where it came from.
        let to_focus = if page == Page::Focus { Page::Repositories } else { Page::Focus };
        let (focus_of, settings_of) = (self.model.clone(), self.model.clone());
        div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .bg(tokens.bg_chrome)
            .border_b_1()
            .border_color(tokens.border)
            .on_drop(cx.listener(|this, dragged: &Dragged, window, cx| {
                this.drop_tab(&dragged.path, window, cx);
            }))
            .children(self.switcher(cx))
            .child(
                div()
                    .flex_none()
                    .rounded(tokens.radius_sm)
                    // Under the mouse there is only the grey of the button.
                    .when(is_home, |this| {
                        this.bg(tokens.wash_active).hover(|style| style.bg(gpui::transparent_black()))
                    })
                    .child(
                        IconButton::new("home", IconName::Home, cx.t("welcome.heading"))
                            .pressed(is_home)
                            .on_click(move |_, _, cx| home.update(cx, |model, cx| model.go_home(cx))),
                    ),
            )
            .child(
                div()
                    .id("tab-strip")
                    .test_support()
                    .relative()
                    .h_full()
                    .min_w_0()
                    .flex()
                    .child(
                        div()
                            .id("tabs")
                            .role(Role::TabList)
                            .aria_label(cx.t("welcome.heading"))
                            .h_full()
                            .min_w_0()
                            .flex()
                            .overflow_x_scroll()
                            .track_scroll(&self.strip)
                            .children(tabs),
                    )
                    .children(line),
            )
            .child(
                IconButton::new("open", IconName::Plus, cx.t("repoDialog.open"))
                    .on_click(|_, window, cx| repo_dialog::open(Tab::Find, window, cx)),
            )
            .child(div().flex_1())
            .child(
                Tool::new("focus", IconName::Focus, cx.t("tabLabels.focus"))
                    .tooltip(cx.t("tabs.focusTitle"))
                    .pressed(page == Page::Focus)
                    .disabled(!focus::IS_THERE || !has_tabs)
                    .on_click(move |_, _, cx| {
                        focus_of.update(cx, |model, cx| model.show_page(to_focus, cx));
                    }),
            )
            .child(self.bell.clone())
            .child(
                IconButton::new("settings", IconName::Sliders, cx.t("repoHeader.settingsTitle"))
                    .pressed(in_settings)
                    .disabled(!settings::IS_THERE)
                    .on_click(move |_, _, cx| {
                        settings_of.update(cx, |model, cx| match in_settings {
                            true => model.close_settings(cx),
                            false => model.show_page(Page::Settings(SettingsTab::General), cx),
                        });
                    }),
            )
    }
}
