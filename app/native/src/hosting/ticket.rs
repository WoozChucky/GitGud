//! One ticket of Jira or card of Trello, below its line: what it says, where it
//! can be moved, and its comments.

use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, EventEmitter, FontWeight, Role, SharedString,
    Subscription, Task, Window,
};
use gpui_base::{SelectableText, TestSupportExt as _};
use gud_app::trackers::TrackerAccount;
use gud_integrations::{Comment, Discussion, IssueState, StatusTransition, TrackerIssue};

use super::loading;
use super::trackers::Tracker;
use crate::app::actions::open_web;
use crate::app::{tell, tell_error, DraftKey, Moment, RepoState};
use crate::bridge::{Bridge, Epoch};
use crate::texts::{error_text, texts, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    one_line, time_ago, visible, Button, Chip, ChipKind, CommentTexts, Commented, Comments, Live, Markdown,
    Select, SelectEvent, SelectOption,
};

// ---- what is written to the tracker ----

/// All of it goes to the account the list was read with.
#[derive(Clone)]
struct Writes {
    bridge: Bridge,
    tracker: Tracker,
    account: TrackerAccount,
    key: String,
}

impl Writes {
    fn go(&self, transition: String, cx: &App) -> Task<Result<(), String>> {
        let Self { tracker, account, key, .. } = self.clone();
        let sent = self.bridge.core().run(move |core| async move {
            match tracker {
                Tracker::Jira => core.jira_transition(account, key, transition).await,
                Tracker::Trello => core.trello_move(account, key, transition).await,
            }
        });
        cx.spawn(async move |_| sent.await)
    }

    fn comment(&self, body: String, cx: &App) -> Task<Result<Comment, String>> {
        let Self { tracker, account, key, .. } = self.clone();
        let sent = self.bridge.core().run(move |core| async move {
            match tracker {
                Tracker::Jira => core.jira_add_comment(account, key, body).await,
                Tracker::Trello => core.trello_add_comment(account, key, body).await,
            }
        });
        cx.spawn(async move |_| sent.await)
    }
}

/// What the list has to know.
pub(super) enum TicketEvent {
    /// It may not belong into the list any more.
    Moved,
    /// How it is now, which the list need not have said.
    Read(Box<TrackerIssue>),
}

enum Known {
    No,
    Failed(SharedString),
    Yes(Box<TrackerIssue>),
}

pub(super) struct Ticket {
    repo: Entity<RepoState>,
    writes: Writes,
    /// The name of its board, for Trello.
    board: SharedString,
    issue: Known,
    /// Why it could not be read again. What was there stays.
    error: Option<SharedString>,
    /// Nobody writes Markdown there.
    description: Option<Entity<Markdown>>,
    /// Where it can go.
    targets: Entity<Select>,
    /// What was chosen is not possible any more.
    is_gone: bool,
    is_moving: bool,
    comments: Entity<Comments>,
    has_comments: bool,
    questions: [Epoch; 2],
    _changes: [Subscription; 2],
}

/// Whether it leads to the same as before. The number alone does not say so.
fn is_same(way: &StatusTransition, before: &StatusTransition) -> bool {
    (&way.id, &way.name, &way.to_status) == (&before.id, &before.name, &before.to_status)
}

impl EventEmitter<TicketEvent> for Ticket {}

