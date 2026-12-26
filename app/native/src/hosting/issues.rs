//! The issues of a repository, in the sidebar; for Azure DevOps the work items
//! of its project. One of them opens in a dialog.

use std::rc::Rc;

use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, Role, SharedString, Subscription, WeakEntity,
    Window,
};
use gpui_base::TestSupportExt as _;
use gud_app::hosting::Host;
use gud_app::Core;
use gud_integrations::{Issue, IssueState};
use gud_ui_core::hosting::{matches, LineIds, Why};

use super::issue_dialog::{self, IssueDialog};
use super::{loading, notice, HostList, Panel};
use crate::app::RepoState;
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    day_and_time_ago, is_ringed, label_chips, one_line, row_ring, with_focus, DetailCard, EmptyState,
    FieldEvent, HoverCard, IconButton, IconName, TextField, ToggleRow,
};

/// How many the host is asked for.
pub(super) const LIMIT: u32 = 100;

/// Which of them are listed: the name of the core, and what the user reads.
const STATES: [(IssueState, &str, &str); 2] = [
    (IssueState::Open, "open", "tabs.pulls.stateOpen"),
    (IssueState::Closed, "closed", "tabs.pulls.stateClosed"),
];

fn state_text(state: IssueState, cx: &App) -> SharedString {
    let key = STATES.iter().find(|(one, ..)| *one == state).map_or("", |(_, _, key)| *key);
    cx.t(key)
}

/// "Bug · Active" where the host has types and states of its own, else "Open".
pub(super) fn status(issue: &Issue, cx: &App) -> SharedString {
    let state = issue.status.as_deref().filter(|status| !status.is_empty());
    let state = state.map_or_else(|| state_text(issue.state, cx), one_line);
    match issue.kind.as_deref().filter(|kind| !kind.is_empty()) {
        Some(kind) => format!("{} · {state}", one_line(kind)).into(),
        None => state,
    }
}

pub(super) fn assignees(issue: &Issue, cx: &App) -> SharedString {
    let names = issue.assignees.iter().map(|user| user.login.as_str()).collect::<Vec<_>>().join(", ");
    if names.is_empty() {
        cx.t("tooltip.unassigned")
    } else {
        one_line(&names)
    }
}

/// A line of the list, with its texts as they are shown.
struct Row {
    id: u64,
    issue: Issue,
    number: SharedString,
    title: SharedString,
}

impl Row {
    fn new(id: u64, issue: Issue) -> Self {
        Self { id, number: format!("#{}", issue.number).into(), title: one_line(&issue.title), issue }
    }

    /// By everything that is shown of it.
    fn is(&self, query: &str) -> bool {
        let Issue { title, author, kind, status, assignees, labels, .. } = &self.issue;
        let words = [self.number.as_str(), title, &author.login].into_iter();
        let words = words.chain(kind.as_deref()).chain(status.as_deref());
        let words = words.chain(assignees.iter().map(|user| user.login.as_str()));
        matches(query, words.chain(labels.iter().map(|label| label.name.as_str())))
    }

    fn card(&self, window: &mut Window, cx: &mut App) -> AnyElement {
        let issue = &self.issue;
        let mut facts = vec![(cx.t("tooltip.status"), status(issue, cx).into_any_element())];
        if !issue.labels.is_empty() {
            let chips = div().flex().flex_wrap().gap(px(4.)).children(label_chips(&issue.labels));
            facts.push((cx.t("tooltip.labels"), chips.into_any_element()));
        }
        facts.extend([
            (cx.t("tabs.issues.assignees"), assignees(issue, cx).into_any_element()),
            (cx.t("tabs.issues.reporter"), one_line(&issue.author.login).into_any_element()),
            (cx.t("tooltip.opened"), day_and_time_ago(&issue.created_at, cx).into_any_element()),
            (cx.t("tooltip.updated"), day_and_time_ago(&issue.updated_at, cx).into_any_element()),
        ]);
        let body = DetailCard::body(self.number.clone(), &issue.body, window, cx);
        let (title, number) = (issue.title.clone().into(), self.number.clone());
        DetailCard { title, number, facts, body }.into_any_element()
    }
}

pub struct IssuesPanel {
    repo: Entity<RepoState>,
    issues: Entity<HostList<Issue>>,
    /// In [`STATES`].
    state: usize,
    search: Entity<TextField>,
    /// Of the list that `rows` are from.
    revision: u64,
    rows: Vec<Rc<Row>>,
    ids: LineIds<u64>,
    dialog: Option<WeakEntity<IssueDialog>>,
    _changes: [Subscription; 2],
}

fn fetch(
    state: &'static str,
) -> impl Fn(Core, Host) -> futures::future::BoxFuture<'static, Result<Vec<Issue>, String>> {
    move |core, host| Box::pin(async move { core.repo_issues(host, state.to_owned(), Some(LIMIT)).await })
}

impl IssuesPanel {
    pub fn new(repo: &Entity<RepoState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let issues = cx.new(|_| HostList::new(repo, fetch("open")));
        let search = cx.new(|cx| {
            let label = cx.t("tabs.issues.searchPh");
            TextField::new(label.clone(), window, cx).placeholder(label, window, cx)
        });
        let changes = [
            cx.observe_in(&issues, window, |this, _, window, cx| this.follow(window, cx)),
            cx.subscribe(&search, |_, _, event, cx| {
                if *event == FieldEvent::Change {
                    cx.notify();
                }
            }),
        ];
        let repo = repo.clone();
        Self {
            repo,
            issues,
            state: 0,
            search,
            revision: 0,
            rows: Vec::new(),
            ids: LineIds::default(),
            dialog: None,
            _changes: changes,
        }
    }

