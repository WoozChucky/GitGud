//! The button that lets the AI write the message of the next commit.
//!
//! The answer goes to the draft of the repository it is about, whatever is
//! shown by then. What was typed meanwhile stays, and the message is offered.

use std::collections::HashMap;

use gpui::{div, prelude::*, px, App, Entity, Global, Subscription, Task};
use gud_ui_core::changes::split;
use gud_ui_core::composer::{scope, Files};
use gud_ui_core::drafts::{Drafts, Request, Written};
use gud_ui_core::Save;

use super::{ask, can_ask, Question};
use crate::app::{drafts, tell_error, AppModel, RepoState};
use crate::texts::{texts, Translate as _};
use crate::ui::{Button, ButtonKind, WriteButton, WritePress, Writing};

/// What is being written, by the path of its repository. Dropping one ends its
/// request.
#[derive(Default)]
struct Running(HashMap<String, (Task<()>, Subscription)>);

impl Global for Running {}

/// `files` are those that the commit button speaks of.
pub fn write_button(repo: &Entity<RepoState>, files: Files, cx: &App) -> impl IntoElement {
    let (state, store) = (repo.read(cx), drafts(cx));
    let (path, drafts) = (state.path(), store.read(cx).drafts());
    let provider = AppModel::get(cx).read(cx).ai().map(str::to_owned);
    let writing = match &provider {
        _ if drafts.is_writing(path) => Writing::Running,
        None => Writing::SetUp,
        Some(_) => Writing::Ready { can_undo: drafts.can_undo(path) },
    };
    let title = texts(cx).with("tabs.changes.writeTitle", &[("provider", &provider.unwrap_or_default())]);
    let is_idle = state.is_committing() || scope(drafts.get(path), &files).is_none();
    let of = repo.clone();
    let press = move |press, _: &mut _, cx: &mut App| match press {
        WritePress::SetUp => {
            can_ask(cx);
        }
        WritePress::Write => write(&of, files, cx),
        WritePress::Stop => change(&of, cx, |drafts, path| {
            drafts.stop_writing(path);
            None
        }),
        WritePress::Undo => change(&of, cx, Drafts::undo_writing),
    };
    let offered = (drafts.is_offered(path) && !drafts.is_writing(path)).then(|| {
        let of = repo.clone();
        Button::new("use-written", cx.t("writing.use"))
            .kind(ButtonKind::Ghost)
            .tooltip(cx.t("writing.useTitle"))
            .on_click(move |_, _, cx| change(&of, cx, Drafts::take_offered))
    });
    let button = WriteButton::new("write-message", writing, title, press, cx).lit().disabled(is_idle);
    div().flex().flex_wrap().items_center().gap(px(6.)).children(offered).child(button)
}

fn change(repo: &Entity<RepoState>, cx: &mut App, change: impl FnOnce(&mut Drafts, &str) -> Option<Save>) {
    let path = repo.read(cx).path().to_owned();
    drafts(cx).update(cx, |store, cx| store.change(cx, |drafts| (change(drafts, &path), ())));
}

fn write(repo: &Entity<RepoState>, files: Files, cx: &mut App) {
    if !can_ask(cx) {
        return;
    }
    let path = repo.read(cx).path().to_owned();
    let store = drafts(cx);
    let request =
        store.update(cx, |store, cx| store.change(cx, |drafts| (None, drafts.start_writing(&path))));
    let (of, key) = (repo.clone(), path.clone());
    let task = cx.spawn(async move |cx| {
        let answer = message(&of, files, cx).await;
        cx.update(|cx| has_answer(&key, request, answer, cx));
    });
    // Stopped, committed or answered: whatever ends it is known there.
    let of = path.clone();
    let end = cx.observe(&store, move |store, cx| {
        if store.read(cx).drafts().is_writing(&of) {
            return;
        }
        let of = of.clone();
        // It may be the task itself that says so.
        cx.defer(move |cx| {
            if !drafts(cx).read(cx).drafts().is_writing(&of) {
                cx.default_global::<Running>().0.remove(&of);
            }
        });
    });
    cx.default_global::<Running>().0.insert(path, (task, end));
}

/// None when there is nothing left to write about, or nobody to ask any more.
async fn message(
    repo: &Entity<RepoState>,
    mut files: Files,
    cx: &mut gpui::AsyncApp,
) -> Result<Option<String>, String> {
    let profile = cx.update(|cx| AppModel::get(cx).read(cx).ticket());
    let turn = cx.update(|cx| {
        let repo = repo.read(cx);
        repo.index_turn_now().is_err().then(|| repo.index_turn())
    });
    if let Some(turn) = turn {
        // Files are on their way from one list to the other. It is about those
        // that a commit would take by then.
        drop(turn.await);
        let (core, path) = cx.update(|cx| {
            let repo = repo.read(cx);
            (repo.bridge().core().clone(), repo.path().to_owned())
        });
        let status = core.run(|core| async move { core.repo_status(path).await }).await?;
        files = Files { is_merge: files.is_merge, ..Files::from(&split(&status)) };
    }
    let answer = cx.update(|cx| {
        // The next profile may have another provider.
        if !profile.holds() || AppModel::get(cx).read(cx).is_switching() {
            return None;
        }
        let draft = drafts(cx).read(cx).get(repo.read(cx).path()).clone();
        let scope = scope(&draft, &files)?;
        Some(ask(repo.read(cx), Question::Message { scope, draft: draft.message() }))
    });
    match answer {
        Some(answer) => answer.await.map(Some),
        None => Ok(None),
    }
}

fn has_answer(path: &str, request: Request, answer: Result<Option<String>, String>, cx: &mut App) {
    let written = drafts(cx).update(cx, |store, cx| {
        store.change(cx, |drafts| {
            let message = answer.as_ref().ok().and_then(Option::as_deref);
            match drafts.finish_writing(path, request, message) {
                Written::Text(save) => (save, None),
                Written::Failed => (None, answer.as_ref().err().cloned()),
                Written::Offered | Written::Unwanted => (None, None),
            }
        })
    });
    if let Some(error) = written {
        tell_error(error, cx);
    }
}
