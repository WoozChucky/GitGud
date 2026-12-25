//! The files that are in conflict, and the editor for merging one by hand.

use std::collections::HashSet;
use std::sync::Arc;

use gpui::{
    div, prelude::*, px, size, AnyElement, App, AvailableSpace, Context, Entity, Focusable as _, FontWeight,
    ListAlignment, ListState, Role, SharedString, Subscription, Window,
};
use gpui_base::{Scrollbar, TestSupportExt as _};
use gud_git::ops::conflicts::ConflictFile;
use gud_ui_core::repo::Operation;
use gud_ui_core::t;

use super::{says, Compact};
use crate::app::{flow, RepoState};
use crate::overlay::{self, close_modal, open_modal, Modal, ModalId};
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    badge, in_sight, mono, room_for_bar, tab_list, tooltip, Button, FieldEvent, TabRows, TextArea, SCROLLBAR,
};

/// More than this fill the room there is for them in any window, and only
/// those in view are drawn.
const MANY: usize = 40;

/// The files that are in conflict, above the rest of the pane. It is there as
/// long as there are any.
pub struct ConflictsView {
    repo: Entity<RepoState>,
    files: Arc<Vec<ConflictFile>>,
    is_rebase: bool,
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
            is_rebase: false,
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
        let data = self.repo.read(cx).data();
        let is_rebase = data.rebase.as_ref().is_some_and(|rebase| rebase.in_progress);
        if Arc::ptr_eq(&self.files, &data.conflicts) && self.is_rebase == is_rebase {
            return;
        }
        self.files = data.conflicts.clone();
        self.is_rebase = is_rebase;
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
                    core.repo_resolve_conflict(path, file, strategy.to_owned(), None).await
                };
                let ended = flow.run(Operation::ResolveConflict, work).await;
                flow.say(ended, None);
            } else {
                replace(flow, &path, &[seen], strategy, None).await;
            }
            let _ = flow.with(|cx| {
                this.update(cx, |this, cx| {
                    this.busy.remove(&path);
                    cx.notify();
                })
            });
        });
    }

    fn open_tool(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        flow::start(&self.repo, window, cx, async move |flow| {
            let open = |core: gud_app::Core, repo| async move { core.open_in_merge_tool(repo, path).await };
            if let Some(tool) = flow.get(open).await {
                flow.tell(t("tabs.changes.toolLaunched").with("tool", tool));
            }
        });
    }

    fn rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        (0..self.files.len()).filter_map(|at| self.row(at, cx)).collect()
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let file = self.files.get(at)?;
        let tokens = tokens(cx);
        let busy = self.busy.contains(&file.path);
        let resolve = |id, label, hint, can: bool, strategy| {
            let (path, seen) = (file.path.clone(), file.worktree.clone());
            Compact::new(id, label, (8., 4.)).tooltip(hint).disabled(!can || busy).on_click(cx.listener(
                move |this, _, window, cx| this.resolve(path.clone(), seen.clone(), strategy, window, cx),
            ))
        };
        let (tool, edited) = (file.path.clone(), file.clone());
        let buttons = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .child(
                Compact::new("tool", cx.t("tabs.changes.openInTool"), (8., 4.))
                    .tooltip(cx.t("tabs.changes.openInToolTitle"))
                    .disabled(busy)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_tool(tool.clone(), window, cx)),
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
            .child(
                Compact::new("edit", cx.t("tabs.changes.manualEdit"), (8., 4.))
                    .tooltip(cx.t("tabs.changes.manualEditTitle"))
                    .disabled(file.binary || file.worktree.is_none() || busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let (repo, file) = (this.repo.clone(), edited.clone());
                        window.defer(cx, move |window, cx| open_editor(&repo, &file, window, cx));
                    })),
            )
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

impl Render for ConflictsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let most = window.viewport_size().height * 0.38;
        let hint = match self.is_rebase {
            true => cx.t("tabs.changes.conflictsHintRebase"),
            false => cx.t("tabs.changes.conflictsHint"),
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

// ---- merging by hand ----

/// What of a file the editor does not show and saving puts back: the line end
/// that most lines have, and a byte order mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Form {
    mark: bool,
    crlf: bool,
}

const MARK: char = '\u{feff}';

impl Form {
    fn split(text: &str) -> (Self, String) {
        let bare = text.strip_prefix(MARK);
        let crlf = text.matches("\r\n").count();
        let form = Self { mark: bare.is_some(), crlf: crlf * 2 > text.matches('\n').count() };
        (form, bare.unwrap_or(text).replace("\r\n", "\n"))
    }

    fn join(self, text: &str) -> String {
        // Something from the clipboard can have brought other ends along.
        let text = text.replace("\r\n", "\n");
        let text = if self.crlf { text.replace('\n', "\r\n") } else { text };
        if self.mark {
            format!("{MARK}{text}")
        } else {
            text
        }
    }
}

struct Editor {
    repo: Entity<RepoState>,
    path: String,
    form: Form,
    before: String,
    /// What the file may be when it is replaced without a question: as it was
    /// opened, and as this editor has written it when Git then refused it.
    known: Vec<Option<String>>,
    field: Entity<TextArea>,
    saving: bool,
    /// None until it is open.
    id: Option<ModalId>,
    _submit: Subscription,
}

