//! The heads of the view: the file with the way from conflict to conflict, the
//! names of the sides, and what is done with the result.

use gpui::{div, prelude::*, px, AnyElement, App, Context, Entity, Role, SharedString};
use gpui_base::TestSupportExt as _;
use gud_merge::{Side, State, Step};
use gud_ui_core::t;

use super::colours::Whose;
use super::session::Session;
use super::sides::BAR;
use super::{MergeView, Stage};
use crate::changes::{self, Compact};
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{caps, mono, tooltip, IconButton, IconName};

/// At the left edge of a head, which has to be `relative`.
fn edge(whose: Whose, cx: &App) -> gpui::Div {
    div().absolute().left_0().top_0().h_full().w(BAR).bg(whose.colour(&tokens(cx)))
}

fn bar(cx: &App) -> gpui::Div {
    let tokens = tokens(cx);
    div()
        .flex_none()
        .w_full()
        .min_h(px(34.))
        .flex()
        // In a small window no button may be out of reach.
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .px(px(12.))
        .py(px(4.))
        .bg(tokens.bg_alt)
        .border_b_1()
        .border_color(tokens.border)
}

impl MergeView {
    /// Which file and which of its conflicts.
    pub(super) fn head(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let count = self.session().map(|session| {
            let solving = session.read(cx).solving.read(cx);
            let (all, open) = (solving.merge().conflicts().len(), solving.merge().open());
            let current = solving.current().map_or(0, |at| at + 1);
            let label = match open {
                0 => t("merge.countDone").with("n", current).with("all", all),
                open => t("merge.count").with("n", current).with("all", all).with("open", open),
            };
            (SharedString::from(label.text(&texts(cx))), open)
        });
        let ask = count.as_ref().map(|(_, open)| *open).map(|open| self.ask_button(open, cx));
        let is_open = count.is_some();
        let step =
            |step| cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| this.step(step, cx));
        let (previous, next) = (step(Step::Previous), step(Step::Next));
        let (repo, path) = (self.repo.clone(), self.file.clone());
        let has_file = !matches!(self.stage, Stage::Solved(_));
        bar(cx)
            .child(
                IconButton::new("close-merge", IconName::Back, cx.t("diffSurface.backTitle"))
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
            .child(
                mono(div(), cx)
                    .id("merge-file")
                    .flex_1()
                    .min_w(px(60.))
                    .truncate()
                    .tooltip(tooltip(self.file.clone()))
                    .child(self.file.clone()),
            )
            .children(count.map(|(text, open)| {
                div()
                    .id("merge-count")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .flex_none()
                    .text_size(tokens.text_md)
                    .text_color(if open == 0 { tokens.green } else { tokens.fg_dim })
                    .child(text)
            }))
            .when(is_open, |this| {
                this.child(
                    IconButton::new("previous", IconName::Up, cx.t("merge.previous"))
                        .tooltip(format!("{} (Shift+F7)", cx.t("merge.previous")))
                        .on_click(previous),
                )
                .child(
                    IconButton::new("next", IconName::Down, cx.t("merge.next"))
                        .tooltip(format!("{} (F7)", cx.t("merge.next")))
                        .on_click(next),
                )
                .child(
                    Compact::new("again", cx.t("merge.again"), (8., 4.))
                        .tooltip(cx.t("merge.againTooltip"))
                        .on_click(cx.listener(|this, _, window, cx| this.start_again(window, cx))),
                )
            })
            .when(is_open && has_file, |this| {
                this.child(
                    Compact::new("tool", cx.t("tabs.changes.openInTool"), (8., 4.))
                        .tooltip(cx.t("tabs.changes.openInToolTitle"))
                        .on_click(move |_, window, cx| changes::open_tool(&repo, &path, window, cx)),
                )
            })
            .children(ask)
    }

    /// What the user has to know before saving.
    pub(super) fn notice(&self, session: &Entity<Session>, cx: &App) -> Option<AnyElement> {
        let session = session.read(cx);
        let text = match () {
            () if session.is_gone && self.is_in_conflict() => cx.t("merge.nextConflict"),
            () if session.is_gone => cx.t("merge.gone"),
            () if session.is_changed => cx.t("merge.changed"),
            () if session.is_from_versions => cx.t("merge.fromVersions"),
            () => return None,
        };
        let tokens = tokens(cx);
        Some(
            div()
                .id("merge-notice")
                .test_support()
                .role(Role::Status)
                .aria_label(text.clone())
                .flex_none()
                .px(px(12.))
                .py(px(6.))
                .bg(tokens.bg_alt)
                .border_b_1()
                .border_color(tokens.border)
                .text_size(tokens.text_md)
                .text_color(tokens.amber)
                .child(text)
                .into_any_element(),
        )
    }

    /// Whose the sides are. Git swaps them in a rebase, so only the names tell.
    pub(super) fn names(&self, session: &Entity<Session>, cx: &mut Context<Self>) -> impl IntoElement {
        let names = session.read(cx).names.clone();
        let has_open = session.read(cx).solving.read(cx).merge().open() > 0;
        let border = tokens(cx).border;
        div()
            .flex_none()
            .w_full()
            .flex()
            .child(self.name(names.ours, Side::Ours, has_open, cx))
            .child(div().flex_none().w(px(1.)).bg(border))
            .child(self.name(names.theirs, Side::Theirs, has_open, cx))
    }

