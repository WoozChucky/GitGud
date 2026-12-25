//! The tickets of Jira and the cards of Trello, in the sidebar. They belong to
//! the profile and not to a repository. Nothing here asks by itself: a list
//! comes when its section is opened, and when the user wants it.

use std::rc::Rc;

use gpui::{div, prelude::*, px, AnyElement, App, Context, Entity, SharedString, Subscription, Window};
use gud_app::trackers::TrackerAccount;
use gud_app::{Core, ProfileId};
use gud_integrations::{TrackerIssue, TrelloBoard};
use gud_ui_core::history::SettingsTab;
use gud_ui_core::hosting::{Asked, LineIds, Listing, Problem, Why};
use gud_ui_core::trackers::{Progress, Query, State, BOARD_KEY, LIMIT};
use gud_ui_core::Save;

use super::ticket::{Ticket, TicketEvent};
use super::{list_row, loading, Panel};
use crate::app::RepoState;
use crate::bridge::Epoch;
use crate::memory;
use crate::settings;
use crate::texts::{error_text, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    card_head, card_labels, card_user, card_value, is_ringed, one_line, row_ring, time_ago, tooltip, visible,
    with_focus, Chip, ChipKind, EmptyState, FieldEvent, HoverCard, IconButton, IconName, Select, SelectEvent,
    SelectOption, Sticky, TextField, ToggleRow,
};

/// What stays above the list while it is scrolled: the heading of the section.
const HEADING: f32 = 30.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tracker {
    Jira,
    Trello,
}

impl Tracker {
    pub fn icon(self) -> IconName {
        match self {
            Self::Jira => IconName::Jira,
            Self::Trello => IconName::Trello,
        }
    }

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Jira => "jira",
            Self::Trello => "trello",
        }
    }

    /// The first text for Jira, the second for Trello.
    pub(super) fn says(self, jira: &'static str, trello: &'static str, cx: &App) -> SharedString {
        cx.t(match self {
            Self::Jira => jira,
            Self::Trello => trello,
        })
    }
}

/// How the state of a ticket is written, by how far that is.
pub(super) fn state_chip(issue: &TrackerIssue) -> Chip {
    let kind = match Progress::of(&issue.status_category) {
        Progress::New => ChipKind::New,
        Progress::Started => ChipKind::Started,
        Progress::Done => ChipKind::Done,
        Progress::Unknown => ChipKind::Plain,
    };
    Chip::state(kind, &issue.status)
}

/// A line of the list, with its texts as they are shown.
struct Row {
    id: u64,
    issue: TrackerIssue,
    title: SharedString,
}

/// What a tracker answered.
struct Found {
    account: TrackerAccount,
    boards: Vec<TrelloBoard>,
    issues: Result<Vec<TrackerIssue>, String>,
}

/// None without an account.
async fn find(
    core: Core,
    tracker: Tracker,
    profile: ProfileId,
    query: Query,
) -> Result<Option<Found>, String> {
    let state = Some(query.state.name().to_owned());
    match tracker {
        Tracker::Jira => {
            let Some(account) = core.jira_status(profile)?.account else { return Ok(None) };
            let (of, project, text) = (account.clone(), query.project(), query.text());
            let issues = core.jira_list(of, query.mine, state, project, text, Some(LIMIT)).await;
            Ok(Some(Found { account, boards: Vec::new(), issues }))
        }
        Tracker::Trello => {
            let Some(account) = core.trello_status(profile)?.account else { return Ok(None) };
            let boards = core.trello_boards(account.clone()).await?;
            let board = query.board_of(boards.iter().map(|board| board.id.as_str())).map(str::to_owned);
            let issues = match board {
                Some(board) => {
                    let of = account.clone();
                    core.trello_list(of, Some(board), state, query.text(), Some(LIMIT)).await
                }
                None => Ok(Vec::new()),
            };
            Ok(Some(Found { account, boards, issues }))
        }
    }
}

pub struct TrackerPanel {
    repo: Entity<RepoState>,
    tracker: Tracker,
    query: Query,
    list: Listing<TrackerIssue>,
    rows: Vec<Rc<Row>>,
    ids: LineIds<String>,
    /// Whose list it is. What is done to something in it is done as this one.
    account: Option<TrackerAccount>,
    boards: Vec<TrelloBoard>,
    board: Entity<Select>,
    project: Entity<TextField>,
    text: Entity<TextField>,
    /// The one that is open below its line.
    open: Option<(Rc<Row>, Entity<Ticket>, Subscription)>,
    questions: Epoch,
    _changes: [Subscription; 3],
}