    fn choose(&mut self, state: usize, cx: &mut Context<Self>) {
        if let Some((_, name, _)) = STATES.get(state).filter(|_| self.state != state) {
            self.state = state;
            self.issues.update(cx, |issues, cx| issues.ask_for(fetch(name), cx));
            cx.notify();
        }
    }

    fn open(&mut self, issue: Issue, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.issues.read(cx);
        let Some((host, provider)) = list.host().zip(list.provider()) else { return };
        let dialog = issue_dialog::open(&self.repo, host.clone(), provider, issue, window, cx);
        self.dialog = Some(dialog.downgrade());
    }

    /// The list has changed. The dialog shows what is known now, and goes when
    /// another account is used: the same number can be another issue there.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.issues.read(cx);
        let is_new = std::mem::replace(&mut self.revision, list.list().revision()) != list.list().revision();
        if is_new {
            let items = list.list().items().unwrap_or_default();
            let ids = self.ids.of(items.iter().map(|issue| issue.number));
            self.rows =
                ids.into_iter().zip(items).map(|(id, one)| Rc::new(Row::new(id, one.clone()))).collect();
        }
        if let Some(dialog) = self.dialog.as_ref().and_then(WeakEntity::upgrade) {
            let host = list.host().cloned();
            let known = |number| self.rows.iter().find(|row| row.issue.number == number);
            let issue = known(dialog.read(cx).number()).map(|row| row.issue.clone());
            let listed = STATES.get(self.state).map_or(IssueState::Open, |(state, ..)| *state);
            let is_read = list.list().items().is_some();
            dialog.update(cx, |dialog, cx| {
                if host.as_ref() != Some(dialog.host()) {
                    dialog.close(window, cx);
                } else if is_new && is_read {
                    dialog.follow(issue, listed, cx);
                }
            });
        }
        cx.notify();
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let states = ToggleRow::new("state", STATES.map(|(_, _, key)| cx.t(key))).small().chosen(self.state);
        let refresh = IconButton::new("refresh", IconName::Fetch, cx.t("common.refreshTitle"));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .px(px(14.))
            .py(px(8.))
            .child(states.on_choose(move |chosen, _, cx| {
                let _ = this.update(cx, |this, cx| this.choose(chosen, cx));
            }))
            .child(div().flex_1())
            .child(refresh.on_click(cx.listener(|this, _, _, cx| this.ask(Why::Refresh, true, cx))))
    }

    fn row(&self, row: &Rc<Row>, cx: &mut Context<Self>) -> AnyElement {
        let tokens = tokens(cx);
        let id = ("issue", row.id);
        let press = {
            let row = row.clone();
            cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                this.open(row.issue.clone(), window, cx)
            })
        };
        let is_closed = row.issue.state == IssueState::Closed;
        let parts = [
            div()
                .flex_none()
                .font_weight(tokens.semibold)
                .text_color(tokens.fg_dim)
                .child(row.number.clone()),
            div().flex_1().min_w_0().truncate().child(row.title.clone()),
        ];
        let label = format!("{} {}", row.number, row.title);
        let line = super::list_row(id, label, cx)
            // The card beside it must not be as pale.
            .children(parts.map(|part| part.when(is_closed, |part| part.opacity(0.55))))
            .on_click(press);
        let row = row.clone();
        with_focus(id, move |focus, window, cx| {
            let line = line
                .when(is_ringed(&focus, window, cx), |this| this.child(row_ring(cx)))
                .track_focus(&focus.tab_stop(true));
            let card = HoverCard::new(id, move |window, cx| row.card(window, cx));
            card.width(DetailCard::WIDTH).on(line, window, cx)
        })
        .into_any_element()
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
        let query = self.search.read(cx).text(cx);
        let list = self.issues.read(cx).list();
        let (count, is_loading) = (list.count(), list.is_loading());
        let problem = list.problem().map(|problem| {
            let again = cx.weak_entity();
            let retry = move |_: &mut Window, cx: &mut App| {
                let _ = again.update(cx, |this, cx| this.ask(Why::Refresh, true, cx));
            };
            notice(problem, IconName::Ring, retry, cx)
        });
        let rows: Vec<_> = self.rows.iter().filter(|row| row.is(&query)).cloned().collect();
        let empty = match count {
            Some(0) => {
                let state = STATES.get(self.state).map_or(IssueState::Open, |(state, ..)| *state);
                let title = texts(cx).with("tabs.issues.noIssues", &[("state", &state_text(state, cx))]);
                Some(EmptyState::new(IconName::Ring, title))
            }
            Some(_) if rows.is_empty() => {
                let state = EmptyState::new(IconName::Search, cx.t("tabs.pulls.noMatch"));
                Some(state.hint(cx.t("tabs.pulls.noMatchHint")))
            }
            _ => None,
        };
        let limited = (count >= Some(LIMIT as usize)).then(|| {
            let text = texts(cx).with("tabs.issues.limited", &[("n", &LIMIT)]);
            let line = div().id("limited").test_support().role(Role::Label).aria_label(text.clone());
            line.px(px(14.)).py(px(6.)).text_color(tokens(cx).fg_dim).child(text)
        });
        let rows: Vec<_> = rows.iter().map(|row| self.row(row, cx)).collect();
        let search = div().px(px(14.)).pb(px(6.)).child(self.search.clone());
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(self.head(cx))
            .when(count > Some(0), |this| this.child(search))
            .children(problem)
            .when(is_loading, |this| this.child(loading(cx)))
            .children(empty.map(EmptyState::compact))
            .children(rows)
            .children(limited)
    }
}
