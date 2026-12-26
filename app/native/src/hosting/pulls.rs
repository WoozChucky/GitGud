//! The pull requests of a repository, in the sidebar.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, FocusHandle, Hsla, Pixels, Role, SharedString,
    Subscription, Window,
};
use gpui_base::TestSupportExt as _;
use gud_app::hosting::Host;
use gud_app::Core;
use gud_integrations::{PrState, PullRequest};
use gud_ui_core::hosting::{matches, LineIds, Problem, Why};
use gud_ui_core::repo::Scope;

use super::pull_detail::{described, title, PullDetail, Said, Wanted};
use super::{loading, notice, HostList, Panel};
use crate::app::{settings, tell, ticket, AppModel, RepoState};
use crate::bridge::Epoch;
use crate::texts::{texts, Translate as _};
use crate::theme::{tokens, Tokens};
use crate::ui::{
    day_and_time_ago, is_ringed, label_chips, one_line, row_ring, to_top, with_focus, Chip, ChipKind,
    DetailCard, EmptyState, FieldEvent, HoverCard, Icon, IconButton, IconName, Stay, Sticky, TextField,
    ToggleRow,
};

/// How many the host is asked for.
const LIMIT: u32 = 50;

/// What stays above the list while it is scrolled: the heading of the section.
const HEADING: f32 = 30.;

/// Which of them are listed.
pub const STATES: [PrState; 3] = [PrState::Open, PrState::Merged, PrState::Closed];

pub fn state_key(state: PrState) -> &'static str {
    match state {
        PrState::Open => "tabs.pulls.stateOpen",
        PrState::Merged => "tabs.pulls.stateMerged",
        PrState::Closed => "tabs.pulls.stateClosed",
    }
}

/// The buttons that choose one of [`STATES`].
pub fn state_row(state: PrState, on_choose: impl Fn(PrState, &mut App) + 'static, cx: &App) -> ToggleRow {
    let chosen = STATES.iter().position(|one| *one == state).unwrap_or_default();
    let choose = move |at: usize, _: &mut Window, cx: &mut App| {
        if let Some(state) = STATES.get(at) {
            on_choose(*state, cx);
        }
    };
    ToggleRow::new("state", STATES.map(|state| cx.t(state_key(state)))).chosen(chosen).on_choose(choose)
}

/// As the core calls it.
pub fn state_name(state: PrState) -> &'static str {
    match state {
        PrState::Open => "open",
        PrState::Merged => "merged",
        PrState::Closed => "closed",
    }
}

fn glyph(pull: &PullRequest, tokens: &Tokens) -> (IconName, Hsla) {
    match pull.state {
        PrState::Merged => (IconName::Check, tokens.green_bright),
        PrState::Closed => (IconName::Cross, tokens.red),
        PrState::Open if pull.draft => (IconName::Ring, tokens.fg_dim),
        PrState::Open => (IconName::Ring, tokens.amber),
    }
}

/// A line of the list, with its texts as they are shown.
struct Row {
    id: u64,
    pull: PullRequest,
    number: SharedString,
    title: SharedString,
}

impl Row {
    fn new(id: u64, pull: PullRequest, cx: &App) -> Self {
        Self { id, number: format!("#{}", pull.number).into(), title: title(&pull, cx), pull }
    }

    fn is(&self, query: &str) -> bool {
        matches(query, [self.number.as_str(), &self.pull.title, &self.pull.author.login])
    }

    fn card(&self, window: &mut Window, cx: &mut App) -> AnyElement {
        let pull = &self.pull;
        let is_draft = pull.state == PrState::Open && pull.draft;
        let status = if is_draft { "tooltip.draft" } else { state_key(pull.state) };
        let chip = |branch: &str| Chip::state(ChipKind::Branch, branch).wide().into_any_element();
        let mut facts = vec![(cx.t("tooltip.status"), cx.t(status).into_any_element())];
        if !pull.labels.is_empty() {
            let chips = div().flex().flex_wrap().gap(px(4.)).children(label_chips(&pull.labels));
            facts.push((cx.t("tooltip.labels"), chips.into_any_element()));
        }
        facts.extend([
            (cx.t("tooltip.merge"), chip(&pull.source_branch)),
            (cx.t("tooltip.into"), chip(&pull.target_branch)),
            (cx.t("tooltip.author"), one_line(&pull.author.login).into_any_element()),
            (cx.t("tooltip.opened"), day_and_time_ago(&pull.created_at, cx).into_any_element()),
            (cx.t("tooltip.updated"), day_and_time_ago(&pull.updated_at, cx).into_any_element()),
        ]);
        let body = DetailCard::body(self.number.clone(), &pull.body, window, cx);
        DetailCard { title: self.title.clone(), number: self.number.clone(), facts, body }.into_any_element()
    }
}