impl TrackerPanel {
    /// `repo` is the one whose sidebar it is in.
    pub fn new(
        tracker: Tracker,
        repo: &Entity<RepoState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut field = |label: SharedString, cx: &mut Context<Self>| {
            cx.new(|cx| TextField::new(label.clone(), window, cx).placeholder(label, window, cx))
        };
        let project = field(cx.t("tabs.jira.projectPlaceholder"), cx);
        let text = field(tracker.says("tabs.jira.textPlaceholder", "tabs.trello.textPlaceholder", cx), cx);
        let board = cx.new(|cx| Select::new(cx.t("tabs.trello.boardTitle"), Vec::new(), "", cx).fill());
        let enter = |this: &mut Self, _: Entity<TextField>, event: &FieldEvent, cx: &mut Context<Self>| {
            if *event == FieldEvent::Submit {
                this.ask(Why::Refresh, true, cx);
            }
        };
        let changes = [
            cx.subscribe(&project, enter),
            cx.subscribe(&text, enter),
            cx.subscribe(&board, |this, board, _: &SelectEvent, cx| {
                let chosen = board.read(cx).value().to_string();
                memory::set(Save { key: BOARD_KEY.into(), value: chosen.clone().into() }, cx);
                this.filter(|query| query.board = chosen, cx);
            }),
        ];
        let saved = memory::get(BOARD_KEY, cx);
        let saved = saved.as_ref().and_then(|board| board.as_str()).unwrap_or_default();
        Self {
            repo: repo.clone(),
            tracker,
            query: Query::new(saved),
            list: Listing::default(),
            rows: Vec::new(),
            ids: LineIds::default(),
            account: None,
            boards: Vec::new(),
            board,
            project,
            text,
            open: None,
            questions: Epoch::default(),
            _changes: changes,
        }
    }

    /// Something else is listed from now on.
    fn filter(&mut self, change: impl FnOnce(&mut Query), cx: &mut Context<Self>) {
        change(&mut self.query);
        self.open = None;
        self.ask(Why::Refresh, true, cx);
    }

    fn has_answer(&mut self, asked: Asked, found: Result<Option<Found>, String>, cx: &mut Context<Self>) {
        let (account, boards, answer) = match found {
            // Whose list it is does not change by that.
            Err(error) => (self.account.clone(), None, Err(Problem::Failed(error))),
            Ok(None) => {
                let host = self.tracker.id().to_owned();
                (None, None, Err(Problem::Disconnected { host, repo: None }))
            }
            Ok(Some(Found { account, boards, issues })) => {
                (Some(account), Some(boards), issues.map_err(Problem::Failed))
            }
        };
        let is_listed = answer.is_ok();
        if !self.list.answer(asked, answer) {
            return;
        }
        if let Some(boards) = boards {
            let options =
                boards.iter().map(|board| SelectOption::new(board.id.clone(), one_line(&board.name)));
            let chosen =
                self.query.board_of(boards.iter().map(|board| board.id.as_str())).unwrap_or_default();
            self.board.update(cx, |board, cx| board.set_options(options.collect(), chosen, cx));
            self.boards = boards;
        }
        if self.account != account {
            // Another account can have another ticket with this key.
            self.open = None;
            self.account = account;
        }
        let issues = self.list.items().unwrap_or_default();
        let ids = self.ids.of(issues.iter().map(|issue| issue.key.clone()));
        let row = |(id, issue): (u64, &TrackerIssue)| {
            Rc::new(Row { id, title: one_line(&issue.title), issue: issue.clone() })
        };
        self.rows = ids.into_iter().zip(issues).map(row).collect();
        if let Some((open, ticket, _)) = self.open.as_mut().filter(|_| is_listed) {
            if let Some(row) = self.rows.iter().find(|row| row.id == open.id) {
                *open = row.clone();
            }
            ticket.update(cx, |ticket, cx| ticket.load(cx));
        }
        cx.notify();
    }

    /// Its line says the same as the ticket below it.
    fn has_read(&mut self, issue: &TrackerIssue, cx: &mut Context<Self>) {
        let Some((open, ..)) = &mut self.open else { return };
        // The list gives no ways to go.
        let is_new =
            TrackerIssue { transitions: open.issue.transitions.clone(), ..issue.clone() } != open.issue;
        if !is_new {
            return;
        }
        let row = Rc::new(Row { id: open.id, title: one_line(&issue.title), issue: issue.clone() });
        if let Some(listed) = self.rows.iter_mut().find(|listed| Rc::ptr_eq(listed, open)) {
            *listed = row.clone();
        }
        *open = row;
        cx.notify();
    }

    fn is_open(&self, row: &Row) -> bool {
        self.open.as_ref().is_some_and(|(open, ..)| open.id == row.id)
    }

