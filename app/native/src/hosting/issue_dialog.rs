//! One issue: what it says and its comments, with a field for another one.

use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, FocusHandle, Focusable as _, FontWeight,
    HighlightStyle, Role, ScrollHandle, SharedString, Subscription, Task, Window,
};
use gpui_base::{Scrollbar, SelectableText, TestSupportExt as _};
use gud_app::hosting::Host;
use gud_app::Core;
use gud_integrations::{Comment, Discussion, Issue, IssueState, UserRef};
use gud_markdown::Breaks;
use gud_ui_core::hosting::{issue_branch, Provider};

use super::issues::{assignees, status, LIMIT};
use super::loading;
use crate::app::{actions, tell, AppModel, DraftKey, Moment, RepoState};
use crate::bridge::{Bridge, Epoch};
use crate::overlay::{self, Modal, ModalId};
use crate::texts::{error_text, texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    label_chips, one_line, scroll_by_key, time_ago, Avatar, Button, ButtonKind, CommentTexts, Commented,
    Comments, IconButton, IconName, Markdown,
};

/// Goes to the repository and with the account that the issue was seen with.
fn send(bridge: &Bridge, host: Host, number: u64, body: String, cx: &App) -> Task<Result<Comment, String>> {
    let sent = bridge.core().run(|core| async move { core.repo_issue_comment(host, number, body).await });
    cx.spawn(async move |_| sent.await)
}

/// What is said about an issue in front of its text.
const FACTS: [&str; 4] =
    ["tooltip.status", "tooltip.labels", "tabs.issues.assignees", "tabs.issues.reporter"];

pub struct IssueDialog {
    repo: Entity<RepoState>,
    host: Host,
    provider: &'static Provider,
    issue: Issue,
    /// None when nothing was written.
    body: Option<Entity<Markdown>>,
    comments: Entity<Comments>,
    /// They are there, or it is told why not.
    has_comments: bool,
    questions: Epoch,
    /// Looking for the issue among the others.
    searches: Epoch,
    id: ModalId,
    /// What scrolls has the keyboard at first.
    text: FocusHandle,
    scroll: ScrollHandle,
    _changes: [Subscription; 2],
}

pub fn open(
    repo: &Entity<RepoState>,
    host: Host,
    provider: &'static Provider,
    issue: Issue,
    window: &mut Window,
    cx: &mut App,
) -> Entity<IssueDialog> {
    let label = format!("#{} {}", issue.number, one_line(&issue.title));
    let dialog = cx.new(|cx| IssueDialog::new(repo, host, provider, issue, window, cx));
    let first = dialog.read(cx).text.clone();
    let modal = Modal::new(label, dialog.clone(), first).width(px(760.)).gap(px(12.)).close_on_backdrop();
    let id = overlay::open_modal(modal, window, cx);
    dialog.update(cx, |dialog, cx| {
        dialog.id = id;
        dialog.load(cx);
    });
    dialog
}

impl IssueDialog {
    fn new(
        repo: &Entity<RepoState>,
        host: Host,
        provider: &'static Provider,
        issue: Issue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let comments = {
            let (bridge, host, number) = (repo.read(cx).bridge().clone(), host.clone(), issue.number);
            let key = DraftKey::at(&host, format!("issue {number}"));
            let texts = CommentTexts {
                empty: cx.t("tabs.pulls.noComments"),
                placeholder: cx.t("tabs.pulls.commentPlaceholder"),
                send: cx.t("tabs.pulls.comment"),
            };
            let send = move |body, cx: &mut App| send(&bridge, host.clone(), number, body, cx);
            cx.new(|cx| Comments::new("comments", key, texts, send, window, cx))
        };
        let profile = AppModel::get(cx).read(cx).ticket();
        let changes = [
            cx.subscribe(&comments, |this, _, _: &Commented, cx| this.load(cx)),
            // Another profile has other repositories.
            cx.observe_in(&AppModel::get(cx), window, move |this, _, window, cx| {
                if !profile.holds() {
                    this.close(window, cx);
                }
            }),
        ];
        Self {
            repo: repo.clone(),
            host,
            provider,
            body: body(&issue, cx),
            issue,
            comments,
            has_comments: false,
            questions: Epoch::default(),
            searches: Epoch::default(),
            id: ModalId::NONE,
            text: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            _changes: changes,
        }
    }

