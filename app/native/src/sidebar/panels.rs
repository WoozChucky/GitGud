//! The sections that come from a server. Each is a view of its own, made when
//! its section is first open, and kept while that is closed: what was typed
//! there and what is unfolded stays.

use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, EntityId, FocusHandle, ScrollHandle, Subscription,
    Window,
};
use gud_app::hosting::Host;
use gud_integrations::PullRequest;
use gud_ui_core::hosting::{Jump, Why};
use gud_ui_core::Save;

use super::line::HEAD;
use super::rows::Section;
use super::{sections_key, SidebarView};
use crate::app::{AppModel, RepoState};
use crate::hosting::issues::IssuesPanel;
use crate::hosting::pulls::PullsPanel;
use crate::hosting::trackers::{Tracker, TrackerPanel};
use crate::hosting::Panel;
use crate::memory;
use crate::shell::Guard;
use crate::ui::part_in_sight;

enum Kind {
    Pulls(Entity<Guard<PullsPanel>>),
    Issues(Entity<Guard<IssuesPanel>>),
    Tracker(Entity<Guard<TrackerPanel>>),
}

/// The same for whichever it is.
macro_rules! of {
    ($kind:expr, $view:ident => $act:expr) => {
        match $kind {
            Kind::Pulls($view) => $act,
            Kind::Issues($view) => $act,
            Kind::Tracker($view) => $act,
        }
    };
}

pub(super) struct Mounted {
    pub section: Section,
    kind: Kind,
    /// Around it. While it has the keyboard, that is none of the lines.
    pub focus: FocusHandle,
    /// The view in the guard, which is another one after a failure.
    of: EntityId,
    _changes: Subscription,
}

fn guarded<P: Panel>(
    make: impl Fn(&mut Window, &mut Context<P>) -> P + 'static,
    section: Section,
    window: &mut Window,
    cx: &mut Context<SidebarView>,
) -> (Entity<Guard<P>>, EntityId, Subscription) {
    let guard = Guard::new(make, window, cx);
    let of = guard.read(cx).view().entity_id();
    let changes = cx.observe(&guard, move |this, _, cx| this.panel_changed(section, cx));
    (guard, of, changes)
}

impl Mounted {
    fn new(
        section: Section,
        repo: &Entity<RepoState>,
        window: &mut Window,
        cx: &mut Context<SidebarView>,
    ) -> Option<Self> {
        let of = repo.clone();
        let (kind, of, changes) = match section {
            Section::Pulls => {
                let make = move |window: &mut Window, cx: &mut Context<_>| PullsPanel::new(&of, window, cx);
                let (view, of, changes) = guarded(make, section, window, cx);
                (Kind::Pulls(view), of, changes)
            }
            Section::Issues => {
                let make = move |window: &mut Window, cx: &mut Context<_>| IssuesPanel::new(&of, window, cx);
                let (view, of, changes) = guarded(make, section, window, cx);
                (Kind::Issues(view), of, changes)
            }
            Section::Jira | Section::Trello => {
                let tracker = if section == Section::Jira { Tracker::Jira } else { Tracker::Trello };
                let make = move |window: &mut Window, cx: &mut Context<_>| {
                    TrackerPanel::new(tracker, &of, window, cx)
                };
                let (view, of, changes) = guarded(make, section, window, cx);
                (Kind::Tracker(view), of, changes)
            }
            _ => return None,
        };
        Some(Self { section, kind, focus: cx.focus_handle(), of, _changes: changes })
    }

    pub fn count(&self, cx: &App) -> Option<usize> {
        of!(&self.kind, view => view.read(cx).view().read(cx).count(cx))
    }

    fn view(&self, cx: &App) -> EntityId {
        of!(&self.kind, view => view.read(cx).view().entity_id())
    }

    fn ask(&self, why: Why, is_visible: bool, cx: &mut App) {
        of!(&self.kind, view => {
            let view = view.read(cx).view().clone();
            view.update(cx, |view, cx| view.ask(why, is_visible, cx));
        });
    }

    /// `scroll` is that of the sidebar.
    pub fn drawn(&self, scroll: &ScrollHandle) -> AnyElement {
        let view = of!(&self.kind, view => view.clone().into_any_element());
        let place = div().relative().w_full().track_focus(&self.focus);
        place.child(view).child(part_in_sight(scroll, px(HEAD))).into_any_element()
    }
}

