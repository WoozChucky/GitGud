//! What is around the views: the bar at the top with the tabs, the panes of a
//! repository, the start page, the status line, and the questions of Git.
//!
//! The views themselves are in folders of their own, one for each: `graph`,
//! `code`, `changes`, `composer`, `sidebar` and `terminal`. This one only makes
//! them and gives them their place.

pub(crate) mod about;
mod account_repos;
mod bell;
pub(crate) mod clone;
mod guard;
mod home;
mod keys;
mod parts;
pub(crate) mod profile_menu;
mod prompts;
pub(crate) mod repo_dialog;
mod repo_view;
mod right_pane;
mod shortcuts;
mod status_bar;
mod toolbar;
mod top_bar;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{
    div, prelude::*, px, App, Context, Entity, EntityId, FocusHandle, Focusable, StyleRefinement,
    Subscription, Window, WindowVisibility,
};
use gud_ui_core::Save;
use serde_json::json;

use bell::Bell;
use home::Home;
use prompts::Prompts;
use repo_view::{filling, Panes, RepoView};
use status_bar::{OutputPanel, StatusBar};
use top_bar::TopBar;

use crate::app::{AppModel, Page};
use crate::focus::FocusView;
use crate::frame;
use crate::memory;
use crate::overlay;
use crate::settings::SettingsView;
use crate::ui::{kept, PaneSize, PaneSizeEvent, Side};

pub(crate) use guard::Guard;
pub(crate) use keys::is_never_for_a_shell;
#[cfg(test)]
pub(crate) use keys::opens_terminal;
pub use parts::{pane_head, pane_title};
pub use right_pane::view_toggle;

/// Before the first window: the keys of this folder and of the views in it.
pub fn init(cx: &mut App) {
    home::init(cx);
    crate::graph::init(cx);
    crate::changes::init(cx);
    crate::merge::init(cx);
    crate::composer::init(cx);
    crate::code::init(cx);
    crate::terminal::init(cx);
    crate::sidebar::init(cx);
}

/// A page above the repositories, which stay as they are behind it.
#[derive(Clone)]
enum Above {
    Settings {
        view: Entity<Guard<SettingsView>>,
        /// Whose they are.
        profile: Option<String>,
    },
    Focus(Entity<Guard<FocusView>>),
}

impl Above {
    fn focus(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Settings { view, .. } => view.focus_handle(cx),
            Self::Focus(view) => view.focus_handle(cx),
        }
    }

    fn drawn(&self, window: &Window) -> gpui::AnyElement {
        match self {
            Self::Settings { view, .. } => kept(view, filling(), window),
            Self::Focus(view) => kept(view, filling(), window),
        }
    }
}

/// How long before its first focus the window can have begun to read.
const COMING: Duration = Duration::from_secs(1);

pub struct Shell {
    model: Entity<AppModel>,
    focus: FocusHandle,
    bell: Entity<Bell>,
    top_bar: Entity<TopBar>,
    status_bar: Entity<StatusBar>,
    output: Option<Entity<OutputPanel>>,
    /// Made anew each time, so that nothing typed there comes back.
    home: Option<Entity<Home>>,
    /// Of every tab that was in front once, by its repository.
    views: HashMap<EntityId, Entity<RepoView>>,
    /// The repository in front.
    shown: Option<EntityId>,
    page: Page,
    /// While [`Self::page`] is one.
    above: Option<Above>,
    /// Around it.
    above_focus: FocusHandle,
    /// What had the keyboard before.
    before: Option<FocusHandle>,
    panes: Panes,
    _prompts: Entity<Prompts>,
    _changes: Vec<Subscription>,
}

/// The width of a pane, as it was left.
fn pane(
    side: Side,
    key: &'static str,
    (initial, min, max): (f32, f32, f32),
    kept: &mut Vec<Subscription>,
    cx: &mut Context<Shell>,
) -> Entity<PaneSize> {
    let remembered = memory::get(key, cx).and_then(|size| size.as_f64()).map(|size| size as f32);
    let size = cx.new(|_| PaneSize::new(side, remembered, initial, min, max));
    kept.push(cx.subscribe(&size, move |_, _, PaneSizeEvent(size), cx| {
        memory::set(Save { key: key.to_owned(), value: json!(size) }, cx);
    }));
    size
}

impl Shell {
    pub fn new(model: &Entity<AppModel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut is_first = true;
        let mut changes = vec![
            cx.observe_in(model, window, |this, _, window, cx| this.update(window, cx)),
            cx.observe_window_activation(window, move |this, window, cx| {
                if window.is_window_active() {
                    // Anything can have happened, but not while the window was
                    // just coming: then its repository is being read already.
                    let before = if std::mem::take(&mut is_first) { COMING } else { Duration::ZERO };
                    let now = Instant::now();
                    let changed = now.checked_sub(before).unwrap_or(now);
                    this.model.update(cx, |model, cx| {
                        model.refresh_active_for(changed, cx);
                        model.look(cx);
                    });
                }
            }),
            cx.observe_window_visibility(window, |this, visibility, _, cx| {
                let visible = matches!(visibility, WindowVisibility::Visible);
                this.model.update(cx, |model, cx| model.set_visible(visible, cx));
            }),
        ];
        let panes = Panes {
            left: pane(Side::Left, "gg.split.l", (260., 180., 480.), &mut changes, cx),
            right: pane(Side::Right, "gg.split.r", (420., 300., 720.), &mut changes, cx),
        };
        let bell = cx.new(Bell::new);
        let mut this = Self {
            model: model.clone(),
            focus: cx.focus_handle(),
            top_bar: cx.new(|cx| TopBar::new(model, bell.clone(), window, cx)),
            bell,
            status_bar: cx.new(|cx| StatusBar::new(model, cx)),
            output: None,
            home: None,
            views: HashMap::new(),
            shown: None,
            page: Page::default(),
            above: None,
            above_focus: cx.focus_handle(),
            before: None,
            panes,
            _prompts: cx.new(|cx| Prompts::new(window, cx)),
            _changes: changes,
        };
        this.update(window, cx);
        this
    }