impl Ticket {
    pub fn new(
        tracker: Tracker,
        repo: &Entity<RepoState>,
        account: TrackerAccount,
        key: String,
        board: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let texts = CommentTexts {
            empty: tracker.says("tabs.jira.noComments", "tabs.trello.noComments", cx),
            placeholder: tracker.says("tabs.jira.commentPlaceholder", "tabs.trello.commentPlaceholder", cx),
            send: tracker.says("tabs.jira.comment", "tabs.trello.comment", cx),
        };
        let draft = DraftKey::on(&account, key.clone());
        let writes = Writes { bridge: repo.read(cx).bridge().clone(), tracker, account, key };
        let comments = {
            let writes = writes.clone();
            let send = move |body, cx: &mut App| writes.comment(body, cx);
            cx.new(|cx| Comments::new("comments", draft, texts, send, window, cx).plain())
        };
        let label = tracker.says("tabs.jira.applyTitle", "tabs.trello.applyTitle", cx);
        let targets =
            cx.new(|cx| Select::new(label, Vec::new(), "", cx).fill().placeholder(cx.t("common.choose")));
        let changes = [
            cx.subscribe(&comments, |this, _, _: &Commented, cx| this.has_commented(cx)),
            cx.subscribe(&targets, |this, _, _: &SelectEvent, cx| {
                this.is_gone = false;
                cx.notify();
            }),
        ];
        let mut this = Self {
            repo: repo.clone(),
            board,
            issue: Known::No,
            description: None,
            error: None,
            targets,
            is_gone: false,
            is_moving: false,
            has_comments: false,
            questions: Default::default(),
            _changes: changes,
            writes,
            comments,
        };
        this.load(cx);
        this
    }

    fn has_commented(&mut self, cx: &mut Context<Self>) {
        let text = match self.writes.tracker {
            Tracker::Jira => "tabs.jira.commentedOn",
            Tracker::Trello => "tabs.trello.commentedOn",
        };
        tell(texts(cx).with(text, &[("key", &one_line(&self.writes.key))]), cx);
        self.load_comments(cx);
    }

