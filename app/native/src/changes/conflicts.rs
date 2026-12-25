//! The files that are in conflict. `crate::merge` solves one line by line.

use std::collections::HashSet;
use std::sync::Arc;

use gpui::{
    div, prelude::*, px, size, AnyElement, App, AvailableSpace, Context, Entity, FontWeight, ListAlignment,
    ListState, Role, SharedString, Subscription, Window,
};
use gpui_base::{Scrollbar, TestSupportExt as _};
use gud_git::ops::conflicts::{ConflictFile, Stages};
use gud_git::StoppedKind;
use gud_ui_core::repo::Operation;
use gud_ui_core::t;

use super::{says, Compact};
use crate::app::{flow, RepoState};
use crate::merge;
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{badge, in_sight, mono, room_for_bar, tab_list, tooltip, TabRows, SCROLLBAR};

/// More than this fill the room there is for them in any window, and only
/// those in view are drawn.
const MANY: usize = 40;

/// Left at the sides of the text of a button, and above and below. A little less
/// than on the web page, as "Solve" is longer than its "Edit": so all buttons of
/// a file are in one line where they are there.
const ROOM: (f32, f32) = (6., 4.);

/// The files that are in conflict, above the rest of the pane. It is there as
/// long as there are any.
pub struct ConflictsView {
    repo: Entity<RepoState>,
    files: Arc<Vec<ConflictFile>>,
    stopped: Option<StoppedKind>,
    /// The one that is being solved in the middle.
    solving: Option<String>,
    /// The files that something is done to.
    busy: HashSet<String>,
    list: TabRows,
    scroll: gpui::ScrollHandle,
    /// Whether these have a scrollbar, for which there has to be room.
    has_bar: bool,
    _changes: Subscription,
}

impl ConflictsView {
    pub fn new(repo: &Entity<RepoState>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            repo: repo.clone(),
            files: Arc::default(),
            stopped: None,
            solving: None,
            busy: HashSet::new(),
            list: TabRows::new(ListState::new(0, ListAlignment::Top, px(100.))),
            scroll: gpui::ScrollHandle::new(),
            has_bar: false,
            _changes: cx.observe(repo, |this, _, cx| this.follow(cx)),
        };
        this.follow(cx);
        this
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let solving = self.repo.read(cx).solving().map(str::to_owned);
        if self.solving != solving {
            self.solving = solving;
            cx.notify();
        }
        let data = self.repo.read(cx).data();
        let stopped = data.stopped().map(|stopped| stopped.kind);
        if Arc::ptr_eq(&self.files, &data.conflicts) && self.stopped == stopped {
            return;
        }
        self.files = data.conflicts.clone();
        self.stopped = stopped;
        let list = &self.list.list;
        let top = list.logical_scroll_top();
        list.reset(self.files.len());
        list.scroll_to(top);
        cx.notify();
    }

    /// `seen` is the text of the file. All but `accept` replace that.
    fn resolve(
        &mut self,
        path: String,
        seen: Option<String>,
        strategy: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.busy.insert(path.clone()) {
            return;
        }
        cx.notify();
        let this = cx.weak_entity();
        flow::start(&self.repo, window, cx, async move |flow| {
            if strategy == "accept" {
                let file = path.clone();
                let work = |core: gud_app::Core, path| async move {
                    core.repo_resolve_conflict(path, file, strategy.to_owned(), None, None).await
                };
                let ended = flow.run(Operation::ResolveConflict, work).await;
                flow.say(ended, None);
            } else {
                replace(flow, &path, None, &[seen], strategy, None).await;
            }
            let _ = flow.with(|cx| {
                this.update(cx, |this, cx| {
                    this.busy.remove(&path);
                    cx.notify();
                })
            });
        });
    }

    fn rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        (0..self.files.len()).filter_map(|at| self.row(at, cx)).collect()
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let file = self.files.get(at)?;
        let tokens = tokens(cx);
        let busy = self.busy.contains(&file.path);
        let is_shown = self.solving.as_ref() == Some(&file.path);
        let is_unsaved = !is_shown && merge::is_unsaved(self.repo.read(cx), &file.path, cx);
        let resolve = |id, label, hint, can: bool, strategy| {
            let (path, seen) = (file.path.clone(), file.worktree.clone());
            Compact::new(id, label, ROOM).tooltip(hint).disabled(!can || busy).on_click(cx.listener(
                move |this, _, window, cx| this.resolve(path.clone(), seen.clone(), strategy, window, cx),
            ))
        };
        let (tool, solved) = (file.path.clone(), file.path.clone());
        let buttons = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .child(
                Compact::new("solve", cx.t("merge.open"), ROOM)
                    .tooltip(cx.t("merge.openTitle"))
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| merge::open(&this.repo, &solved, cx))),
            )
            .child(
                Compact::new("tool", cx.t("tabs.changes.openInTool"), ROOM)
                    .tooltip(cx.t("tabs.changes.openInToolTitle"))
                    .disabled(busy)
                    .on_click(
                        cx.listener(move |this, _, window, cx| open_tool(&this.repo, &tool, window, cx)),
                    ),
            )
            .child(resolve(
                "accept",
                cx.t("tabs.changes.stageResolved"),
                cx.t("tabs.changes.stageResolvedTitle"),
                file.worktree.is_some() && !file.has_markers,
                "accept",
            ))
            .child(resolve(
                "ours",
                cx.t("tabs.changes.ours"),
                cx.t("tabs.changes.oursTitle"),
                file.has_ours,
                "ours",
            ))
            .child(resolve(
                "theirs",
                cx.t("tabs.changes.theirs"),
                cx.t("tabs.changes.theirsTitle"),
                file.has_theirs,
                "theirs",
            ))
            .child(resolve(
                "delete",
                cx.t("common.delete"),
                cx.t("tabs.changes.deleteTitle"),
                true,
                "delete",
            ));
        let kind = kind(&file.xy, cx);
        Some(
            div()
                .id(SharedString::from(file.path.clone()))
                .test_support()
                .role(Role::ListItem)
                .aria_label(format!("{kind}: {}", file.path))
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .py(px(4.))
                .border_t_1()
                .border_color(tokens.border)
                .child(badge(kind, cx).id("kind").tooltip(tooltip(file.xy.clone())))
                .child(
                    mono(div(), cx)
                        .id("path")
                        .flex_grow(1.)
                        .flex_shrink(1.)
                        .flex_basis(px(200.))
                        .min_w_0()
                        .truncate()
                        .text_size(tokens.text_md)
                        .tooltip(tooltip(file.path.clone()))
                        .child(file.path.clone()),
                )
                // Another file is in the middle, and this one can be gone on with.
                .children(is_unsaved.then(|| {
                    div()
                        .flex_none()
                        .text_size(tokens.text_sm)
                        .text_color(tokens.amber)
                        .child(cx.t("merge.unsaved"))
                }))
                .child(buttons)
                .into_any_element(),
        )
    }
}