/// The one that is open below its row.
struct Open {
    row: Rc<Row>,
    /// Where it was read from. A number means something else anywhere else.
    host: Host,
    /// Around its row and its detail.
    focus: FocusHandle,
    /// None until it is known that `origin` is there, and which account sees it.
    detail: Option<Detail>,
}

struct Detail {
    view: Entity<PullDetail>,
    /// It was read before the list has come.
    is_ahead: bool,
    _wanted: Subscription,
}

pub struct PullsPanel {
    repo: Entity<RepoState>,
    pulls: Entity<HostList<PullRequest>>,
    state: PrState,
    search: Entity<TextField>,
    /// Of the list that `rows` are from.
    revision: u64,
    rows: Vec<Rc<Row>>,
    ids: LineIds<u64>,
    open: Option<Open>,
    looks: Epoch,
    /// Somebody was led to the open one, which has to come into view.
    is_led: Rc<Cell<bool>>,
    /// Where the lines are.
    stay: Rc<Stay>,
    /// Nobody waits for the list that is on its way.
    is_quiet: bool,
    /// Around everything. The keyboard comes here when what had it is gone.
    focus: FocusHandle,
    /// What was open until now, for that.
    gone: Option<Open>,
    _changes: [Subscription; 2],
}

fn fetch(
    state: PrState,
) -> impl Fn(Core, Host) -> futures::future::BoxFuture<'static, Result<Vec<PullRequest>, String>> {
    move |core, host| {
        Box::pin(async move { core.repo_pulls(host, state_name(state).to_owned(), Some(LIMIT)).await })
    }
}

impl PullsPanel {
    pub fn new(repo: &Entity<RepoState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = PrState::Open;
        let pulls = cx.new(|_| HostList::new(repo, fetch(state)));
        let search = cx.new(|cx| {
            let label = cx.t("tabs.pulls.searchPh");
            TextField::new(label.clone(), window, cx).placeholder(label, window, cx)
        });
        let changes = [
            cx.observe_in(&pulls, window, |this, _, window, cx| this.follow(window, cx)),
            cx.subscribe(&search, |_, _, event, cx| {
                if *event == FieldEvent::Change {
                    cx.notify();
                }
            }),
        ];
        Self {
            repo: repo.clone(),
            pulls,
            state,
            search,
            revision: 0,
            rows: Vec::new(),
            ids: LineIds::default(),
            open: None,
            looks: Epoch::default(),
            is_led: Rc::default(),
            stay: Rc::default(),
            is_quiet: false,
            focus: cx.focus_handle(),
            gone: None,
            _changes: changes,
        }
    }

    /// Opens the detail of one, also of one that is not in the list. It comes
    /// from the focus view, the bell, and whoever has just made one.
    pub fn jump(&mut self, host: Host, pull: PullRequest, window: &mut Window, cx: &mut Context<Self>) {
        let is_elsewhere = |known: &Host| !known.is_same_place(&host);
        if self.pulls.read(cx).host().is_some_and(is_elsewhere) {
            // `origin` may have changed since the list was read.
            self.is_quiet = true;
            self.pulls.update(cx, |pulls, cx| pulls.ask(Why::Changed, true, cx));
        }
        self.show(host, pull, window, cx);
    }

    fn show(&mut self, host: Host, pull: PullRequest, window: &mut Window, cx: &mut Context<Self>) {
        self.is_led.set(true);
        if !self.is_it(&host, pull.number) {
            self.select(Some((host, pull)), window, cx);
        }
        cx.notify();
    }

    pub fn shown(&self) -> Option<&PullRequest> {
        self.open.as_ref().map(|open| &open.row.pull)
    }

    /// Whether the open one belongs to this line.
    fn is_open(&self, row: &Rc<Row>) -> bool {
        self.open.as_ref().is_some_and(|open| Rc::ptr_eq(&open.row, row))
    }

    fn select(&mut self, pull: Option<(Host, PullRequest)>, window: &mut Window, cx: &mut Context<Self>) {
        let listed = self.pulls.read(cx).host();
        self.open = pull.map(|(host, pull)| {
            let is_there = listed.is_some_and(|listed| listed.is_same_place(&host));
            let known = self.rows.iter().find(|row| is_there && row.pull.number == pull.number);
            let row = known.cloned().unwrap_or_else(|| {
                let id = self.ids.of([pull.number]).pop().unwrap_or_default();
                Rc::new(Row::new(id, pull, cx))
            });
            Open { row, host, focus: cx.focus_handle(), detail: None }
        });
        self.show_detail(window, cx);
        cx.notify();
    }