fn open_editor(repo: &Entity<RepoState>, file: &ConflictFile, window: &mut Window, cx: &mut App) {
    let Some(opened) = file.worktree.clone() else { return };
    let (form, text) = Form::split(&opened);
    let title: SharedString = texts(cx).with("conflictModal.title", &[("path", &file.path)]).into();
    let editor = cx.new(|cx: &mut Context<Editor>| {
        let field = cx.new(|cx| {
            let field = TextArea::new(title.clone(), window, cx).in_panel().outlined().rows(14);
            field.set_text(text.clone(), window, cx);
            field
        });
        let submit = cx.subscribe_in(&field, window, |this: &mut Editor, _, event, window, cx| {
            if *event == FieldEvent::Submit {
                this.save(window, cx);
            }
        });
        let (repo, path) = (repo.clone(), file.path.clone());
        let known = vec![Some(opened)];
        Editor { repo, path, form, before: text, known, field, saving: false, id: None, _submit: submit }
    });
    let first = editor.read(cx).field.focus_handle(cx);
    let of = editor.downgrade();
    // The text exists nowhere else: only Cancel throws it away.
    let escape = move |window: &mut Window, cx: &mut App| {
        let _ = of.update(cx, |editor, cx| {
            if plain(&editor.field.read(cx).text(cx)) == editor.before {
                editor.close(window, cx);
            }
        });
    };
    let modal = Modal::new(title, editor.clone(), first).width(px(640.)).gap(px(10.)).on_escape(escape);
    let id = open_modal(modal, window, cx);
    editor.update(cx, |editor, _| editor.id = Some(id));
}

fn plain(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// Puts the text of an editor, one of the sides or nothing in the place of the
/// file, and asks before when another program has changed or solved it since.
/// It does not wait for its turn: what was written until then would be lost.
/// The answer is whether it worked, or None when it was not to be done. The
/// reason was told.
async fn replace(
    flow: &mut flow::Flow,
    path: &str,
    known: &[Option<String>],
    strategy: &'static str,
    content: Option<String>,
) -> Option<bool> {
    let mut agreed = None;
    loop {
        let turn = flow.turn_now("toasts.resolveBusy")?;
        let mut other = None;
        let steps = async |flow: &mut flow::Flow| {
            let read = |core: gud_app::Core, repo| async move { core.repo_conflicts(repo).await };
            let mut conflicts = match flow.ask_core(read).await {
                Ok(conflicts) => conflicts.into_iter(),
                Err(error) => return Some(Err(error)),
            };
            // None once it is solved, and in it None when it is no text or gone.
            let now = conflicts.find(|file| file.path == path).map(|file| file.worktree);
            let is_known = match &now {
                // An editor had a text, and there is none now.
                Some(None) if strategy == "manual" => false,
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
                core.repo_resolve_conflict(repo, file, strategy.to_owned(), content).await
            };
            Some(flow.ask_core(solve).await)
        };
        let ended = flow.run_steps(Some(turn), Operation::ResolveConflict, steps).await;
        let Some(now) = other else { return Some(flow.say(ended, None)) };
        let question = flow.with(|cx| says(cx).replace(path, now.is_none(), strategy == "manual"));
        if !flow.ask(question).await {
            return None;
        }
        agreed = Some(now);
    }
}

impl Editor {
    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.id else { return };
        window.defer(cx, move |window, cx| close_modal(id, window, cx));
    }

    /// It stays open when that fails.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        cx.notify();
        let content = self.form.join(&self.field.read(cx).text(cx));
        let (this, path, known) = (cx.weak_entity(), self.path.clone(), self.known.clone());
        let handle = window.window_handle();
        flow::start(&self.repo, window, cx, async move |flow| {
            let saved = replace(flow, &path, &known, "manual", Some(content.clone())).await;
            flow.with(|cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.saving = false;
                        if saved.is_some() {
                            this.known.push(Some(content));
                        }
                        cx.notify();
                        if saved == Some(true) {
                            this.close(window, cx);
                        }
                    });
                });
            });
        });
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = texts(cx).with("conflictModal.title", &[("path", &self.path)]);
        let tokens = tokens(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(overlay::title(title.into(), cx))
            .child(div().my(px(13.)).text_color(tokens.fg_dim).child(cx.t("conflictModal.hint")))
            .child(mono(div(), cx).child(self.field.clone()))
            .child(
                overlay::actions()
                    .child(
                        Button::new("cancel", cx.t("common.cancel"))
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .child(
                        Button::new("save", cx.t("common.save"))
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_keeps_its_line_ends_and_its_mark() {
        for text in ["", "a\nb\n", "a\r\nb\r\n", "\u{feff}a\r\nb", "a\r\nb\r\nc\n"] {
            let (form, shown) = Form::split(text);
            assert!(!shown.contains(['\r', MARK]));
            let last = text.replace("c\n", "c\r\n"); // the few follow the many
            assert_eq!(form.join(&shown), last);
        }
        let (form, _) = Form::split("a\r\nb\r\n");
        assert_eq!(form.join("a\nnew\r\nb\n"), "a\r\nnew\r\nb\r\n");
    }
}
