//! The frame of the right pane: what stopped on the way, the head, and below
//! it the changes in the folder or the commit that is selected.

use gpui::{
    div, prelude::*, px, AnyElement, Context, Entity, ScrollHandle, SharedString, Subscription, Window,
};
use gpui_base::{Scrollbar, TestSupportExt as _};
use gud_ui_core::changes::split;

use super::guard::Guard;
use super::parts::{pane_head, pane_title};
use super::repo_view::filling;
use crate::app::actions::{self, Stopped};
use crate::app::RepoState;
use crate::assist;
use crate::changes::{ChangesView, CommitView, ConflictsView, LEAST_BOTH};
use crate::composer::Composer;
use crate::overlay;
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    in_sight, room_for_bar, Anchor, Button, ButtonKind, IconButton, IconName, Press, Segment, SCROLLBAR,
};

pub struct RightPane {
    repo: Entity<RepoState>,
    changes: Entity<Guard<ChangesView>>,
    composer: Entity<Guard<Composer>>,
    commit: Option<(String, Entity<Guard<CommitView>>)>,
    conflicts: Option<Entity<Guard<ConflictsView>>>,
    /// Everything but the commit box, which is always in view.
    column: ScrollHandle,
    /// Whether that has a scrollbar, for which there has to be room.
    has_bar: bool,
    more: Anchor,
    is_more_open: bool,
    _changes: Subscription,
}

impl RightPane {
    pub fn new(repo: &Entity<RepoState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let column = ScrollHandle::new();
        let (of, around) = (repo.clone(), column.clone());
        let changes =
            Guard::new(move |window, cx| ChangesView::new(&of, around.clone(), window, cx), window, cx);
        let of = repo.clone();
        let composer = Guard::new(move |window, cx| Composer::new(&of, window, cx), window, cx);
        let mut this = Self {
            repo: repo.clone(),
            changes,
            composer,
            commit: None,
            conflicts: None,
            column,
            has_bar: false,
            more: Anchor::default(),
            is_more_open: false,
            _changes: cx.observe_in(repo, window, |this, _, window, cx| this.update(window, cx)),
        };
        this.update(window, cx);
        this
    }

