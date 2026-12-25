//! The issues of a repository, in the sidebar; for Azure DevOps the work items
//! of its project.

use gpui::{prelude::*, App, Context, Entity, Subscription, Window};
use gud_integrations::Issue;
use gud_ui_core::hosting::Why;

use super::{loading, not_yet, notice, HostList, Panel};
use crate::app::RepoState;
use crate::texts::{texts, Translate as _};
use crate::ui::{EmptyState, IconName};

/// How many the host is asked for.
const LIMIT: u32 = 100;

pub struct IssuesPanel {
    issues: Entity<HostList<Issue>>,
    _changes: Subscription,
}

impl IssuesPanel {
    pub fn new(repo: &Entity<RepoState>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let issues = cx.new(|_| {
            HostList::new(repo, |core, path| async move {
                core.repo_issues(path, "open".to_owned(), Some(LIMIT)).await
            })
        });
        let changes = cx.observe(&issues, |_, _, cx| cx.notify());
        Self { issues, _changes: changes }
    }
}

impl Panel for IssuesPanel {
    fn count(&self, cx: &App) -> Option<usize> {
        self.issues.read(cx).list().count()
    }

    fn ask(&mut self, why: Why, is_visible: bool, cx: &mut Context<Self>) {
        self.issues.update(cx, |issues, cx| issues.ask(why, is_visible, cx));
    }
}

impl Render for IssuesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = self.issues.read(cx).list();
        if let Some(problem) = list.problem() {
            let again = self.issues.clone();
            let retry = move |_: &mut Window, cx: &mut App| {
                again.update(cx, |list, cx| list.ask(Why::Refresh, true, cx))
            };
            return notice(problem, IconName::Ring, retry, cx);
        }
        match list.count() {
            None => loading(cx),
            Some(0) => {
                let title =
                    texts(cx).with("tabs.issues.noIssues", &[("state", &cx.t("tabs.pulls.stateOpen"))]);
                EmptyState::new(IconName::Ring, title).compact().into_any_element()
            }
            Some(_) => not_yet(IconName::Ring),
        }
    }
}
