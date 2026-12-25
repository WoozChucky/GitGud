//! What belongs to the profile or the program and changes more often than the
//! rest of the model, each as an entity of its own: a letter typed into a
//! commit message must not draw the tabs again.

use gpui::{prelude::*, App};
use gud_ui_core::drafts::{CommitDraft, Drafts};
use gud_ui_core::notices::{Facts, Notice, Notices};
use gud_ui_core::Save;

use super::{now, unsent};
use crate::memory;

/// Commit messages that are not finished, by the path of their repository.
#[derive(Default)]
pub struct DraftStore(Drafts);

impl DraftStore {
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        self.0 = Drafts::load(memory::all(cx));
        cx.notify();
    }

    pub fn get(&self, path: &str) -> &CommitDraft {
        self.0.get(path)
    }

    /// For what is only looked at, such as whether there is something to undo.
    pub fn drafts(&self) -> &Drafts {
        &self.0
    }

    pub fn edit(&mut self, path: &str, change: impl FnOnce(&mut CommitDraft), cx: &mut Context<Self>) {
        self.change(cx, |drafts| (drafts.edit(path, change), ()));
    }

    /// Called with every look at the repository, so only a change draws anything.
    pub fn suggest(&mut self, path: &str, message: Option<&str>, cx: &mut Context<Self>) {
        let save = self.0.suggest(path, message);
        if save.is_some() {
            memory::set(save, cx);
            cx.notify();
        }
    }

    /// For everything else [`Drafts`] can do: it gives back what to remember,
    /// and an answer.
    pub fn change<R>(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Drafts) -> (Option<Save>, R),
    ) -> R {
        let (save, answer) = change(&mut self.0);
        memory::set(save, cx);
        cx.notify();
        answer
    }
}

/// What happened while nobody was looking.
#[derive(Default)]
pub struct NoticeStore(Notices);

impl NoticeStore {
    pub(super) fn load(&mut self, profile: &str, cx: &mut Context<Self>) {
        let saved = memory::get(&format!("gg.notices.{profile}"), cx);
        self.change(cx, |notices| notices.load(profile, saved.as_ref()));
        cx.notify();
    }

    pub fn items(&self) -> &[Notice] {
        self.0.items()
    }

    pub fn unread(&self) -> usize {
        self.0.unread()
    }

    /// The number at the bell.
    pub fn badge(&self) -> Option<String> {
        self.0.badge()
    }

    /// `read` for what the user has seen as a message already.
    pub fn add(&mut self, facts: Facts, read: bool, cx: &mut Context<Self>) {
        self.change(cx, |notices| notices.add(now(), facts, read));
    }

    /// Any other change; it gives back what to remember.
    pub fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Notices) -> Option<Save>) {
        let save = change(&mut self.0);
        if save.is_some() {
            memory::set(save, cx);
            cx.notify();
        }
    }
}

/// Removes what a profile leaves behind. Older versions use its id again.
pub(super) fn forget_profile(id: &str, cx: &mut App) {
    memory::set(gud_ui_core::notices::forget(id), cx);
    memory::set(gud_ui_core::news::forget(id), cx);
    unsent(cx).update(cx, |unsent, _| unsent.forget_profile(id));
    crate::merge::forget_profile(id, cx);
}