    /// Makes the detail once the host is known, and closes one of another
    /// repository. What was written there stays, for when that is back.
    fn show_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let pulls = self.pulls.read(cx);
        let Some(open) = &mut self.open else { return };
        let Some((host, provider)) = pulls.host().zip(pulls.provider()) else {
            // While it is asked again nothing is known to be different.
            if matches!(pulls.list().problem(), Some(Problem::NoOrigin | Problem::Disconnected { .. })) {
                open.detail = None;
            }
            return;
        };
        if !host.is_same_place(&open.host) {
            if open.detail.is_none() {
                // Somebody was led here, and sees another list.
                let repo = one_line(&open.host.repo().full_name());
                let number = open.row.pull.number;
                let text = texts(cx).with("tabs.pulls.elsewhere", &[("number", &number), ("repo", &repo)]);
                cx.defer(move |cx| tell(text, cx));
            }
            self.close(cx);
            return;
        }
        // It is read already, so the list that comes now or later need not do it.
        let is_ahead = pulls.list().is_loading() || pulls.list().revision() != self.revision;
        let host = host.clone();
        if let Some(detail) = &mut open.detail {
            // After a new login the core refuses what was meant for the old one.
            if open.host != host {
                open.host = host.clone();
                detail.is_ahead = is_ahead;
                detail.view.update(cx, |view, cx| view.seen_by(host, cx));
            }
            return;
        }
        open.host = host.clone();
        let of = host.clone();
        let on_said = move |number: u64, said: Said, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match said {
                Said::Merged => this.merged(&of, number, cx),
                Said::Unsure if this.is_it(&of, number) => this.look(cx),
                Said::Unsure => {}
                Said::Now(pull) => this.follow_one(&of, *pull, cx),
            });
        };
        let (repo, pull) = (self.repo.clone(), open.row.pull.clone());
        let view = cx.new(|cx| PullDetail::new(&repo, provider, host, pull, on_said, window, cx));
        let wanted = cx.subscribe_in(&view, window, |this, view, Wanted(pull), window, cx| {
            this.show(view.read(cx).host(), pull.clone(), window, cx);
            this.focus.focus(window, cx);
        });
        open.detail = Some(Detail { view, is_ahead, _wanted: wanted });
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.gone = self.open.take();
        cx.notify();
    }

    /// Whether this is the open one.
    fn is_it(&self, host: &Host, number: u64) -> bool {
        let is_it = |open: &Open| open.row.pull.number == number && open.host.is_same_place(host);
        self.open.as_ref().is_some_and(is_it)
    }

    /// Asks how the open one is now. Nobody waits for it: without an answer it
    /// stays as it was.
    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let (host, number, repo) = (open.host.clone(), open.row.pull.number, self.repo.read(cx));
        let ticket = self.looks.next().and_also(repo.ticket());
        let of = host.clone();
        let done = move |this: &mut Self, pull: Result<PullRequest, String>, cx: &mut Context<Self>| {
            if let Ok(pull) = pull {
                this.follow_one(&of, pull, cx);
            }
        };
        let work = move |core: Core| async move { core.repo_pr(host, number).await };
        repo.bridge().clone().call(ticket, work, done, cx);
    }

    fn follow_one(&mut self, host: &Host, pull: PullRequest, cx: &mut Context<Self>) {
        if !self.is_it(host, pull.number) {
            return;
        }
        let Some(open) = self.open.as_mut().filter(|open| open.row.pull != pull) else { return };
        let row = Rc::new(Row::new(open.row.id, pull, cx));
        if let Some(listed) = self.rows.iter_mut().find(|listed| Rc::ptr_eq(listed, &open.row)) {
            *listed = row.clone();
        }
        open.row = row.clone();
        if let Some(detail) = &open.detail {
            detail.view.update(cx, |view, cx| {
                view.follow(row.pull.clone(), cx);
                view.load(true, cx);
            });
        }
        cx.notify();
    }

    fn merged(&mut self, host: &Host, number: u64, cx: &mut Context<Self>) {
        if self.is_it(host, number) {
            self.close(cx);
        }
        self.ask(Why::Refresh, true, cx);
        look_for_it(&self.repo, cx);
        cx.notify();
    }

    fn choose(&mut self, state: PrState, cx: &mut Context<Self>) {
        if self.state != state {
            self.state = state;
            self.open = None;
            self.pulls.update(cx, |pulls, cx| pulls.ask_for(fetch(state), cx));
            cx.notify();
        }
    }

    /// The list has changed.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_detail(window, cx);
        let list = self.pulls.read(cx).list();
        if self.revision != list.revision() {
            self.revision = list.revision();
            let (items, has_come) = (list.items().unwrap_or_default(), list.items().is_some());
            let ids = self.ids.of(items.iter().map(|pull| pull.number));
            if has_come {
                self.stay_with(&ids);
            }
            self.rows = ids
                .into_iter()
                .zip(items)
                .map(|(id, pull)| Rc::new(Row::new(id, pull.clone(), cx)))
                .collect();
            if let Some(open) = self.open.as_mut().filter(|_| has_come) {
                // Its state or its title may be another one.
                let listed = self.rows.iter().find(|row| row.pull.number == open.row.pull.number);
                let is_listed = listed.is_some();
                if let Some(row) = listed {
                    open.row = row.clone();
                }
                if let Some(detail) = &mut open.detail {
                    let is_known = std::mem::take(&mut detail.is_ahead);
                    let (pull, is_quiet) = (open.row.pull.clone(), self.is_quiet);
                    detail.view.update(cx, |view, cx| {
                        view.follow(pull, cx);
                        if !is_known {
                            view.load(is_quiet, cx);
                        }
                    });
                }
                if !is_listed {
                    // Closed or merged by somebody else, or it never was one of these.
                    self.look(cx);
                }
            }
        }
        cx.notify();
    }

    /// Who reads one of these when the list comes again finds it where it was:
    /// the open one, or the first in view. Who is at the top sees what is new.
    fn stay_with(&self, ids: &[u64]) {
        let edge = px(HEADING);
        let is_scrolled = self.rows.first().is_some_and(|first| !self.stay.is_below(first.id, edge));
        match &self.open {
            Some(open) => self.stay.hold([open.row.id], Pixels::MIN),
            None if is_scrolled => {
                self.stay.hold(self.rows.iter().map(|row| row.id).filter(|id| ids.contains(id)), edge);
            }
            None => {}
        }
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let choose = move |state, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.choose(state, cx));
        };
        let refresh = IconButton::new("refresh", IconName::Fetch, cx.t("common.refreshTitle"));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(4.))
            .gap_y(px(6.))
            .px(px(14.))
            .py(px(8.))
            .border_b_1()
            .border_color(tokens(cx).border)
            .child(state_row(self.state, choose, cx).small())
            .child(div().flex_1())
            .child(refresh.on_click(cx.listener(|this, _, _, cx| this.ask(Why::Refresh, true, cx))))
    }

    fn row(&self, row: &Rc<Row>, cx: &mut Context<Self>) -> AnyElement {
        let tokens = tokens(cx);
        let is_open = self.is_open(row);
        let is_led = is_open.then(|| self.is_led.clone());
        let press = {
            let row = row.clone();
            cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                let host = this.pulls.read(cx).host().cloned();
                let pull = host.filter(|_| !this.is_open(&row)).zip(Some(row.pull.clone()));
                this.select(pull, window, cx);
            })
        };
        let (icon, colour) = glyph(&row.pull, &tokens);
        let id = SharedString::from(format!("pull:{}", row.id));
        let line = div()
            .id(id.clone())
            .test_support()
            .role(Role::Button)
            .aria_label(format!("{} {}", row.number, row.title))
            .aria_description(described(&row.pull, cx))
            .aria_expanded(is_open)
            .relative()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(14.))
            .py(px(5.))
            .border_b_1()
            .border_color(tokens.border)
            .cursor_pointer()
            .when(is_open, |this| this.bg(tokens.bg_alt.blend(tokens.wash_active)))
            .when(!is_open, |this| this.hover(|style| style.bg(tokens.wash_row)))
            .on_click(press)
            .child(Icon::new(icon).size(px(15.)).colour(colour))
            .child(
                div()
                    .flex_none()
                    .font_weight(tokens.semibold)
                    .text_color(tokens.fg_dim)
                    .child(row.number.clone()),
            )
            .child(div().flex_1().min_w_0().truncate().child(row.title.clone()))
            .children(is_led.map(|is_led| to_top(&is_led)))
            .when(!is_open, |this| this.child(self.stay.line(row.id)));
        let row = row.clone();
        with_focus(id.clone(), move |focus, window, cx| {
            let line = line
                .when(is_ringed(&focus, window, cx), |this| this.child(row_ring(cx)))
                .track_focus(&focus.tab_stop(true));
            if is_open {
                return line;
            }
            let card = HoverCard::new(id, move |window, cx| row.card(window, cx));
            card.width(DetailCard::WIDTH).on(line, window, cx)
        })
        .into_any_element()
    }
}