    fn update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let repo = self.repo.read(cx);
        let (has_conflicts, oid) =
            (!repo.data().conflicts.is_empty(), repo.view().commit().map(str::to_owned));
        if !has_conflicts {
            self.conflicts = None;
        } else if self.conflicts.is_none() {
            let of = self.repo.clone();
            self.conflicts =
                Some(Guard::new(move |window, cx| ConflictsView::new(&of, window, cx), window, cx));
        }
        if self.commit.as_ref().map(|(oid, _)| oid) != oid.as_ref() {
            self.commit = oid.map(|oid| {
                let (of, shown) = (self.repo.clone(), oid.clone());
                let make = move |window: &mut Window, cx: &mut Context<CommitView>| {
                    CommitView::new(&of, &shown, window, cx)
                };
                (oid, Guard::new(make, window, cx))
            });
        }
        cx.notify();
    }

    /// A stopped rebase or cherry-pick, with the way forward and the way out.
    fn banner(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        let repo = self.repo.read(cx);
        let data = repo.data();
        let texts = texts(cx);
        let rebase = data.rebase.as_ref().filter(|rebase| rebase.in_progress);
        let pick = data.cherry_pick.as_ref().filter(|pick| pick.in_progress);
        let (what, text) = if let Some(rebase) = rebase {
            let branch = rebase.head_name.as_deref().unwrap_or_default();
            let branch = branch.strip_prefix("refs/heads/").unwrap_or(branch);
            (Stopped::Rebase, texts.with("tabs.branches.rebasing", &[("branch", &branch)]))
        } else {
            let oid = pick?.picked_oid.as_deref().unwrap_or_default();
            let oid = oid.get(..7).unwrap_or(oid);
            (Stopped::CherryPick, texts.with("tabs.changes.cherryPicking", &[("oid", &oid)]))
        };
        let conflicts = data.conflicts.len();
        let left = match conflicts {
            0 => cx.t("tabs.changes.readyToContinue"),
            n => texts.with("tabs.changes.conflictsLeft", &[("n", &n)]).into(),
        };
        let is_busy = repo.operations().is_any();
        let (go_on, abort) = (self.repo.clone(), self.repo.clone());
        let tokens = tokens(cx);
        Some(
            div()
                .id("operation-banner")
                .role(gpui::Role::Status)
                .aria_label(text.clone())
                .relative()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(9.))
                .bg(tokens.bg_alt)
                .border_b_1()
                .border_color(tokens.border)
                .child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(tokens.amber))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().font_weight(gpui::FontWeight::BOLD).child(text))
                        .child(div().text_color(tokens.fg_dim).child(left)),
                )
                .child(
                    Button::new("continue", cx.t("common.continue"))
                        .kind(ButtonKind::Primary)
                        .tooltip(cx.t("common.continueTitle"))
                        .disabled(conflicts > 0 || is_busy)
                        .on_click(move |_, window, cx| actions::go_on(&go_on, what, window, cx)),
                )
                .child(
                    Button::new("abort", cx.t("common.abort"))
                        .kind(ButtonKind::Danger)
                        .disabled(is_busy)
                        .on_click(move |_, window, cx| actions::abort(&abort, what, window, cx)),
                ),
        )
    }

    fn total(&self, cx: &Context<Self>) -> usize {
        self.repo.read(cx).data().status.as_ref().map_or(0, |status| split(status).total)
    }

    fn changes_head(&self, cx: &Context<Self>) -> impl IntoElement {
        let texts = texts(cx);
        let repo = self.repo.read(cx);
        let n = self.total(cx);
        let title = match repo.facts().current {
            // Nothing is known yet, or never will be.
            _ if repo.data().status.is_none() => texts.get("tabs.changes.changesSection").to_owned(),
            Some(branch) => texts.with("tabs.changes.headerOnBranch", &[("n", &n), ("branch", &branch)]),
            None => texts.with("tabs.changes.headerNoBranch", &[("n", &n)]),
        };
        pane_head(cx).child(pane_title(title, cx)).child(view_toggle("changes-view", &self.repo, cx))
    }

    fn commit_head(&self, oid: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let short: SharedString = oid.get(..7).unwrap_or(oid).to_owned().into();
        let (back, copied) = (self.repo.clone(), oid.to_owned());
        let (explained, target) = (self.repo.clone(), format!("commit:{oid}"));
        let row = self.repo.read(cx).commit(oid);
        let subject = row.map_or_else(|| short.to_string(), |row| format!("{short} {}", row.subject));
        let mut press = Press::new("oid", short.clone());
        press.tooltip = Some(cx.t("menu.copyId"));
        press.on_click = Some(Box::new(move |_, _, cx| actions::copy(copied.clone(), cx)));
        let id = crate::ui::mono(press.element(1., tokens.radius_sm), cx)
            .px(px(7.))
            .py(px(2.))
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(tokens.radius_sm)
            .text_size(tokens.text_md)
            .text_color(tokens.accent)
            .hover(|style| style.bg(tokens.btn_bg_hover).border_color(tokens.accent))
            .child(short);
        pane_head(cx)
            .child(
                IconButton::new("back", IconName::Back, cx.t("tabs.commits.backToChanges"))
                    .on_click(move |_, _, cx| back.update(cx, |repo, cx| repo.select(None, cx))),
            )
            .child(id)
            .child(div().flex_1())
            .child(
                Button::new("explain", cx.t("tabs.commits.explain"))
                    .tooltip(cx.t("tabs.commits.explainTitle"))
                    .disabled(!assist::IS_THERE)
                    .on_click(move |_, window, cx| {
                        assist::explain(&explained, target.clone(), subject.clone(), window, cx);
                    }),
            )
            .child(
                self.more.around(
                    IconButton::new("more", IconName::More, cx.t("common.actions"))
                        .on_click(cx.listener(|this, _, window, cx| this.open_more(window, cx))),
                ),
            )
    }

    fn open_more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_more_open {
            return overlay::close_menu_later(window, cx);
        }
        let repo = self.repo.read(cx);
        let Some(row) = repo.view().commit().and_then(|oid| repo.commit(oid)) else { return };
        let entries = gud_ui_core::menus::commit(&repo.facts(), row);
        let items = actions::menu_items(&self.repo, entries, cx);
        self.is_more_open = true;
        let this = cx.weak_entity();
        let closed = move |_: &mut Window, cx: &mut gpui::App| {
            let _ = this.update(cx, |this, _| this.is_more_open = false);
        };
        let below = self.more.bounds();
        window.defer(cx, move |window, cx| actions::open_menu_below(below, items, closed, window, cx));
    }

    /// Above a commit: there are changes that are not in one yet.
    fn dirty(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let n = self.total(cx);
        if n == 0 {
            return None;
        }
        let tokens = tokens(cx);
        let text: SharedString = texts(cx).with("tabs.changes.bannerDirty", &[("n", &n)]).into();
        let back = self.repo.clone();
        let mut press = Press::new("dirty", text.clone());
        press.on_click = Some(Box::new(move |_, _, cx| back.update(cx, |repo, cx| repo.select(None, cx))));
        let element = press.element(0., px(0.));
        Some(
            element
                .w_full()
                .justify_between()
                .gap(px(10.))
                .px(px(14.))
                .py(px(6.))
                .bg(tokens.wash_selected)
                .border_b_1()
                .border_color(tokens.border)
                .text_size(tokens.text_md)
                .text_color(tokens.fg)
                .child(text)
                .child(div().text_color(tokens.accent).child(cx.t("tabs.changes.viewChange"))),
        )
    }
}