/// What happened to the file on each side, from Git's two letters.
fn kind(xy: &str, cx: &App) -> SharedString {
    match xy {
        "UU" => cx.t("tabs.changes.conflictKinds.UU"),
        "AA" => cx.t("tabs.changes.conflictKinds.AA"),
        "DD" => cx.t("tabs.changes.conflictKinds.DD"),
        "DU" => cx.t("tabs.changes.conflictKinds.DU"),
        "UD" => cx.t("tabs.changes.conflictKinds.UD"),
        "AU" => cx.t("tabs.changes.conflictKinds.AU"),
        "UA" => cx.t("tabs.changes.conflictKinds.UA"),
        other => other.to_owned().into(),
    }
}

/// Starts the program from the settings of Git that solves conflicts.
pub(crate) fn open_tool(repo: &Entity<RepoState>, path: &str, window: &mut Window, cx: &mut App) {
    let path = path.to_owned();
    flow::start(repo, window, cx, async move |flow| {
        let open = |core: gud_app::Core, repo| async move { core.open_in_merge_tool(repo, path).await };
        if let Some(tool) = flow.get(open).await {
            flow.tell(t("tabs.changes.toolLaunched").with("tool", tool));
        }
    });
}

impl Render for ConflictsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let most = window.viewport_size().height * 0.38;
        let hint = match self.stopped {
            Some(StoppedKind::Rebase) => cx.t("tabs.changes.conflictsHintRebase"),
            Some(StoppedKind::Revert) => cx.t("tabs.changes.conflictsHintRevert"),
            _ => cx.t("tabs.changes.conflictsHint"),
        };
        let files = div().id("files").role(Role::List).aria_label(cx.t("tabs.changes.conflicts")).relative();
        let files = if self.files.len() > MANY {
            let row = cx.processor(|this: &mut Self, at, _, cx| {
                let row = this.row(at, cx);
                div().w_full().pr(SCROLLBAR).children(row).into_any_element()
            });
            let of = cx.weak_entity();
            let key = move |at: usize, cx: &App| {
                let of = of.upgrade()?;
                of.read(cx).files.get(at).map(|file| SharedString::from(file.path.clone()))
            };
            files.h(most).child(tab_list(&self.list, key, row)).child(Scrollbar::vertical(&self.list.list))
        } else {
            let bar = self.has_bar;
            let now = self.scroll.clone();
            // With the bar the buttons can need another line, and then they
            // would keep it although all of them fit without one.
            let of = cx.weak_entity();
            let scrolls = move |window: &mut Window, cx: &mut App| {
                if !bar {
                    return now.max_offset().y > px(0.);
                }
                let rows = of.update(cx, |this, cx| div().w_full().flex().flex_col().children(this.rows(cx)));
                let Ok(rows) = rows else { return bar };
                let room =
                    size(AvailableSpace::Definite(now.bounds().size.width), AvailableSpace::MinContent);
                rows.into_any_element().layout_as_root(room, window, cx).height > most
            };
            let rows = self.rows(cx);
            files
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("rows")
                        .max_h(most)
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .when(bar, |this| this.pr(SCROLLBAR))
                        .children(rows),
                )
                .child(room_for_bar(bar, scrolls, |this, bar| this.has_bar = bar, cx))
                .child(in_sight(&self.scroll))
                .child(Scrollbar::vertical(&self.scroll))
        };
        div()
            .mt(px(8.))
            .mx(px(8.))
            .px(px(12.))
            .py(px(10.))
            .bg(tokens.bg_alt)
            .border_1()
            .border_color(tokens.red)
            .rounded(tokens.radius_md)
            .child(
                div()
                    .mb(px(4.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(tokens.red)
                    .child(cx.t("tabs.changes.conflicts")),
            )
            .child(
                // Only this tells which side is which.
                div()
                    .id("hint")
                    .test_support()
                    .role(Role::Paragraph)
                    .aria_label(hint.clone())
                    .mb(px(6.))
                    .text_color(tokens.fg_dim)
                    .child(hint),
            )
            .child(files)
    }
}