impl Panel for PullsPanel {
    fn count(&self, cx: &App) -> Option<usize> {
        self.pulls.read(cx).list().count()
    }

    fn ask(&mut self, why: Why, is_visible: bool, cx: &mut Context<Self>) {
        self.is_quiet = why != Why::Refresh;
        self.pulls.update(cx, |pulls, cx| pulls.ask(why, is_visible, cx));
    }
}

/// How often it is tried to fetch what was merged: longer than a fetch in the
/// background can take.
const TRIES: u32 = 120;
const BETWEEN: Duration = Duration::from_secs(1);

/// What was merged at the host is a new commit there. It is fetched as by
/// itself, if the user lets GitGud do that.
fn look_for_it(repo: &Entity<RepoState>, cx: &mut App) {
    let path = repo.read(cx).path().to_owned();
    let (fetches, profile) = (settings(cx).sync.minutes > 0, ticket(cx));
    cx.spawn(async move |cx| {
        if fetches {
            // Without the network it comes the next time. What talks to the
            // remotes already may have begun before the merge.
            for _ in 0..TRIES {
                let of = path.clone();
                let fetched = cx.update(|cx| AppModel::get(cx).read(cx).fetch_in_background(of));
                if fetched.await.map_or(true, |fetched| fetched.ran) {
                    break;
                }
                cx.background_executor().timer(BETWEEN).await;
                if !profile.holds() {
                    return; // it would take the logins of the next one
                }
            }
        }
        if profile.holds() {
            cx.update(|cx| {
                AppModel::get(cx).update(cx, |model, cx| model.refresh(&path, Scope::All, cx));
            });
        }
    })
    .detach();
}