    fn name(
        &self,
        (name, rest): (SharedString, SharedString),
        side: Side,
        has_open: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tokens = tokens(cx);
        let (id, whose, button) = match side {
            Side::Ours => ("ours-name", cx.t("tabs.changes.ours"), "all-ours"),
            Side::Theirs => ("theirs-name", cx.t("tabs.changes.theirs"), "all-theirs"),
        };
        let label = format!("{whose}: {name} {rest}");
        let colour = Whose::from(side).colour(&tokens);
        let hint = t("merge.takeAllOf").with("name", &name).text(&texts(cx));
        div()
            .id(id)
            .test_support()
            .role(Role::Group)
            .aria_label(label.trim_end().to_owned())
            .relative()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(4.))
            .bg(tokens.bg_alt)
            .border_b_1()
            .border_color(tokens.border)
            .text_size(tokens.text_md)
            .child(edge(side.into(), cx))
            .child(caps(whose, cx).flex_none().text_color(colour).font_weight(tokens.semibold))
            .child(
                div()
                    .id("name")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap(px(6.))
                    .overflow_hidden()
                    .tooltip(tooltip(format!("{name} {rest}")))
                    .child(
                        div()
                            .flex_none()
                            .max_w_full()
                            .truncate()
                            .font_weight(tokens.medium)
                            .text_color(colour)
                            .child(name),
                    )
                    .child(div().flex_1().min_w_0().truncate().text_color(tokens.fg_dim).child(rest)),
            )
            .child(
                Compact::new(button, cx.t("merge.takeAll"), (8., 2.))
                    .tooltip(hint)
                    .disabled(!has_open)
                    .on_click(cx.listener(move |this, _, window, cx| this.take_all(side, window, cx))),
            )
    }

    pub(super) fn result_head(&self, session: &Entity<Session>, cx: &mut Context<Self>) -> impl IntoElement {
        let (state, open, is_saving, is_unsaved, has_both) = {
            let session = session.read(cx);
            let solving = session.solving.read(cx);
            let merge = solving.merge();
            let state = solving.current().and_then(|at| merge.conflicts().get(at)).map(|of| of.state.clone());
            let has_both = match &state {
                Some(State::Taken { lines }) => {
                    let has = |of| lines.iter().any(|(side, _)| *side == of);
                    has(Side::Ours) && has(Side::Theirs)
                }
                _ => false,
            };
            (state, merge.open(), session.is_saving, session.is_unsaved(cx), has_both)
        };
        let resolve_hint = match open {
            0 => cx.t("merge.saveAndResolveHint"),
            open => t("merge.stillOpen").with("n", open).text(&texts(cx)).into(),
        };
        let is_decided = state.as_ref().is_some_and(|state| *state != State::Open);
        let result = Whose::Result.colour(&tokens(cx));
        let caption = caps(cx.t("merge.resultHead"), cx).flex_none().font_weight(tokens(cx).semibold);
        bar(cx)
            .relative()
            .child(edge(Whose::Result, cx))
            .child(caption.text_color(result))
            .children(is_unsaved.then(|| {
                let text = cx.t("merge.unsaved");
                div()
                    .id("merge-unsaved")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .text_size(tokens(cx).text_sm)
                    .text_color(tokens(cx).amber)
                    .child(text)
            }))
            .child(div().flex_1())
            .child(
                Compact::new("neither", cx.t("merge.neither"), (8., 4.))
                    .tooltip(cx.t("merge.neitherTitle"))
                    .disabled(state.is_none() || state == Some(State::Neither))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.decide(window, cx, |merge, at| {
                            merge.take_neither(at);
                        });
                    })),
            )
            .child(
                Compact::new("swap", cx.t("merge.swap"), (8., 4.))
                    .tooltip(cx.t("merge.swapTitle"))
                    .disabled(!has_both)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.decide(window, cx, |merge, at| {
                            merge.swap(at);
                        });
                    })),
            )
            .child(
                Compact::new("reopen", cx.t("merge.reopen"), (8., 4.))
                    .tooltip(cx.t("merge.reopenTitle"))
                    .disabled(!is_decided)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.decide(window, cx, |merge, at| {
                            merge.reopen(at);
                        });
                    })),
            )
            .child(
                Compact::new("save", cx.t("common.save"), (10., 4.))
                    .tooltip("Ctrl+S")
                    .disabled(is_saving)
                    .on_click(cx.listener(|this, _, window, cx| this.save(false, window, cx))),
            )
            .child(
                Compact::new("resolve", cx.t("merge.saveAndResolve"), (10., 4.))
                    .success()
                    .fit()
                    .tooltip(resolve_hint)
                    .disabled(open > 0 || is_saving)
                    .on_click(cx.listener(|this, _, window, cx| this.save(true, window, cx))),
            )
    }
}