/// Puts a text, one of the sides or nothing in the place of the file, and asks
/// before when another program has changed or solved it since. A text for `keep`
/// has conflicts in it, so it never goes into a file that has none any more.
/// With `of`, the versions of a conflict, nothing is written into another one.
/// It does not wait for its turn: what was written until then would be lost.
/// The answer is whether it worked, or None when it was not to be done. The
/// reason was told.
pub(crate) async fn replace(
    flow: &mut flow::Flow,
    path: &str,
    of: Option<&Stages>,
    known: &[Option<String>],
    strategy: &'static str,
    content: Option<String>,
) -> Option<bool> {
    let has_text = matches!(strategy, "manual" | "keep");
    let mut agreed = None;
    loop {
        let turn = flow.turn_now("toasts.resolveBusy")?;
        let mut other = None;
        let mut is_next = false;
        let steps = async |flow: &mut flow::Flow| {
            let read = |core: gud_app::Core, repo| async move { core.repo_conflicts(repo).await };
            let mut conflicts = match flow.ask_core(read).await {
                Ok(conflicts) => conflicts.into_iter(),
                Err(error) => return Some(Err(error)),
            };
            let now = conflicts.find(|file| file.path == path);
            if now.as_ref().is_some_and(|now| of.is_some_and(|of| *of != now.stages)) {
                is_next = true;
                return None;
            }
            let stages = now.as_ref().map(|now| now.stages.clone()).unwrap_or_default();
            // None once it is solved, and in it None when it is no text or gone.
            let now = now.map(|file| file.worktree);
            let is_known = match &now {
                // There was a text, and there is none now.
                Some(None) if has_text => false,
                Some(text) => known.contains(text),
                // Git has no sides any more, and says so.
                None => matches!(strategy, "ours" | "theirs"),
            };
            if !is_known && agreed.as_ref() != Some(&now) {
                other = Some(now);
                return None; // the others do not wait for the answer
            }
            if !flow.settled().await {
                return None;
            }
            let (file, content) = (path.to_owned(), content.clone());
            let solve = |core: gud_app::Core, repo| async move {
                core.repo_resolve_conflict(repo, file, strategy.to_owned(), content, Some(stages)).await
            };
            Some(flow.ask_core(solve).await)
        };
        let ended = flow.run_steps(Some(turn), Operation::ResolveConflict, steps).await;
        if is_next {
            let text = flow.with(|cx| t("merge.nextHint").with("path", path).text(&texts(cx)));
            flow.fail(&text);
            return None;
        }
        let Some(now) = other else { return Some(flow.say(ended, None)) };
        if now.is_none() && strategy == "keep" {
            let text = flow.with(|cx| t("merge.goneHint").with("path", path).text(&texts(cx)));
            flow.fail(&text);
            return None;
        }
        let question = flow.with(|cx| says(cx).replace(path, now.is_none(), has_text));
        if !flow.ask(question).await {
            return None;
        }
        agreed = Some(now);
    }
}