    fn press(&mut self, row: &Rc<Row>, window: &mut Window, cx: &mut Context<Self>) {
        let was_open = self.is_open(row);
        self.open = None;
        if let Some(account) = self.account.clone().filter(|_| !was_open) {
            let board = self.board.read(cx).value();
            let board = self.boards.iter().find(|one| *one.id == *board).map(|board| one_line(&board.name));
            let (repo, key) = (self.repo.clone(), row.issue.key.clone());
            let tracker = self.tracker;
            let ticket =
                cx.new(|cx| Ticket::new(tracker, &repo, account, key, board.unwrap_or_default(), window, cx));
            // It may not be among those that are listed any more.
            let changes = cx.subscribe(&ticket, |this, _, event, cx| match event {
                TicketEvent::Moved => this.ask(Why::Refresh, true, cx),
                TicketEvent::Read(issue) => this.has_read(issue, cx),
            });
            self.open = Some((row.clone(), ticket, changes));
        }
        cx.notify();
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let toggle = |id: &'static str, choose: fn(&mut Query, usize), cx: &mut Context<Self>| {
            let this = cx.weak_entity();
            move |labels: Vec<SharedString>, chosen: usize| {
                ToggleRow::new(id, labels).chosen(chosen).on_choose(move |at, _, cx| {
                    let _ = this.update(cx, |this, cx| this.filter(|query| choose(query, at), cx));
                })
            }
        };
        let whose = (self.tracker == Tracker::Jira).then(|| {
            let labels = vec![cx.t("tabs.jira.mine"), cx.t("tabs.jira.all")];
            toggle("mine", |query, at| query.mine = at == 0, cx)(labels, usize::from(!self.query.mine))
        });
        let states = State::ALL.map(|state| match state {
            State::Open => self.tracker.says("tabs.jira.stateOpen", "tabs.trello.stateOpen", cx),
            State::Closed => self.tracker.says("tabs.jira.stateClosed", "tabs.trello.stateClosed", cx),
            State::All => self.tracker.says("tabs.jira.stateAll", "tabs.trello.stateAll", cx),
        });
        let chosen = State::ALL.iter().position(|state| *state == self.query.state).unwrap_or(0);
        let choose = |query: &mut Query, at: usize| {
            query.state = State::ALL.get(at).copied().unwrap_or_default();
        };
        let states = toggle("state", choose, cx)(states.to_vec(), chosen);
        let refresh = IconButton::new("refresh", IconName::Fetch, cx.t("common.refreshTitle"));
        let refresh = refresh.on_click(cx.listener(|this, _, _, cx| this.ask(Why::Refresh, true, cx)));
        let field = |field: &Entity<TextField>| {
            div().flex_grow(1.).flex_shrink(1.).flex_basis(px(120.)).min_w_0().child(field.clone())
        };
        let board = (self.tracker == Tracker::Trello && !self.boards.is_empty()).then(|| {
            let title = tooltip(cx.t("tabs.trello.boardTitle"));
            div().id("board").w_full().tooltip(title).child(self.board.clone())
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(10.))
            .gap_y(px(8.))
            .px(px(14.))
            .py(px(8.))
            .border_b_1()
            .border_color(tokens(cx).border)
            .children(board)
            .children(whose)
            .child(states)
            .when(self.tracker == Tracker::Jira, |this| this.child(field(&self.project)))
            .child(field(&self.text))
            .child(refresh)
    }

    fn row(&self, row: &Rc<Row>, cx: &mut Context<Self>) -> AnyElement {
        let tokens = tokens(cx);
        let (is_open, has_key) = (self.is_open(row), self.tracker == Tracker::Jira);
        let id = (self.tracker.id(), row.id);
        let label = match has_key {
            true => format!("{} {}, {}", row.issue.key, row.title, row.issue.status),
            false => format!("{}, {}", row.title, row.issue.status),
        };
        let press = {
            let row = row.clone();
            cx.listener(move |this, _: &gpui::ClickEvent, window, cx| this.press(&row, window, cx))
        };
        let key = has_key.then(|| {
            div()
                .flex_none()
                .min_w(px(76.))
                .font_weight(tokens.semibold)
                .text_color(tokens.fg_dim)
                .child(one_line(&row.issue.key))
        });
        let line = list_row(id, label, cx)
            .aria_expanded(is_open)
            // It covers what is scrolled below it.
            .when(is_open, |this| this.bg(tokens.bg_alt.blend(tokens.wash_active)))
            .children(key)
            .child(div().flex_1().min_w_0().truncate().child(row.title.clone()))
            .child(div().flex_none().max_w(gpui::relative(0.4)).child(state_chip(&row.issue)))
            .on_click(press);
        let row = row.clone();
        with_focus(id, move |focus, window, cx| {
            let line = line
                .when(is_ringed(&focus, window, cx), |this| this.child(row_ring(cx)))
                .track_focus(&focus.tab_stop(true));
            if is_open {
                return line;
            }
            HoverCard::new(id, move |_, cx| card(&row, has_key, cx)).on(line, window, cx)
        })
        .into_any_element()
    }

