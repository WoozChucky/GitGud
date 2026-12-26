//! "Auto-resolve with AI": what is asked, and what becomes of the answer. It goes
//! into the result, marked as a suggestion, and nowhere else.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{div, prelude::*, px, Context, Entity, Role, SharedString, Subscription, Task, Window};
use gpui_base::TestSupportExt as _;
use gud_app::account::OTHER_CONFLICT;
use gud_app::ai::{Answer, Solutions, AROUND};
use gud_ui_core::{t, Label, Question};

use super::colours::Whose;
use super::session::Session;
use super::solving::{Said, Solving};
use super::MergeView;
use crate::app::{tell, tell_error, ticket, AppModel};
use crate::assist;
use crate::changes::Compact;
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{one_line, Button, Icon, IconName, Live};

/// How often it is tried again while a character is being composed.
const SOON: Duration = Duration::from_millis(100);

/// The AI works on conflicts of a file. Dropping it ends the request.
pub(super) struct Asking {
    /// Which it is about. After "Start again" there is another one.
    session: Entity<Session>,
    count: usize,
    task: Task<()>,
    _profile: Subscription,
}

impl MergeView {
    /// Asks about all conflicts that are open now.
    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !assist::can_ask(cx) {
            return;
        }
        let Some(session) = self.session().cloned() else { return };
        if session.read(cx).is_gone {
            return;
        }
        let solving = session.read(cx).solving.clone();
        let open = solving.update(cx, |solving, cx| solving.open_conflicts(window, cx));
        if open.is_empty() {
            return;
        }
        let (stages, count) = (session.read(cx).stages.clone(), open.len());
        let answer = assist::solve(self.repo.read(cx), self.file.clone(), stages, open);
        let task = cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            // What is being composed is no text yet, and would be lost.
            while let Ok(true) = this.update(cx, |this, cx| this.is_composing(cx)) {
                cx.background_executor().timer(SOON).await;
            }
            let _ = this.update_in(cx, |this, window, cx| this.has_answer(answer, window, cx));
        });
        let profile = ticket(cx);
        let end = cx.observe(&AppModel::get(cx), move |this, _, cx| {
            if !profile.holds() {
                this.stop_asking(cx);
            }
        });
        self.asking = Some(Asking { session, count, task, _profile: end });
        cx.notify();
    }

    fn is_composing(&self, cx: &gpui::App) -> bool {
        self.solving(cx).is_some_and(|solving| solving.read(cx).field().read(cx).is_composing(cx))
    }

    pub(super) fn stop_asking(&mut self, cx: &mut Context<Self>) {
        if self.asking.take().is_some() {
            cx.notify();
        }
    }

    /// Ends the request when nobody can use its answer any more.
    pub(super) fn follow_asking(&mut self, cx: &mut Context<Self>) {
        let Some(asking) = &self.asking else { return };
        let session = asking.session.read(cx);
        let is_other = self.session() != Some(&asking.session) || session.is_gone;
        if is_other || session.solving.read(cx).merge().open() == 0 {
            self.stop_asking(cx);
        }
    }

    fn has_answer(&mut self, answer: Result<Solutions, String>, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_asking(cx);
        let Some(asking) = self.asking.take() else { return };
        // It is what runs here.
        asking.task.detach();
        cx.notify();
        let solutions = match answer {
            Ok(solutions) => solutions,
            Err(error) if error == OTHER_CONFLICT => return tell(cx.t("merge.ai.other"), cx),
            Err(error) => return tell_error(error, cx),
        };
        let mut said = HashMap::new();
        for (number, answer) in solutions.answers {
            let is = match answer {
                Answer::Lines { lines, reason } => Said::Lines(lines, reason),
                Answer::Undecided { reason } => Said::Undecided(reason),
                Answer::Unusable => Said::Unusable,
            };
            said.insert(number as usize - 1, is);
        }
        said.extend(solutions.too_long.into_iter().map(|number| (number as usize - 1, Said::TooLong)));
        let count = |is: fn(&Said) -> bool| said.values().filter(|said| is(said)).count();
        let others = [
            (t("merge.ai.doneUndecided"), count(|said| matches!(said, Said::Undecided(_)))),
            (t("merge.ai.doneUnusable"), count(|said| *said == Said::Unusable)),
            (t("merge.ai.doneTooLong"), count(|said| *said == Said::TooLong)),
        ];
        let solving = asking.session.read(cx).solving.clone();
        let done = solving.update(cx, |solving, cx| solving.suggest(said, window, cx));
        let parts =
            [(t("merge.ai.done"), done)].into_iter().chain(others.into_iter().filter(|(_, n)| *n > 0));
        let parts: Vec<_> = parts.map(|(label, n)| label.with("n", n).text(&texts(cx))).collect();
        tell(parts.join(", "), cx);
    }

    /// Beside "Open in tool". While the AI works it ends that.
    pub(super) fn ask_button(&self, open: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let button = |label| Button::new("ask-ai", label);
        if let Some(asking) = &self.asking {
            let waiting = t("merge.ai.waiting").with("n", asking.count).text(&texts(cx));
            let stop = cx.listener(|this, _, _, cx| this.stop_asking(cx));
            let status = div().id("asking").test_support().role(Role::Status).aria_label(waiting.clone());
            let status = status.flex_none().text_size(tokens(cx).text_md).text_color(tokens(cx).fg_dim);
            return div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(Live::polite(status.child(waiting)))
                .child(button(cx.t("common.cancel")).busy().on_click(stop));
        }
        let provider = AppModel::get(cx).read(cx).ai().map(str::to_owned);
        let title: SharedString = match &provider {
            None => cx.t("merge.ai.setUpTitle"),
            Some(_) if open == 0 => cx.t("merge.ai.nothingOpen"),
            Some(provider) => {
                let title = t("merge.ai.resolveTitle").with("provider", provider).with("lines", AROUND);
                title.text(&texts(cx)).into()
            }
        };
        let is_gone = self.session().is_none_or(|session| session.read(cx).is_gone);
        let ask = cx.listener(|this, _, window, cx| this.ask(window, cx));
        let button = button(cx.t("merge.ai.resolve")).icon(IconName::Sparkle).icon_lit(true);
        // Its own answer may leave nothing open, and the keyboard is on it.
        div().child(button.tooltip(title).disabled(is_gone).resting(open == 0).on_click(ask))
    }

    /// What the AI has said about the conflict that is looked at.
    pub(super) fn said(&self, solving: &Entity<Solving>, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let said = solving.read(cx).said()?;
        let because = |alone: Label, because: Label, reason: &Option<String>| match reason {
            Some(reason) => because.with("reason", one_line(reason)),
            None => alone,
        };
        let text: Label = match said {
            Said::Lines(_, reason) => {
                because(t("merge.ai.suggested"), t("merge.ai.suggestedBecause"), reason)
            }
            Said::Undecided(reason) => {
                because(t("merge.ai.undecided"), t("merge.ai.undecidedBecause"), reason)
            }
            Said::Unusable => t("merge.ai.unusable"),
            Said::TooLong => t("merge.ai.tooLong"),
        };
        let is_suggested = matches!(said, Said::Lines(..));
        let text = SharedString::from(text.text(&texts(cx)));
        let tokens = tokens(cx);
        let keep = is_suggested.then(|| {
            let keep = Compact::new("keep", cx.t("merge.ai.keep"), (8., 2.));
            keep.tooltip(cx.t("merge.ai.keepTitle")).on_click(cx.listener(|this, _, window, cx| {
                if let Some(solving) = this.solving(cx) {
                    solving.update(cx, |solving, cx| solving.keep(window, cx));
                }
            }))
        });
        let words = div().id("merge-said").test_support().role(Role::Status).aria_label(text.clone());
        Some(
            div()
                .flex_none()
                .w_full()
                // As high as with its button, or the lines below it would jump.
                .min_h(px(30.))
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(4.))
                .bg(tokens.bg_alt)
                .border_b_1()
                .border_color(tokens.border)
                .text_size(tokens.text_md)
                .child(Icon::new(IconName::Sparkle).size(px(14.)).colour(Whose::Result.colour(&tokens)))
                .child(Live::polite(words.flex_1().min_w_0().text_color(tokens.fg_soft).child(text)))
                .children(keep),
        )
    }
}

/// Before a file is marked as solved with so many suggestions in it that nobody has
/// looked at. `yes` is what the button is called.
pub(crate) fn is_unseen(path: &str, count: usize, yes: Label) -> Question {
    Question {
        title: t("merge.ai.unseenTitle"),
        message: t("merge.ai.unseenHint").with("path", path).with("n", count),
        yes: Some(yes),
        danger: false,
    }
}
