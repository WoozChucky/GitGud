//! What an account can clone, by its owners.

use gpui::{
    div, prelude::*, px, App, Context, Entity, EventEmitter, FocusHandle, Focusable, ListAlignment,
    ListState, SharedString, Subscription, Window,
};
use gpui_base::{Scrollbar, TestSupportExt as _};
use gud_integrations::AccountRepo;
use gud_ui_core::history::SettingsTab;

use super::clone::labelled;
use super::parts::close_top;
use crate::accounts::{self, Listing, Owner, Service};
use crate::app::{tell_error, AppModel};
use crate::bridge::Epoch;
use crate::overlay::error_box;
use crate::texts::{texts, words, Translate as _};
use crate::theme::tokens;
use crate::ui::{
    badge, one_line, paragraph, tab_list, Button, ButtonKind, EmptyState, FieldEvent, IconButton, IconName,
    Press, Spinner, TabRows, TextField, SCROLLBAR,
};

/// More are found by typing.
const SHOWN: usize = 200;

pub enum AccountEvent {
    /// This address.
    Picked(String),
    /// Enter, after one was picked.
    Submit,
}

enum State {
    Looking,
    Failed(String),
    Known(Listing),
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Row {
    Owner(String),
    /// Which one of the list.
    Repo(usize),
    /// So many more.
    More(usize),
    NoMatch,
    Nothing,
}

/// Its owner, which can have several parts, and its own name.
fn parts(repo: &AccountRepo) -> (&str, &str) {
    repo.full_name.rsplit_once('/').unwrap_or(("", &repo.full_name))
}

fn rows(repos: &[AccountRepo], typed: &str) -> Vec<Row> {
    let typed = typed.trim().to_lowercase();
    let matches = repos.iter().enumerate().filter(|(_, repo)| repo.full_name.to_lowercase().contains(&typed));
    let matches: Vec<_> = matches.collect();
    if matches.is_empty() {
        return vec![if repos.is_empty() { Row::Nothing } else { Row::NoMatch }];
    }
    let mut owners: Vec<(&str, Vec<Row>)> = Vec::new();
    for (at, repo) in matches.iter().take(SHOWN) {
        let (owner, _) = parts(repo);
        match owners.iter_mut().find(|(known, _)| *known == owner) {
            Some((_, rows)) => rows.push(Row::Repo(*at)),
            None => owners.push((owner, vec![Row::Repo(*at)])),
        }
    }
    let of = |(owner, repos): (&str, Vec<Row>)| std::iter::once(Row::Owner(owner.to_owned())).chain(repos);
    let mut rows: Vec<_> = owners.into_iter().flat_map(of).collect();
    if let Some(more) = matches.len().checked_sub(SHOWN).filter(|more| *more > 0) {
        rows.push(Row::More(more));
    }
    rows
}

pub struct AccountRepos {
    host: Service,
    owner: Owner,
    state: State,
    asked: Epoch,
    /// Is asked for again, while the last answer is still there.
    is_busy: bool,
    is_disabled: bool,
    picked: String,
    filter: Entity<TextField>,
    rows: Vec<Row>,
    list: TabRows,
    organization: Entity<TextField>,
    is_naming: bool,
    not_named: Option<String>,
    /// The first field that appears gets the keyboard, but only from here: it is
    /// not taken away from where the user went meanwhile.
    before: Option<FocusHandle>,
    revision: u64,
    _events: [Subscription; 3],
}

impl EventEmitter<AccountEvent> for AccountRepos {}

impl AccountRepos {
    pub fn new(host: Service, before: FocusHandle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = AppModel::get(cx);
        let label = words(|cx| cx.t("repoDialog.filterAccount"));
        let filter = cx.new(|cx| TextField::new(label.clone(), window, cx).placeholder(label, window, cx));
        let label = words(|cx| cx.t("settings.integrations.azureOrganization"));
        let organization = cx.new(|cx| {
            TextField::new(label, window, cx).placeholder("https://dev.azure.com/contoso", window, cx)
        });
        let events = [
            cx.subscribe(&filter, |this, _, event, cx| match event {
                FieldEvent::Change => this.fill(cx),
                FieldEvent::Submit if !this.picked.is_empty() => cx.emit(AccountEvent::Submit),
                FieldEvent::Submit => {}
            }),
            cx.subscribe_in(&organization, window, |this, _, event, window, cx| match event {
                FieldEvent::Change => cx.notify(),
                FieldEvent::Submit => this.name_organization(window, cx),
            }),
            // Another account, or none.
            cx.observe_in(&model, window, |this, model, window, cx| {
                let revision = model.read(cx).revision();
                if revision != this.revision {
                    this.revision = revision;
                    this.load(window, cx);
                }
            }),
        ];
        let mut this = Self {
            host,
            owner: Owner::now(cx),
            state: State::Looking,
            asked: Epoch::default(),
            is_busy: false,
            is_disabled: false,
            picked: String::new(),
            filter,
            rows: Vec::new(),
            list: TabRows::new(ListState::new(0, ListAlignment::Top, px(200.))),
            organization,
            is_naming: false,
            not_named: None,
            before: Some(before),
            revision: model.read(cx).revision(),
            _events: events,
        };
        this.load(window, cx);
        this
    }

    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        self.is_disabled = disabled;
        self.check_pick(cx);
        cx.notify();
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let latest = self.asked.next();
        let host = self.host;
        self.is_busy = true;
        if matches!(self.state, State::Failed(_)) {
            self.state = State::Looking;
        }
        cx.notify();
        let listing = self.owner.run(move |core, profile| accounts::repositories(core, profile, host), cx);
        cx.spawn_in(window, async move |this, cx| {
            let listing = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !latest.holds() || !this.owner.is_shown() {
                    return;
                }
                this.is_busy = false;
                this.is_naming = false;
                this.state = listing.map_or_else(State::Failed, State::Known);
                this.check_pick(cx);
                this.fill(cx);
                this.take_keyboard(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The list can be of another account now. Not while the picked one is
    /// cloned: that may have to be tried again.
    fn check_pick(&mut self, cx: &mut Context<Self>) {
        let State::Known(listing) = &self.state else { return };
        let is_there = match listing {
            Listing::Repos(repos) => repos.iter().any(|repo| repo.clone_url == self.picked),
            _ => false,
        };
        if !is_there && !self.picked.is_empty() && !self.is_disabled {
            self.pick(String::new(), cx);
        }
    }

    fn take_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = match &self.state {
            State::Known(Listing::Repos(_)) => &self.filter,
            State::Known(Listing::Unnamed) => &self.organization,
            _ => return,
        };
        let field = field.focus_handle(cx);
        if self.before.is_some() && window.focused(cx) == self.before {
            field.focus(window, cx);
        }
        self.before = None;
    }

    fn fill(&mut self, cx: &mut Context<Self>) {
        let State::Known(Listing::Repos(repos)) = &self.state else { return };
        self.rows = rows(repos, &self.filter.read(cx).text(cx));
        self.list.list.reset(self.rows.len());
        cx.notify();
    }

    fn name_organization(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.organization.read(cx).text(cx).trim().to_owned();
        if self.is_naming || name.is_empty() {
            return;
        }
        (self.is_naming, self.not_named) = (true, None);
        cx.notify();
        self.before = window.focused(cx);
        let named = self.owner.run(|core, profile| accounts::set_organization(core, profile, name), cx);
        cx.spawn_in(window, async move |this, cx| {
            let named = named.await;
            let shown = this.update_in(cx, |this, window, cx| match named.clone() {
                Ok(()) => this.load(window, cx),
                Err(error) => {
                    (this.is_naming, this.not_named) = (false, Some(error));
                    cx.notify();
                }
            });
            if let (Err(_), Err(error)) = (shown, named) {
                let _ = cx.update(|_, cx| tell_error(error, cx)); // the dialog is closed
            }
        })
        .detach();
    }

    fn pick(&mut self, url: String, cx: &mut Context<Self>) {
        self.picked.clone_from(&url);
        cx.emit(AccountEvent::Picked(url));
        cx.notify();
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tokens = tokens(cx);
        let hint = |text: SharedString| {
            div().child(paragraph(text)).my(px(10.)).mx(px(8.)).text_color(tokens.fg_dim).into_any_element()
        };
        match self.rows.get(at) {
            Some(Row::Owner(owner)) => div()
                .mt(px(if at == 0 { 4. } else { 12. }))
                .mb(px(4.))
                .mx(px(8.))
                .truncate()
                .font_weight(gpui::FontWeight::BOLD)
                .text_size(tokens.text_sm)
                .text_color(tokens.fg_dim)
                .child(one_line(owner))
                .into_any_element(),
            Some(Row::Repo(repo)) => self.repo(*repo, cx),
            Some(Row::More(more)) => hint(texts(cx).with("repoDialog.more", &[("n", more)]).into()),
            Some(Row::NoMatch) => hint(cx.t("empty.searchTitle")),
            Some(Row::Nothing) => hint(cx.t("repoDialog.noRepos")),
            None => div().into_any_element(),
        }
    }

    fn repo(&self, at: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let State::Known(Listing::Repos(repos)) = &self.state else { return div().into_any_element() };
        let Some(repo) = repos.get(at) else { return div().into_any_element() };
        let tokens = tokens(cx);
        let is_picked = self.picked == repo.clone_url;
        let name = one_line(parts(repo).1);
        let about = repo.description.as_deref().map(one_line);
        let private = repo.private.then(|| cx.t("repoDialog.private"));
        let said: Vec<_> =
            [Some(one_line(&repo.full_name)), private.clone(), about.clone()].into_iter().flatten().collect();
        let mut press = Press::new(("repo", at), said.join(" "));
        press.pressed = Some(is_picked);
        press.disabled = self.is_disabled;
        press.tooltip = Some(about.clone().unwrap_or_else(|| one_line(&repo.full_name)));
        let url = repo.clone_url.clone();
        press.on_click = Some(Box::new(cx.listener(move |this, _, _, cx| this.pick(url.clone(), cx))));
        press
            .element(0., tokens.radius_sm)
            .w_full()
            .gap(px(10.))
            .h(px(34.))
            .px(px(8.))
            .rounded(tokens.radius_sm)
            .text_size(tokens.text_md)
            .map(|this| match is_picked {
                true => this.bg(tokens.wash_selected),
                false => this.hover(|style| style.bg(tokens.wash_row)),
            })
            .child(
                div()
                    .flex_none()
                    .max_w(gpui::relative(0.6))
                    .truncate()
                    .font_weight(tokens.medium)
                    .child(name),
            )
            .children(private.map(|private| badge(private, cx)))
            .child(div().flex_1().min_w_0().truncate().text_color(tokens.fg_dim).children(about))
            .into_any_element()
    }

    fn repos(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let refresh = IconButton::new("refresh", IconName::Fetch, cx.t("common.refreshTitle"))
            .busy(self.is_busy)
            .disabled(self.is_busy || self.is_disabled)
            .on_click(cx.listener(|this, _, window, cx| this.load(window, cx)));
        let filter = div().flex_none().flex().items_center().gap(px(6.));
        let filter = filter.child(div().flex_1().min_w_0().child(self.filter.clone())).child(refresh);
        let list = &self.list.list;
        let room = list.viewport_bounds().size.height;
        if room == px(0.) {
            // Only the second picture knows whether everything fits.
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        let height = |row: &Row| if matches!(row, Row::Repo(_)) { px(34.) } else { px(32.) };
        let is_long = room > px(0.) && self.rows.iter().map(height).sum::<gpui::Pixels>() > room;
        let of = cx.weak_entity();
        let key = move |at: usize, cx: &App| {
            let of = of.upgrade()?;
            let this = of.read(cx);
            let (Some(Row::Repo(at)), State::Known(Listing::Repos(repos))) = (this.rows.get(at), &this.state)
            else {
                return None;
            };
            repos.get(*at).map(|repo| repo.clone_url.clone().into())
        };
        let rows = tab_list(
            &self.list,
            key,
            cx.processor(move |this, at, _, cx| {
                let row = this.row(at, cx);
                div().w_full().when(is_long, |this| this.pr(SCROLLBAR)).child(row).into_any_element()
            }),
        );
        div().size_full().flex().flex_col().gap(px(8.)).child(filter).child(
            div()
                .id("account-repos")
                .test_support()
                .relative()
                .flex_1()
                .min_h_0()
                .child(rows)
                .child(Scrollbar::vertical(list)),
        )
    }

    fn unnamed(&self, cx: &mut Context<Self>) -> gpui::Div {
        let is_empty = self.organization.read(cx).text(cx).trim().is_empty();
        let show = Button::new("show", cx.t("repoDialog.showRepos"))
            .kind(ButtonKind::Primary)
            .disabled(self.is_naming || is_empty)
            .on_click(cx.listener(|this, _, window, cx| this.name_organization(window, cx)));
        let row = div().flex().gap(px(6.));
        let row = row.child(div().flex_1().min_w_0().child(self.organization.clone())).child(show);
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(labelled(cx.t("settings.integrations.azureOrganization"), row, cx))
            .child(paragraph(cx.t("repoDialog.organizationHint")).text_color(tokens(cx).fg_dim))
            .children(self.not_named.clone().map(|error| error_box(error.into(), cx)))
    }
}

impl Render for AccountRepos {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.state {
            State::Looking => div()
                .flex()
                .items_center()
                .gap(px(9.))
                .mx(px(8.))
                .my(px(14.))
                .text_color(tokens(cx).fg_dim)
                .child(Spinner::new("looking"))
                .child(paragraph(cx.t("repoDialog.looking"))),
            State::Failed(error) => {
                let retry = cx.listener(|this, _, window, cx| this.load(window, cx));
                let retry = Button::new("retry", cx.t("common.retry")).on_click(retry);
                let error = error_box(error.clone().into(), cx);
                div().flex().flex_col().gap(px(8.)).child(error).child(div().flex().child(retry))
            }
            State::Known(Listing::Disconnected) => {
                let name = self.host.name();
                let label = texts(cx).with("settings.integrations.connectTo", &[("name", &name)]);
                let hint = texts(cx).with("repoDialog.connectHint", &[("name", &name)]);
                let none = EmptyState::new(IconName::Plug, cx.t("settings.integrations.notConnected"));
                div().child(none.hint(hint).action("connect", label, |event, window, cx| {
                    close_top(event, window, cx);
                    crate::settings::open(SettingsTab::Integrations, cx);
                }))
            }
            State::Known(Listing::Unnamed) => self.unnamed(cx),
            State::Known(Listing::Repos(_)) => self.repos(window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(full_name: &str) -> AccountRepo {
        let clone_url = format!("https://git.example.com/{full_name}.git");
        AccountRepo { full_name: full_name.into(), clone_url, private: false, description: None }
    }

    #[test]
    fn an_owner_is_named_once_with_all_that_is_theirs() {
        let repos = ["ada/one", "org/group/two", "ada/three", "alone"].map(repo);
        let owner = |name: &str| Row::Owner(name.into());
        let all = [
            owner("ada"),
            Row::Repo(0),
            Row::Repo(2),
            owner("org/group"),
            Row::Repo(1),
            owner(""),
            Row::Repo(3),
        ];
        assert_eq!(rows(&repos, ""), all);
        assert_eq!(rows(&repos, " GROUP/t "), [owner("org/group"), Row::Repo(1)]);
        assert_eq!((rows(&repos, "x"), rows(&[], "x")), (vec![Row::NoMatch], vec![Row::Nothing]));
    }

    #[test]
    fn only_so_many_are_drawn() {
        let repos: Vec<_> = (0..SHOWN + 5).map(|at| repo(&format!("ada/{at}"))).collect();
        let shown = rows(&repos, "");
        assert_eq!((shown.len(), shown.last()), (SHOWN + 2, Some(&Row::More(5))));
        assert_eq!(rows(&repos[..SHOWN], "").last(), Some(&Row::Repo(SHOWN - 1)));
    }
}
