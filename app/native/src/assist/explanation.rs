//! The dialog with what the AI says about changes.

use gpui::{
    div, prelude::*, px, App, Context, Entity, FocusHandle, Global, Role, ScrollHandle, SharedString,
    Subscription, Task, Window,
};
use gpui_base::{Scrollbar, TestSupportExt as _};
use gud_markdown::Breaks;

use super::{ask, can_ask, Question};
use crate::app::{actions, flow, AppModel, RepoState};
use crate::overlay::{self, title, Modal, ModalId};
use crate::texts::{error_text, Translate as _};
use crate::theme::tokens;
use crate::ui::{is_ringed, one_line, ring, scroll_by_key, visible, Button, Live, Markdown, Spinner};

/// More of an answer is not said by itself. All of it can be read.
const LONGEST_SAID: usize = 2000;

/// Shows what changed in `target`, `commit:<oid>` or `range:<from>..<to>`.
/// `subject` is what the user knows it by.
pub fn explain(repo: &Entity<RepoState>, target: String, subject: String, window: &mut Window, cx: &mut App) {
    let head = cx.t("settings.ai.explainTitle");
    show(repo, head, Some(subject), Question::Explain { target }, None, window, cx);
}

/// Suggests another message for the last commit, to amend it with.
pub fn recompose(repo: &Entity<RepoState>, oid: String, window: &mut Window, cx: &mut App) {
    let head = cx.t("modal.recomposeCommit");
    show(repo, head, None, Question::Reword { oid: oid.clone() }, Some(oid), window, cx);
}

enum Answer {
    Waiting,
    Text(Entity<Markdown>),
    Failed(SharedString),
}

struct Explanation {
    repo: Entity<RepoState>,
    title: SharedString,
    subject: Option<SharedString>,
    answer: Answer,
    id: ModalId,
    close: FocusHandle,
    /// Of the answer, which scrolls.
    text: FocusHandle,
    scroll: ScrollHandle,
    /// Goes with the dialog, and the request with it.
    _request: Task<()>,
    _profile: Subscription,
}

/// The one that is open.
struct Open(ModalId);

impl Global for Open {}

/// `amends` is the commit that the answer is a new message for: it goes into a
/// form in place of this dialog.
fn show(
    repo: &Entity<RepoState>,
    title: SharedString,
    subject: Option<String>,
    question: Question,
    amends: Option<String>,
    window: &mut Window,
    cx: &mut App,
) {
    if !can_ask(cx) {
        return;
    }
    let answer = ask(repo.read(cx), question);
    let (repo, label) = (repo.clone(), title.clone());
    // Once the click is over that asks for it.
    window.defer(cx, move |window, cx| {
        if let Some(Open(old)) = cx.try_global::<Open>() {
            overlay::close_modal(*old, window, cx);
        }
        let view = cx.new(|cx| {
            let request = cx.spawn_in(window, async move |this, cx| {
                let answer = answer.await;
                let _ = this.update_in(cx, |this: &mut Explanation, window, cx| {
                    this.has_answer(answer, amends, window, cx);
                });
            });
            let profile = AppModel::get(cx).read(cx).ticket();
            Explanation {
                repo,
                title,
                subject: subject.map(|subject| one_line(&subject)),
                answer: Answer::Waiting,
                id: ModalId::NONE,
                close: cx.focus_handle(),
                text: cx.focus_handle().tab_stop(true),
                scroll: ScrollHandle::new(),
                _request: request,
                // It is about a repository of this profile.
                _profile: cx.observe_in(&AppModel::get(cx), window, move |this, _, window, cx| {
                    if !profile.holds() {
                        this.close(window, cx);
                    }
                }),
            }
        });
        let first = view.read(cx).close.clone();
        let modal = Modal::new(label, view.clone(), first).width(px(720.)).gap(px(14.)).close_on_backdrop();
        let id = overlay::open_modal(modal, window, cx);
        cx.set_global(Open(id));
        view.update(cx, |view, _| view.id = id);
    });
}