/// Files with their paths, or in folders. The detail of a commit has it too.
pub fn view_toggle(id: &'static str, repo: &Entity<RepoState>, cx: &gpui::App) -> impl IntoElement {
    let repo = repo.clone();
    Segment::new(id, [cx.t("tabs.changes.viewPath"), cx.t("tabs.changes.viewTree")])
        .chosen(usize::from(repo.read(cx).view().is_tree()))
        .on_choose(move |chosen, _, cx| repo.update(cx, |repo, cx| repo.set_tree(chosen == 1, cx)))
}

impl Render for RightPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let below = |head: AnyElement, dirty: Option<AnyElement>, view: AnyElement| {
            // It takes what is left, but not less than its lists need.
            let view = div().flex_grow(1.).flex_shrink(0.).flex_basis(LEAST_BOTH).child(view);
            let all = div().flex_grow(1.).flex_shrink(0.).flex().flex_col();
            all.child(head).children(dirty).child(view)
        };
        let (content, composer) = match self.commit.clone() {
            Some((oid, view)) => {
                let head = self.commit_head(&oid, cx).into_any_element();
                let dirty = self.dirty(cx).map(IntoElement::into_any_element);
                (below(head, dirty, view.cached(filling()).into_any_element()), None)
            }
            None => {
                let head = self.changes_head(cx).into_any_element();
                let view = self.changes.clone().cached(filling()).into_any_element();
                (
                    below(head, None, view),
                    Some(div().id("commit-box").test_support().flex_none().child(self.composer.clone())),
                )
            }
        };
        let scrolls = self.has_bar;
        let column = div()
            .id("right-pane")
            .test_support()
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.column)
            .when(scrolls, |this| this.pr(SCROLLBAR))
            .children(self.banner(cx))
            .children(self.conflicts.clone().map(|view| div().flex_none().child(view)))
            .child(content);
        let now = self.column.clone();
        let look = room_for_bar(
            scrolls,
            move |_, _| now.max_offset().y > px(0.),
            |this, bar| this.has_bar = bar,
            cx,
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(column)
                    .child(look)
                    .child(in_sight(&self.column))
                    .child(Scrollbar::vertical(&self.column)),
            )
            .children(composer)
    }
}