impl Render for PullsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let had_keyboard = self.gone.take().filter(|gone| gone.focus.contains_focused(window, cx));
        if let Some(focus) = had_keyboard.and_then(|_| window.focused(cx)) {
            // Only once this picture is there it is known what is not in it.
            cx.defer_in(window, move |this, window, cx| {
                if !focus.is_rendered(window) {
                    this.focus.focus(window, cx);
                }
            });
        }
        self.stay.begin();
        let query = self.search.read(cx).text(cx);
        let list = self.pulls.read(cx).list();
        let (count, is_loading) = (list.count(), list.is_loading());
        let problem = list.problem().map(|problem| {
            let again = cx.weak_entity();
            let retry = move |_: &mut Window, cx: &mut App| {
                let _ = again.update(cx, |this, cx| this.ask(Why::Refresh, true, cx));
            };
            notice(problem, IconName::Pulls, retry, cx)
        });
        let has_none = (count == Some(0)).then(|| {
            let title = texts(cx).with("tabs.pulls.noPrs", &[("state", &cx.t(state_key(self.state)))]);
            EmptyState::new(IconName::Pulls, title).compact()
        });
        let has_no_match = count > Some(0) && !self.rows.iter().any(|row| row.is(&query));
        let has_no_match = has_no_match.then(|| {
            let state = EmptyState::new(IconName::Search, cx.t("tabs.pulls.noMatch"));
            state.hint(cx.t("tabs.pulls.noMatchHint")).compact()
        });
        let open = self.open.as_ref().map(|open| open.row.clone());
        // The open one stays, with what is being written in it, wherever it came
        // from.
        let is_listed = |open: &Rc<Row>| self.rows.iter().any(|row| Rc::ptr_eq(row, open));
        let first = open.iter().filter(|open| !is_listed(open));
        let seen: Vec<_> = first
            .chain(self.rows.iter().filter(|row| self.is_open(row) || row.is(&query)))
            .cloned()
            .collect();
        let rows = seen.iter().map(|row| {
            let line = self.row(row, cx);
            let Some(open) = self.open.as_ref().filter(|_| self.is_open(row)) else {
                return line;
            };
            let detail = open.detail.as_ref().map(|detail| detail.view.clone());
            let card = Sticky::new(line, div().w_full().children(detail)).top(px(HEADING));
            let card = div().relative().w_full().track_focus(&open.focus).child(card);
            card.child(self.stay.line(row.id)).into_any_element()
        });
        let rows: Vec<_> = rows.collect();
        let search = div().pt(px(6.)).pb(px(2.)).px(px(14.)).child(self.search.clone());
        div()
            .id("pulls-panel")
            .track_focus(&self.focus)
            .w_full()
            .flex()
            .flex_col()
            .child(self.head(cx))
            .when(count > Some(0), |this| this.child(search))
            .children(problem)
            .children(has_none)
            .when(is_loading, |this| this.child(loading(cx)))
            .children(rows)
            .children(has_no_match)
            .child(self.stay.end())
    }
}