impl Explanation {
    /// Not from inside of its own update.
    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        window.defer(cx, move |window, cx| overlay::close_modal(id, window, cx));
    }

    fn has_answer(
        &mut self,
        answer: Result<String, String>,
        amends: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.answer = match (answer, amends) {
            (Err(error), _) => Answer::Failed(visible(&error_text(&error, cx)).into()),
            (Ok(text), None) => Answer::Text(cx.new(|cx| Markdown::new(text, Breaks::Joined, cx))),
            (Ok(message), Some(oid)) => {
                self.close(window, cx);
                let repo = self.repo.clone();
                window.defer(cx, move |window, cx| {
                    flow::start(&repo, window, cx, async move |flow| {
                        actions::reword(flow, gud_ui_core::t("modal.recomposeCommit"), oid, message);
                    });
                });
                return;
            }
        };
        cx.notify();
    }
}

impl Render for Explanation {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let subject = self.subject.clone().map(|subject| {
            let line = div().mt(px(3.)).truncate().text_color(tokens.fg_dim);
            let line = line.id("subject").test_support().role(Role::Label).aria_label(subject.clone());
            line.tooltip(crate::ui::tooltip(subject.clone())).child(subject)
        });
        let head = div().flex_none().min_w_0().child(title(self.title.clone(), cx)).children(subject);
        let field = || {
            div()
                .px(px(18.))
                .py(px(14.))
                .border_1()
                .border_color(tokens.border)
                .rounded(tokens.radius_sm)
                .bg(tokens.bg_input)
        };
        let body = match &self.answer {
            Answer::Waiting => {
                let text = cx.t("settings.ai.thinking");
                let waits = field().id("waiting").test_support().role(Role::Status).aria_label(text.clone());
                let waits = waits.flex().items_center().gap(px(8.)).text_color(tokens.fg_dim);
                Live::polite(waits.child(Spinner::new("spinner")).child(text)).into_any_element()
            }
            Answer::Failed(error) => {
                let text = div().id("error").test_support().role(Role::Alert).aria_label(error.clone());
                Live::assertive(text.text_color(tokens.red).child(error.clone())).into_any_element()
            }
            Answer::Text(text) => {
                // The head and the buttons stay in view.
                let most = window.viewport_size().height * 0.82 - px(150.);
                // The dialog was opened long before, so nobody would notice.
                let said = text.read(cx).said(LONGEST_SAID);
                let said = (!said.is_empty()).then(|| {
                    let said = div().id("said").test_support().role(Role::Status).aria_label(said);
                    Live::polite(said.absolute().size_0())
                });
                div()
                    .relative()
                    .children(said)
                    .child(
                        field()
                            .id("answer")
                            .test_support()
                            .role(Role::Document)
                            .aria_label(self.title.clone())
                            .track_focus(&self.text)
                            .max_h(most)
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(text.clone()),
                    )
                    .child(Scrollbar::vertical(&self.scroll))
                    .when(is_ringed(&self.text, window, cx), |this| {
                        this.child(ring(0., tokens.radius_sm, cx))
                    })
                    .into_any_element()
            }
        };
        let copy = match &self.answer {
            Answer::Text(text) => {
                let text = text.clone();
                let copy = Button::new("copy", cx.t("menu.copy"));
                Some(copy.on_click(move |_, _, cx| actions::copy(text.read(cx).text().to_string(), cx)))
            }
            _ => None,
        };
        let close = Button::new("close", cx.t("common.close"))
            .track_focus(&self.close)
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        div()
            // Also while a button has the keyboard, for that is where it begins.
            .on_key_down(cx.listener(|this, event, window, cx| {
                let with_space = this.text.is_focused(window);
                if scroll_by_key(event, with_space, &this.scroll, window) {
                    cx.stop_propagation();
                }
            }))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(head)
            .child(body)
            .child(overlay::actions().children(copy).child(close))
    }
}