    /// Makes and drops what is shown, so that drawing only draws.
    fn update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let model = self.model.clone();
        let state = model.read(cx);
        let active = state.active().cloned();
        let is_ready = state.is_ready();
        let is_log_open = state.is_log_open() && state.log().is_some();
        let open: Vec<EntityId> = {
            let tabs = state.tabs().tabs().iter();
            tabs.filter_map(|tab| state.repo(&tab.path)).map(|repo| repo.entity_id()).collect()
        };
        let had = self.views.len();
        self.views.retain(|id, _| open.contains(id));
        let mut changed = self.views.len() != had;
        match &active {
            Some(repo) => {
                changed |= self.home.take().is_some();
                if !self.views.contains_key(&repo.entity_id()) {
                    let panes = self.panes.clone();
                    let view = cx.new(|cx| RepoView::new(repo, panes, window, cx));
                    self.views.insert(repo.entity_id(), view);
                    changed = true;
                }
            }
            None if self.home.is_none() && is_ready => {
                self.home = Some(cx.new(|cx| Home::new(window, cx)));
                changed = true;
            }
            None => {}
        }
        if is_log_open != self.output.is_some() {
            self.output = is_log_open.then(|| cx.new(|cx| OutputPanel::new(&model, window, cx)));
            changed = true;
        }
        let shown = active.map(|repo| repo.entity_id());
        if shown != self.shown {
            self.shown = shown;
            changed = true;
        }
        changed |= self.update_page(window, cx);
        // Each part watches for itself what else there is to see.
        if changed {
            cx.notify();
        }
    }

    /// Whether another page is shown than before, or none.
    fn update_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let model = self.model.read(cx);
        let (page, of) = (model.page(), model.profile().map(|profile| profile.id.clone()));
        let is_same = match (&self.above, page) {
            (None, Page::Repositories) | (Some(Above::Focus(_)), Page::Focus) => true,
            (Some(Above::Settings { profile, .. }), Page::Settings(_)) => *profile == of,
            _ => false,
        };
        let before = std::mem::replace(&mut self.page, page);
        if is_same {
            if let (Some(Above::Settings { view, .. }), Page::Settings(tab)) = (&self.above, page) {
                if page != before {
                    let view = view.read(cx).view().clone();
                    view.update(cx, |view, cx| view.show(tab, window, cx));
                }
            }
            return false;
        }
        let had_keyboard = self.above_focus.contains_focused(window, cx);
        if self.above.is_none() {
            self.before = overlay::before(cx).or_else(|| window.focused(cx));
        }
        self.above = match page {
            Page::Repositories => None,
            Page::Settings(tab) => {
                let model = self.model.clone();
                // Made again after a failure, it shows the tab of then.
                let make = move |window: &mut Window, cx: &mut Context<SettingsView>| {
                    let tab = match model.read(cx).page() {
                        Page::Settings(tab) => tab,
                        _ => tab,
                    };
                    SettingsView::new(tab, window, cx)
                };
                Some(Above::Settings { view: Guard::new(make, window, cx), profile: of })
            }
            Page::Focus => Some(Above::Focus(Guard::new(FocusView::new, window, cx))),
        };
        // It is drawn first. A dialog or the bell keeps the keyboard, and leaves
        // it to the page that is there in the end.
        let next = match &self.above {
            Some(above) => {
                let focus = above.focus(cx);
                frame::come_home_to(Some(focus.clone()), cx);
                overlay::return_to(&focus, cx);
                Some(focus)
            }
            None => {
                let (now, later) = match self.before.take() {
                    before if had_keyboard => (before, None),
                    before => (None, before),
                };
                frame::come_home_once(later, cx);
                now
            }
        };
        if let Some(next) = next {
            let bell = self.bell.clone();
            window.defer(cx, move |window, cx| {
                if !bell::covers(&bell, cx) {
                    next.focus(window, cx);
                }
            });
        }
        true
    }
}

impl Focusable for Shell {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let above = self.above.as_ref().map(|above| {
            let place = div().size_full().track_focus(&self.above_focus);
            place.child(above.drawn(window))
        });
        let is_free = above.is_none();
        let view = self.shown.and_then(|id| self.views.get(&id)).filter(|_| is_free).cloned();
        let home = self.home.clone().filter(|_| is_free && self.shown.is_none());
        let bar = |height: f32| StyleRefinement::default().w_full().h(px(height)).flex_none();
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .capture_any_mouse_down(cx.listener(Self::on_mouse))
            .child(kept(&self.top_bar, bar(40.), window))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .children(above)
                    .children(view.map(|view| kept(&view, filling(), window)))
                    .children(home.map(|home| kept(&home, filling(), window))),
            )
            .children(self.output.clone())
            .child(kept(&self.status_bar, bar(26.), window))
    }
}
