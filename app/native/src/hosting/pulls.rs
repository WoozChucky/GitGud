//! The pull requests of a repository, in the sidebar.

use gpui::{prelude::*, App, Context, Entity, Subscription, Window};
use gud_integrations::PullRequest;
use gud_ui_core::hosting::Why;

use super::{loading, not_yet, notice, HostList, Panel};
use crate::app::RepoState;
use crate::texts::{texts, Translate as _};
use crate::ui::{EmptyState, IconName};

/// How many the host is asked for.
const LIMIT: u32 = 50;

pub struct PullsPanel {
    pulls: Entity<HostList<PullRequest>>,
    /// The one whose detail is open.
    shown: Option<PullRequest>,
    _changes: Subscription,
}

impl PullsPanel {
    pub fn new(repo: &Entity<RepoState>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let pulls = cx.new(|_| {
            HostList::new(repo, |core, path| async move {
                core.repo_pulls(path, "open".to_owned(), Some(LIMIT)).await
            })
        });
        let changes = cx.observe(&pulls, |_, _, cx| cx.notify());
        Self { pulls, shown: None, _changes: changes }
    }

    /// Opens the detail of one, also of one that is not in the list. It comes
    /// from the focus view, the bell, and whoever has just made one.
    pub fn show(&mut self, pull: PullRequest, _: &mut Window, cx: &mut Context<Self>) {
        self.shown = Some(pull);
        cx.notify();
    }

    pub fn shown(&self) -> Option<&PullRequest> {
        self.shown.as_ref()
    }
}

impl Panel for PullsPanel {
    fn count(&self, cx: &App) -> Option<usize> {
        self.pulls.read(cx).list().count()
    }

    fn ask(&mut self, why: Why, is_visible: bool, cx: &mut Context<Self>) {
        self.pulls.update(cx, |pulls, cx| pulls.ask(why, is_visible, cx));
    }
}

impl Render for PullsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = self.pulls.read(cx).list();
        if let Some(problem) = list.problem() {
            let again = self.pulls.clone();
            let retry = move |_: &mut Window, cx: &mut App| {
                again.update(cx, |list, cx| list.ask(Why::Refresh, true, cx))
            };
            return notice(problem, IconName::Pulls, retry, cx);
        }
        match list.count() {
            None => loading(cx),
            Some(0) => {
                let title = texts(cx).with("tabs.pulls.noPrs", &[("state", &cx.t("tabs.pulls.stateOpen"))]);
                EmptyState::new(IconName::Pulls, title).compact().into_any_element()
            }
            Some(_) => not_yet(IconName::Pulls),
        }
    }
}