impl SidebarView {
    /// Makes the panels of the sections that are open, and drops those whose
    /// section is gone.
    pub(super) fn mount(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sections = self.server_sections();
        self.panels.retain(|panel| sections.contains(&panel.section));
        for section in sections {
            let is_open = self.open.contains(section.id());
            if is_open && !self.panels.iter().any(|panel| panel.section == section) {
                if let Some(panel) = Mounted::new(section, &self.repo.clone(), window, cx) {
                    self.panels.push(panel);
                    self.ask_panel(section, Why::Shown, cx);
                }
            }
        }
        self.fill(cx);
    }

    /// Whether [`Self::mount`] has something to do.
    pub(super) fn is_unmounted(&self) -> bool {
        let sections = self.server_sections();
        let has = |section: &Section| self.panels.iter().any(|panel| panel.section == *section);
        self.panels.iter().any(|panel| !sections.contains(&panel.section))
            || sections.iter().any(|section| self.open.contains(section.id()) && !has(section))
    }

    /// Nobody asks a server for what cannot be seen.
    fn is_seen(&self, section: Section) -> bool {
        self.is_in_front && self.open.contains(section.id())
    }

    pub(super) fn ask_panel(&self, section: Section, why: Why, cx: &mut Context<Self>) {
        let is_seen = self.is_seen(section);
        if let Some(panel) = self.panels.iter().find(|panel| panel.section == section) {
            panel.ask(why, is_seen, cx);
        }
    }

    pub(super) fn ask_panels(&self, why: Why, cx: &mut Context<Self>) {
        for panel in &self.panels {
            panel.ask(why, self.is_seen(panel.section), cx);
        }
    }

    fn panel_changed(&mut self, section: Section, cx: &mut Context<Self>) {
        self.column.panel_changed();
        let Some(panel) = self.panels.iter_mut().find(|panel| panel.section == section) else { return };
        let view = panel.view(cx);
        if std::mem::replace(&mut panel.of, view) != view {
            // Made anew after it had failed.
            self.ask_panel(section, Why::Shown, cx);
        }
        if self.counts(cx) == self.shown_counts {
            cx.notify();
        } else {
            self.fill(cx);
        }
    }

    pub(super) fn counts(&self, cx: &App) -> Vec<(Section, Option<usize>)> {
        let count = |section: Section| {
            let panel = self.panels.iter().find(|panel| panel.section == section);
            (section, panel.and_then(|panel| panel.count(cx)))
        };
        self.server_sections().into_iter().map(count).collect()
    }

    /// What the program knows that is not about this repository alone.
    pub(super) fn follow_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let model = AppModel::get(cx);
        let state = model.read(cx);
        let (revision, poll) = (state.revision(), state.poll());
        let is_in_front = state.front() == Some(&self.repo);
        let was_in_front = std::mem::replace(&mut self.is_in_front, is_in_front);
        let came = is_in_front && !was_in_front;
        if std::mem::replace(&mut self.revision, revision) != revision {
            self.ask_servers(cx);
            self.ask_panels(Why::Changed, cx);
        } else if came {
            self.ask_panels(Why::Shown, cx);
        }
        if std::mem::replace(&mut self.poll, poll) != poll && !came {
            self.ask_panels(Why::Poll, cx);
        }
        // Looked for without changing the model, which would tell everybody.
        let path = self.repo.read(cx).path().to_owned();
        if model.read(cx).has_jump(&path) {
            cx.defer_in(window, move |this, window, cx| {
                let jump = AppModel::get(cx).update(cx, |model, _| model.take_jump(&path));
                if let Some(jump) = jump {
                    this.show_pull(jump, window, cx);
                }
            });
        }
    }

    fn show_pull(&mut self, jump: Jump<Host, PullRequest>, window: &mut Window, cx: &mut Context<Self>) {
        // A filter hides all that comes from servers.
        self.clear(window, cx);
        if self.open.insert(Section::Pulls.id().to_owned()) {
            let value = self.open.iter().cloned().collect();
            memory::set(Save { key: sections_key(&self.path), value }, cx);
        }
        self.mount(window, cx);
        let view = self.panels.iter().find_map(|panel| match &panel.kind {
            Kind::Pulls(view) => Some(view.read(cx).view().clone()),
            _ => None,
        });
        if let Some(view) = view {
            view.update(cx, |view, cx| view.jump(jump.host, jump.pull, window, cx));
        }
        if let Some(head) = self.rows.iter().position(|row| row.is_head(Section::Pulls)) {
            self.column.put(head, 0.);
        }
        cx.notify();
    }
}
