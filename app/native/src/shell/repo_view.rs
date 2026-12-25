//! One repository: the sidebar, the middle with the toolbar, the right pane.
//! Every part draws itself and only when something of it changed.

use gpui::{div, prelude::*, px, App, Context, Entity, Focusable, StyleRefinement, Subscription, Window};
use gud_ui_core::repo::Scope;

use super::guard::Guard;
use super::right_pane::RightPane;
use super::toolbar::Toolbar;
use crate::app::{AppModel, RepoState};
use crate::code::CodeView;
use crate::graph::GraphView;
use crate::merge::{self, MergeView};
use crate::overlay;
use crate::sidebar::SidebarView;
use crate::terminal::TerminalView;
use crate::texts::Translate as _;
use crate::theme::tokens;
use crate::ui::{EmptyState, IconName, PaneSize, Spinner, Splitter};

/// The widths are the same in all repositories.
#[derive(Clone)]
pub struct Panes {
    pub left: Entity<PaneSize>,
    pub right: Entity<PaneSize>,
}

/// It fills its place, whose size does not depend on it.
pub fn filling() -> StyleRefinement {
    StyleRefinement::default().size_full()
}

pub struct RepoView {
    repo: Entity<RepoState>,
    panes: Panes,
    toolbar: Entity<Toolbar>,
    sidebar: Entity<Guard<SidebarView>>,
    graph: Entity<Guard<GraphView>>,
    /// While a file is open.
    code: Option<Entity<Guard<CodeView>>>,
    /// While the conflicts of a file are solved, above anything else. The file
    /// and the view for it.
    merge: Option<(String, Entity<Guard<MergeView>>)>,
    right: Entity<RightPane>,
    /// From the first time on that it is seen: each starts a program.
    terminal: Option<Entity<Guard<TerminalView>>>,
    /// What went away just now has the history behind or beside it, which gets
    /// the keyboard when that was in there.
    is_next: bool,
    has_commit: bool,
    _changes: [Subscription; 5],
}

impl RepoView {
    pub fn new(repo: &Entity<RepoState>, panes: Panes, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = AppModel::get(cx);
        let changes = [
            cx.observe_in(repo, window, Self::update),
            cx.observe_in(&model, window, |this, _, window, cx| {
                this.update(this.repo.clone(), window, cx);
            }),
            cx.on_focus_lost(window, Self::on_focus_lost),
            cx.observe(&panes.left, |_, _, cx| cx.notify()),
            cx.observe(&panes.right, |_, _, cx| cx.notify()),
        ];
        let of = repo.clone();
        let sidebar = Guard::new(move |window, cx| SidebarView::new(&of, window, cx), window, cx);
        let of = repo.clone();
        let graph = Guard::new(move |window, cx| GraphView::new(&of, window, cx), window, cx);
        let mut this = Self {
            repo: repo.clone(),
            panes,
            toolbar: cx.new(|cx| Toolbar::new(repo, cx)),
            sidebar,
            graph,
            code: None,
            merge: None,
            right: cx.new(|cx| RightPane::new(repo, window, cx)),
            terminal: None,
            is_next: false,
            has_commit: false,
            _changes: changes,
        };
        this.update(repo.clone(), window, cx);
        this
    }

    fn update(&mut self, repo: Entity<RepoState>, window: &mut Window, cx: &mut Context<Self>) {
        let has_commit = repo.read(cx).view().commit().is_some();
        let was_there = std::mem::replace(&mut self.has_commit, has_commit);
        let is_in_front = Self::is_in_front(&repo, cx);
        if !repo.read(cx).has_open_file() {
            let is_closed = self.code.take().is_some();
            self.is_next |= is_in_front && (is_closed || (was_there && !has_commit));
        } else if self.code.is_none() {
            let of = repo.clone();
            self.code = Some(Guard::new(move |window, cx| CodeView::new(&of, window, cx), window, cx));
        }
        let solved = merge::file(repo.read(cx)).map(str::to_owned);
        if solved.as_ref() != self.merge.as_ref().map(|(file, _)| file) {
            self.is_next |= is_in_front && solved.is_none();
            self.merge = solved.map(|file| {
                let of = repo.clone();
                (file, Guard::new(move |window, cx| MergeView::new(&of, window, cx), window, cx))
            });
        }
        let model = AppModel::get(cx).read(cx);
        if self.terminal.is_none() && is_in_front && model.is_terminal_open() {
            let of = repo;
            self.terminal =
                Some(Guard::new(move |window, cx| TerminalView::new(&of, window, cx), window, cx));
        }
        cx.notify();
    }