    /// In place of a list.
    fn notice(&self, cx: &mut Context<Self>) -> Option<EmptyState> {
        let icon = self.tracker.icon();
        Some(match self.list.problem() {
            Some(Problem::Failed(error)) => {
                let again = cx.weak_entity();
                EmptyState::new(icon, cx.t("common.loadError")).hint(visible(&error_text(error, cx))).action(
                    "retry",
                    cx.t("common.retry"),
                    move |_, _, cx| {
                        let _ = again.update(cx, |this, cx| this.ask(Why::Refresh, true, cx));
                    },
                )
            }
            Some(_) => {
                let connect = self.tracker.says("tabs.jira.connect", "tabs.trello.connect", cx);
                let hint = self.tracker.says("tabs.jira.needToken", "tabs.trello.needToken", cx);
                EmptyState::new(icon, connect.clone())
                    .hint(hint)
                    .action("connect", connect, |_, _, cx| settings::open(SettingsTab::Integrations, cx))
                    .tooltip(self.tracker.says("tabs.jira.connectTitle", "tabs.trello.connectTitle", cx))
                    .compact()
            }
            None if self.list.count() != Some(0) => return None,
            None if self.tracker == Tracker::Trello && self.boards.is_empty() => {
                EmptyState::new(icon, cx.t("tabs.trello.noBoards")).compact()
            }
            None => {
                let none = self.tracker.says("tabs.jira.noIssues", "tabs.trello.noCards", cx);
                EmptyState::new(icon, none).compact()
            }
        })
    }
}

/// What stands beside a line while the mouse is on it.
fn card(row: &Row, has_key: bool, cx: &App) -> AnyElement {
    let issue = &row.issue;
    let key = has_key.then(|| one_line(&issue.key));
    let kind = if issue.issue_type.is_empty() { String::new() } else { format!(" · {}", issue.issue_type) };
    let status = one_line(&format!("{}{kind}", issue.status));
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(card_head(&issue.title, key, cx))
        .child(card_value(cx.t("tooltip.status"), status, cx))
        .children(card_labels(&issue.labels, cx))
        .child(card_user(issue.assignee.as_ref(), cx))
        .child(card_value(cx.t("tooltip.updated"), time_ago(&issue.updated_at, cx), cx))
        .into_any_element()
}

impl Panel for TrackerPanel {
    fn count(&self, _: &App) -> Option<usize> {
        self.list.count()
    }

    fn ask(&mut self, why: Why, is_visible: bool, cx: &mut Context<Self>) {
        if why == Why::Poll {
            return;
        }
        if why == Why::Changed {
            (self.account, self.open) = (None, None);
            self.rows.clear();
        }
        if why == Why::Refresh {
            self.query.take_typed(&self.project.read(cx).text(cx), &self.text.read(cx).text(cx));
        }
        cx.notify();
        let Some(asked) = self.list.ask(why, is_visible) else { return };
        if self.list.items().is_none() {
            self.rows.clear();
        }
        let repo = self.repo.read(cx);
        let ticket = self.questions.next().and_also(repo.ticket());
        let (bridge, profile) = (repo.bridge().clone(), repo.profile().clone());
        let (tracker, query) = (self.tracker, self.query.clone());
        let done = |this: &mut Self, found, cx: &mut Context<Self>| this.has_answer(asked, found, cx);
        bridge.call(ticket, move |core| find(core, tracker, profile, query), done, cx);
    }
}

impl Render for TrackerPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The open one stays, with what is being written in it, also when it is
        // not among the others any more, or they cannot be read.
        let is_there = matches!(self.list.problem(), None | Some(Problem::Failed(_)));
        let open = self.open.as_ref().filter(|_| is_there);
        let open = open.map(|(row, ticket, _)| (row.clone(), ticket.clone()));
        let is_listed = |open: &Rc<Row>| self.rows.iter().any(|row| Rc::ptr_eq(row, open));
        let first = open.iter().map(|(row, _)| row).filter(|row| !is_listed(row));
        let seen: Vec<_> = first.chain(&self.rows).cloned().collect();
        let rows = seen.iter().map(|row| {
            let line = self.row(row, cx);
            match open.as_ref().filter(|(open, _)| Rc::ptr_eq(open, row)) {
                Some((_, ticket)) => {
                    let detail = div().w_full().child(ticket.clone());
                    Sticky::new(line, detail).top(px(HEADING)).into_any_element()
                }
                None => line,
            }
        });
        let rows: Vec<_> = rows.collect();
        div()
            .id(self.tracker.id())
            .w_full()
            .flex()
            .flex_col()
            .child(self.head(cx))
            .children(self.notice(cx))
            .when(self.list.is_loading(), |this| this.child(loading(cx)))
            .children(rows)
    }
}