    /// What was there stays until there is something newer.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        self.load_comments(cx);
        let Writes { bridge, tracker, account, key } = self.writes.clone();
        let ticket = self.questions[0].next().and_also(self.repo.read(cx).ticket());
        let work = move |core: gud_app::Core| async move {
            match tracker {
                Tracker::Jira => core.jira_issue(account, key).await,
                Tracker::Trello => core.trello_issue(account, key).await,
            }
        };
        let done = |this: &mut Self, issue: Result<TrackerIssue, String>, cx: &mut Context<Self>| {
            match issue {
                Ok(issue) => this.show(issue, cx),
                Err(error) => {
                    let error = SharedString::from(visible(&error_text(&error, cx)));
                    match &this.issue {
                        Known::Yes(_) => this.error = Some(error),
                        _ => this.issue = Known::Failed(error),
                    }
                }
            }
            cx.notify();
        };
        bridge.call(ticket, work, done, cx);
    }

    fn show(&mut self, issue: TrackerIssue, cx: &mut Context<Self>) {
        let text = issue.description.as_deref().unwrap_or_default().trim_end().to_owned();
        let size = tokens(cx).text_lg;
        self.description = match self.description.take().filter(|_| !text.trim().is_empty()) {
            Some(shown) => {
                shown.update(cx, |shown, cx| shown.set(text, cx));
                Some(shown)
            }
            None => {
                (!text.trim().is_empty()).then(|| cx.new(|cx| Markdown::plain(text, cx).sized(size, 1.4, cx)))
            }
        };
        let options = issue.transitions.iter().map(|transition| {
            let label = match self.writes.tracker {
                Tracker::Jira => format!("{} → {}", transition.name, transition.to_status),
                Tracker::Trello => transition.name.clone(),
            };
            SelectOption::new(transition.id.clone(), one_line(&label))
        });
        let options = options.collect();
        let chosen = match &self.issue {
            // At first the first one is, as in a browser. From then on another
            // one never takes the place of what the user saw: it would be sent.
            Known::Yes(before) => {
                let value = self.targets.read(cx).value();
                let chosen = before.transitions.iter().find(|way| *way.id == *value);
                let same =
                    chosen.and_then(|chosen| issue.transitions.iter().find(|way| is_same(way, chosen)));
                self.is_gone |= chosen.is_some() && same.is_none();
                same
            }
            _ => issue.transitions.first(),
        };
        let chosen = chosen.map_or("", |way| &way.id);
        self.targets.update(cx, |targets, cx| targets.set_options(options, chosen, cx));
        cx.emit(TicketEvent::Read(Box::new(issue.clone())));
        self.error = None;
        self.issue = Known::Yes(Box::new(issue));
    }

    fn load_comments(&mut self, cx: &mut Context<Self>) {
        let Writes { bridge, tracker, account, key } = self.writes.clone();
        let ticket = self.questions[1].next().and_also(self.repo.read(cx).ticket());
        let asked = Moment::now();
        let work = move |core: gud_app::Core| async move {
            match tracker {
                Tracker::Jira => core.jira_list_comments(account, key).await,
                Tracker::Trello => core.trello_list_comments(account, key).await,
            }
        };
        let done = move |this: &mut Self, comments: Result<Discussion, String>, cx: &mut Context<Self>| {
            this.has_comments = true;
            this.comments.update(cx, |shown, cx| match comments {
                Ok(comments) => shown.set(asked, comments, cx),
                Err(error) => shown.fail(error_text(&error, cx), cx),
            });
            cx.notify();
        };
        bridge.call(ticket, work, done, cx);
    }

    /// Only the tracker says where it is: until it has answered, nothing here
    /// is shown as moved.
    fn go(&mut self, cx: &mut Context<Self>) {
        let Known::Yes(issue) = &self.issue else { return };
        let chosen = self.targets.read(cx).value();
        let Some(StatusTransition { id, name, to_status, .. }) =
            issue.transitions.iter().find(|transition| *transition.id == *chosen)
        else {
            return;
        };
        if std::mem::replace(&mut self.is_moving, true) {
            return;
        }
        let text = match self.writes.tracker {
            Tracker::Jira => texts(cx).with(
                "tabs.jira.transitioned",
                &[("key", &one_line(&issue.key)), ("status", &one_line(to_status))],
            ),
            Tracker::Trello => texts(cx).with("tabs.trello.moved", &[("status", &one_line(name))]),
        };
        let sent = self.writes.go(id.clone(), cx);
        cx.spawn(async move |this, cx| {
            let ended = sent.await;
            // Told also when the ticket is closed by now.
            let is_moved = ended.is_ok();
            cx.update(|cx| match ended {
                Ok(()) => tell(text, cx),
                Err(error) => tell_error(error, cx),
            });
            let _ = this.update(cx, |this, cx| {
                this.is_moving = false;
                if is_moved {
                    // Nobody chose where it goes from there.
                    this.is_gone = false;
                    this.targets.update(cx, |targets, cx| targets.choose_none(cx));
                    cx.emit(TicketEvent::Moved);
                } else {
                    // It may be somewhere else already.
                    this.load(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn meta(&self, issue: &TrackerIssue, cx: &App) -> SharedString {
        let nobody = self.writes.tracker.says("tabs.jira.unassigned", "tabs.trello.noMembers", cx);
        let assignee = issue.assignee.as_ref().map_or(nobody, |user| one_line(&user.login));
        let (status, updated) = (one_line(&issue.status), time_ago(&issue.updated_at, cx));
        let parts = match self.writes.tracker {
            Tracker::Jira => {
                let author = one_line(&issue.author.login);
                vec![
                    one_line(&format!("{} ({})", issue.project_name, issue.project_key)),
                    status,
                    assignee,
                    texts(cx).with("tabs.pulls.by", &[("author", &author)]).into(),
                    updated,
                ]
            }
            Tracker::Trello => vec![self.board.clone(), status, assignee, updated],
        };
        parts.iter().map(SharedString::as_str).collect::<Vec<_>>().join(" · ").into()
    }

    fn closed(&self, issue: &TrackerIssue, cx: &App) -> Option<SharedString> {
        let text = || self.writes.tracker.says("tabs.jira.badgeClosed", "tabs.trello.badgeClosed", cx);
        (issue.state == IssueState::Closed).then(text)
    }

    fn shown(&self, issue: &TrackerIssue, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let tokens = tokens(cx);
        let tracker = self.writes.tracker;
        let row = || div().flex().flex_wrap().items_center().gap(px(8.));
        let head = row()
            .when(tracker == Tracker::Jira, |this| this.child(Chip::state(ChipKind::Plain, &issue.key)))
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::BOLD)
                    .child(SelectableText::new("title", one_line(&issue.title))),
            )
            .children(self.closed(issue, cx).map(|text| Chip::state(ChipKind::Closed, &text)));
        let meta = div().text_color(tokens.fg_dim).child(self.meta(issue, cx));
        let ways = if issue.transitions.is_empty() {
            let none = tracker.says("tabs.jira.noTransitions", "tabs.trello.noLists", cx);
            div().text_color(tokens.fg_dim).child(none).into_any_element()
        } else {
            let targets = div().flex_grow(1.).flex_shrink(1.).flex_basis(px(140.)).min_w_0();
            let go = Button::new("move", tracker.says("tabs.jira.apply", "tabs.trello.apply", cx))
                .tooltip(tracker.says("tabs.jira.applyTitle", "tabs.trello.applyTitle", cx))
                .disabled(self.is_moving || self.targets.read(cx).value().is_empty())
                .on_click(cx.listener(|this, _, _, cx| this.go(cx)));
            let gone = self.is_gone.then(|| {
                let text = cx.t("common.choiceGone");
                let text = div().id("gone").role(Role::Label).aria_label(text.clone()).child(text);
                Live::polite(text.w_full().text_color(tokens.fg_dim))
            });
            row().child(targets.child(self.targets.clone())).child(go).children(gone).into_any_element()
        };
        let heading = tracker.says("tabs.jira.comments", "tabs.trello.comments", cx);
        let heading = div().font_weight(FontWeight::BOLD).child(heading);
        let url = issue.url.clone();
        let open = Button::new("open", tracker.says("tabs.jira.openOnJira", "tabs.trello.openOnTrello", cx))
            .tooltip(cx.t("tabs.pulls.openTitle"))
            .on_click(move |_, _, cx| open_web(Some(url.clone()), cx));
        let error = self.error.clone().map(|error| {
            let text = div().id("error").role(Role::Label).aria_label(error.clone()).child(error);
            Live::assertive(text.text_color(tokens.red)).into_any_element()
        });
        let mut parts = Vec::from_iter(error);
        parts.extend([head.into_any_element(), meta.into_any_element()]);
        parts.extend(self.description.clone().map(IntoElement::into_any_element));
        parts.extend([ways, heading.into_any_element()]);
        parts.extend((!self.has_comments).then(|| loading(cx)));
        parts.extend([self.comments.clone().into_any_element(), row().child(open).into_any_element()]);
        parts
    }
}

impl Render for Ticket {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = tokens(cx);
        let parts = match &self.issue {
            Known::No => vec![loading(cx)],
            Known::Failed(error) => {
                vec![div().text_color(tokens.fg_dim).child(error.clone()).into_any_element()]
            }
            Known::Yes(issue) => self.shown(issue, cx),
        };
        // What is written there is only seen otherwise.
        let said = match &self.issue {
            Known::No => cx.t("common.loading"),
            Known::Failed(error) => error.clone(),
            Known::Yes(issue) => {
                let closed = self.closed(issue, cx).map(|text| format!(" ({text})")).unwrap_or_default();
                format!("{}{closed}. {}", one_line(&issue.title), self.meta(issue, cx)).into()
            }
        };
        div()
            .id("ticket")
            .test_support()
            .role(Role::Group)
            .aria_label(said)
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(14.))
            .py(px(10.))
            .border_b_1()
            .border_color(tokens.border)
            .children(parts)
    }
}