    pub fn number(&self) -> u64 {
        self.issue.number
    }

    /// Where it is, and the account it is seen with.
    pub fn host(&self) -> &Host {
        &self.host
    }

    /// Not from inside of its own update.
    pub fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        window.defer(cx, move |window, cx| overlay::close_modal(id, window, cx));
    }

    /// The list with those in the state `listed` came again. None when this one
    /// is not in it any more: somebody may have closed it.
    pub fn follow(&mut self, issue: Option<Issue>, listed: IssueState, cx: &mut Context<Self>) {
        self.searches.end();
        match issue {
            Some(issue) => self.show(issue, cx),
            None if self.issue.state == listed => self.search(cx),
            None => {}
        }
        self.load(cx);
        cx.notify();
    }

    fn show(&mut self, issue: Issue, cx: &mut Context<Self>) {
        if issue.body != self.issue.body {
            self.body = body(&issue, cx);
        }
        if issue.state != self.issue.state {
            let key = match issue.state {
                IssueState::Closed => "tabs.issues.nowClosed",
                IssueState::Open => "tabs.issues.nowOpen",
            };
            let text = texts(cx).with(key, &[("number", &issue.number)]);
            tell(text, cx);
        }
        self.issue = issue;
        cx.notify();
    }

    /// Among those in the other state. When it is not there either, nobody knows
    /// what became of it, and it stays as it was.
    fn search(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo.read(cx);
        let ticket = self.searches.next().and_also(repo.ticket());
        let (bridge, host, number) = (repo.bridge().clone(), self.host.clone(), self.issue.number);
        let state = match self.issue.state {
            IssueState::Open => "closed",
            IssueState::Closed => "open",
        };
        let done = move |this: &mut Self, others: Result<Vec<Issue>, String>, cx: &mut Context<Self>| {
            let found = others.unwrap_or_default().into_iter().find(|issue| issue.number == number);
            if let Some(issue) = found {
                this.show(issue, cx);
            }
        };
        let work = move |core: Core| async move { core.repo_issues(host, state.into(), Some(LIMIT)).await };
        bridge.call(ticket, work, done, cx);
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo.read(cx);
        let ticket = self.questions.next().and_also(repo.ticket());
        let (bridge, host, number) = (repo.bridge().clone(), self.host.clone(), self.issue.number);
        let asked = Moment::now();
        let done = move |this: &mut Self, comments: Result<Discussion, String>, cx: &mut Context<Self>| {
            this.has_comments = true;
            this.comments.update(cx, |shown, cx| match comments {
                Ok(comments) => shown.set(asked, comments, cx),
                Err(error) => shown.fail(error_text(&error, cx), cx),
            });
            cx.notify();
        };
        bridge.call(ticket, |core| async move { core.repo_issue_comments(host, number).await }, done, cx);
    }

    /// Work on it begins on a branch with its name.
    fn branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        let (repo, name) = (self.repo.clone(), issue_branch(self.issue.number, &self.issue.title));
        window.defer(cx, move |window, cx| actions::create_branch_named(&repo, name, window, cx));
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let number = format!("#{}", self.issue.number);
        let title = format!("{number} {}", one_line(&self.issue.title));
        let pale = HighlightStyle { color: Some(tokens.fg_dim), ..HighlightStyle::default() };
        let title = SelectableText::new("title", title).highlights([(0..number.len(), pale)]);
        div()
            .flex_none()
            .flex()
            .items_start()
            .gap(px(10.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(14.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(tokens.accent)
                    .child(title),
            )
            .child(
                IconButton::new("close", IconName::Cross, cx.t("common.close"))
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
    }

    fn facts(&self, cx: &App) -> impl IntoElement {
        let tokens = tokens(cx);
        let issue = &self.issue;
        let person = |user: &UserRef| {
            let name = div().min_w_0().truncate().child(one_line(&user.login));
            div().flex().items_center().gap(px(6.)).min_w_0().child(Avatar::of_user(user, 20.)).child(name)
        };
        // `said` is the value for screen readers.
        let fact = |key: &'static str, said: String, value: Vec<AnyElement>| {
            let label = cx.t(key);
            // As wide as the widest of them.
            let widths = FACTS.map(|key| div().h_0().overflow_hidden().child(cx.t(key)));
            let value = div().flex_1().min_w_0().flex().flex_wrap().items_center().children(value);
            div()
                .id(key)
                .test_support()
                .role(Role::Label)
                .aria_label(format!("{label}: {said}"))
                .flex()
                .items_start()
                .gap(px(16.))
                .child(div().flex_none().text_color(tokens.fg_dim).child(label).children(widths))
                .child(value.gap_x(px(10.)).gap_y(px(4.)))
        };
        let status = status(issue, cx);
        let label_names = issue.labels.iter().map(|label| label.name.as_str()).collect::<Vec<_>>().join(", ");
        let assigned = assignees(issue, cx);
        let labels = label_chips(&issue.labels).into_iter().map(|chip| chip.wide().into_any_element());
        let people = match issue.assignees.is_empty() {
            true => vec![cx.t("tooltip.unassigned").into_any_element()],
            false => issue.assignees.iter().map(|user| person(user).into_any_element()).collect(),
        };
        let opened = div().text_color(tokens.fg_dim).child(time_ago(&issue.created_at, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(7.))
            .mb(px(16.))
            .pb(px(14.))
            .border_b_1()
            .border_color(tokens.border)
            .child(fact("tooltip.status", status.to_string(), vec![status.into_any_element()]))
            .when(!issue.labels.is_empty(), |this| {
                this.child(fact("tooltip.labels", label_names, labels.collect()))
            })
            .child(fact("tabs.issues.assignees", assigned.to_string(), people))
            .child(fact(
                "tabs.issues.reporter",
                one_line(&issue.author.login).to_string(),
                vec![person(&issue.author).into_any_element(), opened.into_any_element()],
            ))
    }
}

fn body(issue: &Issue, cx: &mut App) -> Option<Entity<Markdown>> {
    let text = issue.body.clone();
    (!text.trim().is_empty()).then(|| cx.new(|cx| Markdown::new(text, Breaks::Kept, cx)))
}

impl Render for IssueDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let line = tokens.border;
        // The head and the buttons stay in view.
        let most = window.viewport_size().height * 0.86 - px(130.);
        let url = self.issue.url.clone();
        let text = match &self.body {
            Some(body) => body.clone().into_any_element(),
            None => {
                let none = cx.t("tabs.issues.noDescription");
                div().text_color(tokens.fg_dim).child(none).into_any_element()
            }
        };
        let heading: SharedString = cx.t("tabs.issues.comments");
        let heading = div()
            .mt(px(18.))
            .mb(px(8.))
            .pt(px(14.))
            .border_t_1()
            .border_color(line)
            .text_size(px(14.))
            .font_weight(FontWeight::BOLD)
            .child(heading);
        let content = div()
            .id("issue-body")
            .test_support()
            .role(Role::Document)
            .aria_label(one_line(&self.issue.title))
            .track_focus(&self.text)
            .max_h(most)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_key_down(cx.listener(|this, event, window, cx| {
                let writes = this.comments.focus_handle(cx).contains_focused(window, cx);
                let with_space = this.text.is_focused(window);
                if !writes && scroll_by_key(event, with_space, &this.scroll, window) {
                    cx.stop_propagation();
                }
            }))
            .pr(px(12.))
            .child(self.facts(cx))
            .child(text)
            .child(heading)
            .when(!self.has_comments, |this| this.child(loading(cx)))
            .child(self.comments.clone());
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.head(cx))
            .child(
                div()
                    .relative()
                    .child(content)
                    .child(crate::ui::in_sight(&self.scroll))
                    .child(Scrollbar::vertical(&self.scroll)),
            )
            .child(
                overlay::actions()
                    .child(
                        Button::new("open", cx.t(self.provider.open_on))
                            .kind(ButtonKind::Ghost)
                            .tooltip(cx.t("tabs.pulls.openTitle"))
                            .on_click(move |_, _, cx| actions::open_web(Some(url.clone()), cx)),
                    )
                    .child(
                        Button::new("branch", cx.t("modal.createBranch"))
                            .tooltip(cx.t("tabs.issues.createBranchTitle"))
                            .on_click(cx.listener(|this, _, window, cx| this.branch(window, cx))),
                    ),
            )
    }
}