    fn is_in_front(repo: &Entity<RepoState>, cx: &App) -> bool {
        AppModel::get(cx).read(cx).front() == Some(repo)
    }

    /// Also the views of the other tabs hear of it.
    fn on_focus_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_next = std::mem::take(&mut self.is_next) && Self::is_in_front(&self.repo, cx);
        if is_next && self.code.is_none() && self.merge.is_none() && !overlay::is_open(cx) {
            let focus = self.graph.focus_handle(cx);
            // After the outermost element got it, as always.
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }
    }

    /// The graph, or a file above it.
    fn middle(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let repo = self.repo.read(cx);
        let error = repo.error().cloned();
        if repo.data().graph.is_none() {
            let Some(error) = error else {
                let tokens = tokens(cx);
                return div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(9.))
                    .text_color(tokens.fg_dim)
                    .child(Spinner::new("loading"))
                    .child(cx.t("common.loading"))
                    .into_any_element();
            };
            let retry = cx.listener(|this, _, _, cx| {
                let path = this.repo.read(cx).path().to_owned();
                AppModel::get(cx).update(cx, |model, cx| model.refresh(&path, Scope::All, cx));
            });
            let failed = EmptyState::new(IconName::Cross, cx.t("empty.loadFailed")).hint(error);
            return div()
                .size_full()
                .child(failed.action("refresh", cx.t("repoHeader.refresh"), retry))
                .into_any_element();
        }
        let tokens = tokens(cx);
        let error = error.map(|error| {
            div()
                .id("center-error")
                .role(gpui::Role::Alert)
                .aria_label(error.clone())
                .flex_none()
                .px(px(14.))
                .py(px(7.))
                .bg(tokens.wash_diff_del)
                .text_color(tokens.red)
                .child(error)
        });
        let shown = match (&self.merge, &self.code) {
            (Some((_, merge)), _) => merge.clone().cached(filling()).into_any_element(),
            (None, Some(code)) => code.clone().cached(filling()).into_any_element(),
            (None, None) => self.graph.clone().cached(filling()).into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(error)
            .child(div().flex_1().min_h_0().child(shown))
            .into_any_element()
    }
}

impl Render for RepoView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.is_next {
            // By the end of this picture the focus is lost, or it was never in
            // what went away.
            cx.defer_in(window, |this, _, _| this.is_next = false);
        }
        // The remembered widths give way in a small window; the middle keeps
        // its own.
        let pane = |size: &Entity<PaneSize>, min: f32| {
            div()
                .relative()
                .flex_basis(px(size.read(cx).size()))
                .flex_shrink_1()
                .min_w(px(min))
                .min_h_0()
                .overflow_hidden()
                .child(PaneSize::measure(size))
        };
        let left = pane(&self.panes.left, 180.);
        let right = pane(&self.panes.right, 280.);
        let is_terminal_open = AppModel::get(cx).read(cx).is_terminal_open();
        let terminal = self.terminal.clone().filter(|_| is_terminal_open);
        let middle = self.middle(cx);
        div()
            .size_full()
            .flex()
            .child(left.child(self.sidebar.clone().cached(filling())))
            .child(Splitter::new("resize-left", cx.t("repoHeader.resizeLeft"), &self.panes.left))
            .child(
                div()
                    .flex_1()
                    .min_w(px(400.))
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        self.toolbar
                            .clone()
                            .cached(StyleRefinement::default().w_full().h(px(44.)).flex_none()),
                    )
                    .child(div().flex_1().min_h_0().child(middle))
                    .children(terminal),
            )
            .child(Splitter::new("resize-right", cx.t("repoHeader.resizeRight"), &self.panes.right))
            .child(right.child(self.right.clone().cached(filling())))
    }
}
