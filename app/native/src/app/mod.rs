//! What the interface knows: the profile, its settings, the open repositories,
//! and which of them is in front. Views read these entities and observe them;
//! what they decide is `gud-ui-core`'s.
//!
//! No entity is updated from inside its own update. What has to happen after
//! something changed belongs into an observer or `cx.defer`. From inside an
//! update of [`AppModel`] everything else here may be used, but not
//! [`AppModel::get`].

pub mod actions;
mod asked;
mod dragged;
pub mod flow;
mod library;
mod news;
mod page;
mod profile;
mod repo;
mod stores;
mod sync;
mod unsent;
mod update;
mod while_here;

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use futures::channel::oneshot;
use gpui::{prelude::*, App, Entity, EventEmitter, Global, SharedString, Subscription, Task};
use gud_app::hosting::Host;
use gud_app::problems::About;
use gud_app::repos::RepoSummary;
use gud_app::Event;
use gud_git::StatusReport;
use gud_integrations::PullRequest;
use gud_store::{Profile, Profiles, SessionTab, UiSettings};
use gud_ui_core::history::{History, Place, Step};
use gud_ui_core::hosting::Jumps;
use gud_ui_core::news::News;
use gud_ui_core::notices::Facts;
use gud_ui_core::repo::{Scope, Wanted};
use gud_ui_core::sync::Schedule;
use gud_ui_core::tabs::{Closed, Saving, Tabs};
use gud_ui_core::Millis;

pub use dragged::{DraggedRef, Ghost, Grip};
pub use library::Library;
pub use page::Page;
pub use repo::{Data, RepoEvent, RepoState};
pub use stores::{DraftStore, NoticeStore};
pub(crate) use unsent::is_same;
pub use unsent::{unsent, DraftKey, Moment, Sent, Unsent};
pub(crate) use update::refuse;

use self::page::Pages;
use crate::bridge::{Bridge, Epoch, Ticket};
use crate::overlay::{show_toast, Toast};
use crate::texts::error_text;

/// Milliseconds since 1970.
pub fn now() -> Millis {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    Millis::try_from(since.as_millis()).unwrap_or(Millis::MAX)
}

/// The settings and the stores are apart from the model, so that they can be
/// read while it is changed.
struct Shared {
    model: Entity<AppModel>,
    settings: Arc<UiSettings>,
    drafts: Entity<DraftStore>,
    notices: Entity<NoticeStore>,
}

impl Global for Shared {}

/// The settings of the interface. The model changes when they do.
pub fn settings(cx: &App) -> Arc<UiSettings> {
    cx.try_global::<Shared>().map_or_else(Arc::default, |shared| shared.settings.clone())
}

pub fn drafts(cx: &App) -> Entity<DraftStore> {
    cx.global::<Shared>().drafts.clone()
}

pub fn notices(cx: &App) -> Entity<NoticeStore> {
    cx.global::<Shared>().notices.clone()
}

/// Holds until another profile is chosen. Without a model there is only one.
pub fn ticket(cx: &App) -> Ticket {
    cx.try_global::<Shared>().map_or_else(Ticket::always, |shared| shared.model.read(cx).ticket())
}

/// A message in the corner.
pub fn tell(text: impl Into<SharedString>, cx: &mut App) {
    show_toast(Toast::new(text), cx);
}

/// The same for what went wrong. It can be read again later, behind the bell,
/// but does not count as unread: it was seen.
pub fn tell_error(text: impl Into<SharedString>, cx: &mut App) {
    note_error(text.into(), true, cx);
}

/// An error that stays unread, because a message is easily missed at the start.
fn warn(text: impl Into<SharedString>, cx: &mut App) {
    note_error(text.into(), false, cx);
}

fn note_error(text: SharedString, read: bool, cx: &mut App) {
    let text = error_text(&text, cx);
    if cx.has_global::<Shared>() {
        let note = Facts::Error { text: text.to_string() };
        notices(cx).update(cx, |notices, cx| notices.add(note, read, cx));
    }
    show_toast(Toast::error(text), cx);
}

/// What Git said last.
#[derive(Clone)]
pub struct CommandLog {
    /// Of which repository, and what was done.
    pub title: SharedString,
    pub output: SharedString,
    pub failed: bool,
}

/// What of a repository its tab shows, and with what it was compared.
struct Open {
    repo: Entity<RepoState>,
    status: Option<Arc<StatusReport>>,
    changes: usize,
    is_busy: bool,
    _changes: Subscription,
}

/// What a change goes back to when it cannot be saved.
#[derive(Default)]
struct Stored {
    settings: Arc<UiSettings>,
    profiles: Vec<Profile>,
    /// How often the user has changed a profile.
    changes: u64,
}

/// The whole program. It sends on what the core says; whoever it is for
/// subscribes.
pub struct AppModel {
    bridge: Bridge,
    profile: Epoch,
    profiles: Profiles,
    is_switching: bool,
    /// Wakes up who waits for the end of that.
    until_switched: Vec<oneshot::Sender<()>>,
    /// And who waits for something in this profile only.
    until_left: Vec<oneshot::Sender<()>>,
    /// The start is over: the tabs are there, if the settings could be read.
    is_ready: bool,
    /// Why the settings cannot be read, which was told. They are tried again.
    unread: Option<String>,
    /// As they are stored. What is shown may be on its way there.
    stored: Stored,
    load_later: Task<()>,
    /// The AI provider in use.
    ai: Option<String>,
    tabs: Tabs,
    /// One for each tab.
    open: HashMap<String, Open>,
    /// Without a tab, but something still runs there: see
    /// [`RepoState::reopen`].
    at_work: HashMap<String, (Entity<RepoState>, Subscription)>,
    /// What others want opened, see [`asked`].
    asked: VecDeque<String>,
    is_opening_asked: bool,
    library: Library,
    /// None until the tabs of the profile are there: saving any before would
    /// replace those.
    saving: Option<Saving>,
    save_later: Task<()>,
    history: History,
    pages: Pages,
    /// See [`AppModel::revision`] and [`AppModel::poll`].
    revision: u64,
    poll: u64,
    /// The pull request that the sidebar is to show next.
    jumps: Jumps<Host, PullRequest>,
    schedule: Schedule,
    news: News,
    is_visible: bool,
    log: Option<CommandLog>,
    is_log_open: bool,
    is_terminal_open: bool,
    about: Option<Arc<About>>,
    update: update::Update,
}

impl EventEmitter<Event> for AppModel {}

/// A repository that somebody chose or asked for is in front.
pub struct Shown;

impl EventEmitter<Shown> for AppModel {}

impl AppModel {
    pub fn new(bridge: Bridge, cx: &mut App) -> Entity<Self> {
        crate::memory::init(bridge.core(), cx);
        let model = cx.new(|_| Self {
            bridge: bridge.clone(),
            profile: Epoch::default(),
            profiles: Profiles::default(),
            is_switching: false,
            until_switched: Vec::new(),
            until_left: Vec::new(),
            is_ready: false,
            unread: None,
            stored: Stored::default(),
            load_later: Task::ready(()),
            ai: None,
            tabs: Tabs::default(),
            open: HashMap::new(),
            at_work: HashMap::new(),
            asked: VecDeque::new(),
            is_opening_asked: false,
            library: Library::default(),
            saving: None,
            save_later: Task::ready(()),
            history: History::default(),
            pages: Pages::default(),
            revision: 0,
            poll: 0,
            jumps: Jumps::default(),
            schedule: Schedule::new(now()),
            news: News::default(),
            is_visible: true,
            log: None,
            is_log_open: false,
            is_terminal_open: false,
            about: None,
            update: update::Update::default(),
        });
        let shared = Shared {
            model: model.clone(),
            settings: Arc::default(),
            drafts: cx.new(|_| DraftStore::default()),
            notices: cx.new(|_| NoticeStore::default()),
        };
        cx.set_global(shared);
        bridge.deliver(&model, |model, events, cx| model.hear(events, cx), cx);
        model
    }

    pub fn get(cx: &App) -> Entity<Self> {
        cx.global::<Shared>().model.clone()
    }

    fn hear(&mut self, events: Vec<Event>, cx: &mut Context<Self>) {
        for event in events {
            match &event {
                Event::FsChanged { path, only_files, last } => {
                    self.files_changed(path, *only_files, *last, cx)
                }
                Event::OpenRepo { path } => self.open_asked(path.clone(), cx),
                Event::UpdateProgress { received, total } => self.update_progress(*received, *total, cx),
                Event::SettingsDamaged => self.tell_damaged(cx),
                Event::AccountsChanged => self.accounts_changed_elsewhere(cx),
                _ => {}
            }
            cx.emit(event);
        }
    }

    pub fn bridge(&self) -> &Bridge {
        &self.bridge
    }

    /// Holds until another profile is chosen.
    pub fn ticket(&self) -> Ticket {
        self.profile.ticket()
    }

    /// False until there is something to show.
    pub fn is_ready(&self) -> bool {
        self.is_ready
    }

    /// Whether the settings are those of the user. While their files are out of
    /// reach they are the usual ones, and nothing is saved.
    pub fn has_settings(&self) -> bool {
        self.saving.is_some()
    }

    pub fn ai(&self) -> Option<&str> {
        self.ai.as_deref()
    }

    pub fn about(&self) -> Option<&Arc<About>> {
        self.about.as_ref()
    }

    // ---- tabs ----

    pub fn tabs(&self) -> &Tabs {
        &self.tabs
    }

    pub fn label(&self, path: &str) -> String {
        self.tabs.label(path)
    }

    /// The repository in front, also while a page covers it; None on the start
    /// page. See [`Self::front`].
    pub fn active(&self) -> Option<&Entity<RepoState>> {
        self.repo(self.tabs.active()?)
    }

    pub fn repo(&self, path: &str) -> Option<&Entity<RepoState>> {
        Some(&self.open.get(path)?.repo)
    }

    /// Shows a repository, in the tab it already has or in a new one.
    pub fn open(&mut self, path: &str, cx: &mut Context<Self>) {
        self.open_from(path, None, |_| {}, cx);
    }

    /// Shows a submodule beside the repository it belongs to.
    pub fn open_submodule(&mut self, path: &str, parent: &str, cx: &mut Context<Self>) {
        self.open_from(path, Some(parent.to_owned()), |_| {}, cx);
    }

    /// `then` runs once it is open. When it cannot be opened that is told, and
    /// `then` never runs.
    fn open_from(
        &mut self,
        path: &str,
        parent: Option<String>,
        then: impl FnOnce(&mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.get(path).is_some() {
            // At once, also while it is still being opened. One that is missing
            // is looked for again when it comes to the front.
            let is_shown = self.tabs.active() == Some(path);
            if self.tabs.show(path) {
                self.pages.close();
                self.tabs_changed(cx);
                if parent.is_none() {
                    cx.emit(Shown);
                }
            }
            if is_shown && self.tabs.is_missing(path) {
                self.refresh(path, Scope::All, cx);
            }
            self.load_library(cx);
            cx.defer(then);
            return;
        }
        // It would be among the recent ones of the next profile. A submodule is
        // not, and does not show there either.
        if parent.is_none() && !self.may_begin(cx) {
            return;
        }
        // Opening takes long enough to choose another one meanwhile.
        let wish = self.tabs.ask_to_show();
        // A submodule is reached through its repository, not the recent list.
        let remember = parent.is_none();
        let open = self.open.iter().map(|(path, open)| (path.clone(), open.repo.read(cx).ticket()));
        let open: Vec<(String, Ticket)> = open.collect();
        self.open_in_core(path.to_owned(), remember, cx, move |this, opened, cx| match opened {
            Ok(summary) => {
                let root = summary.path.clone();
                // Another way to a tab that was closed meanwhile: it stays so.
                let was_closed = open.iter().any(|(path, ticket)| *path == root && !ticket.holds());
                if was_closed && this.tabs.get(&root).is_none() {
                    return;
                }
                if this.tabs.add(SessionTab { path: root.clone(), alias: None, parent }) {
                    this.add_repo(&root, cx);
                    this.has_opened(&root, summary, cx);
                }
                if this.tabs.show_if_wanted(wish, &root) {
                    this.pages.close();
                    if remember {
                        cx.emit(Shown);
                    }
                }
                this.tabs_changed(cx);
                this.load_library(cx);
                cx.defer(then);
            }
            Err(error) => tell_error(error, cx),
        });
    }

    /// `then` hears of it unless another profile was chosen meanwhile. The core
    /// must not keep a repository open that nobody has.
    fn open_in_core(
        &mut self,
        path: String,
        remember: bool,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<RepoSummary, String>, &mut Context<Self>) + 'static,
    ) {
        let ticket = self.ticket();
        let opened =
            self.bridge.core().run(move |core| async move { core.open_repo(path, Some(remember)).await });
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            let _ = this.update(cx, |this, cx| {
                let root = opened.as_ref().ok().map(|summary| summary.path.clone());
                if ticket.holds() {
                    then(this, opened, cx);
                }
                if let Some(root) = root.filter(|root| !this.open.contains_key(root)) {
                    this.close_in_core(root);
                }
            });
        })
        .detach();
    }

    fn close_in_core(&self, path: String) {
        drop(self.bridge.core().run_ordered(move |core| core.close_repo(path)));
    }

    fn add_repo(&mut self, path: &str, cx: &mut Context<Self>) {
        let (bridge, profile) = (self.bridge.clone(), self.profile_id());
        let repo = match self.at_work.remove(path) {
            Some((repo, _)) => {
                repo.update(cx, |repo, cx| repo.reopen(profile, cx));
                repo
            }
            None => cx.new(|cx| RepoState::new(path, profile, bridge, cx)),
        };
        let changes = cx.observe(&repo, |this, repo, cx| this.repo_changed(&repo, cx));
        let open = Open { repo, status: None, changes: 0, is_busy: false, _changes: changes };
        self.open.insert(path.to_owned(), open);
    }

    /// A tab that was there before the core had its repository.
    fn has_opened(&mut self, path: &str, summary: RepoSummary, cx: &mut Context<Self>) {
        let root = summary.path.clone();
        if !self.tabs.set_path(path, &root) {
            // Two saved paths lead to the same repository.
            self.close(path, cx);
            return;
        }
        self.tabs.set_missing(&root, false);
        if path != root && self.at_work.contains_key(&root) {
            self.open.remove(path);
            self.add_repo(&root, cx);
            let is_shown = self.tabs.active() == Some(&root);
            if let Some(open) = self.open.remove(&root) {
                open.repo.update(cx, |repo, _| repo.set_shown(is_shown));
                self.open.insert(path.to_owned(), open);
            }
        }
        let Some(open) = self.open.remove(path) else { return };
        open.repo.update(cx, |repo, cx| repo.opened(summary.path, summary.report, cx));
        self.open.insert(root.clone(), open);
        if self.tabs.active() == Some(&root) {
            self.refresh(&root, Scope::All, cx);
        }
        cx.notify();
    }

    fn has_not_opened(&mut self, path: &str, error: String, cx: &mut Context<Self>) {
        self.tabs.set_missing(path, true);
        if let Some(repo) = self.repo(path).cloned() {
            repo.update(cx, |repo, cx| repo.not_opened(error, cx));
        }
        cx.notify();
    }

    /// The start page; the tabs stay.
    pub fn go_home(&mut self, cx: &mut Context<Self>) {
        self.pages.close();
        self.tabs.go_home();
        self.tabs_changed(cx);
    }

    /// What Ctrl+Tab shows, or Ctrl+Shift+Tab with `back`.
    pub fn show_neighbour(&mut self, back: bool, cx: &mut Context<Self>) {
        if let Some(path) = self.tabs.neighbour(back).map(str::to_owned) {
            self.open(&path, cx);
        }
    }

    /// Closes a tab together with its submodules.
    pub fn close(&mut self, path: &str, cx: &mut Context<Self>) {
        let closed = self.tabs.close(path);
        self.closed(closed, cx);
    }

    pub fn close_others(&mut self, path: &str, cx: &mut Context<Self>) {
        let closed = self.tabs.close_others(path);
        self.closed(closed, cx);
    }

    fn closed(&mut self, closed: Closed, cx: &mut Context<Self>) {
        for path in closed.paths {
            self.forget_repo(&path, cx);
        }
        self.tabs_changed(cx);
    }

    fn forget_repo(&mut self, path: &str, cx: &mut Context<Self>) {
        if let Some(open) = self.open.remove(path) {
            open.repo.update(cx, |repo, _| repo.close());
            if open.repo.read(cx).is_at_work() {
                let of = path.to_owned();
                let ends = cx.observe(&open.repo, move |this, repo, cx| {
                    if !repo.read(cx).is_at_work() {
                        this.at_work.remove(&of);
                    }
                });
                self.at_work.insert(path.to_owned(), (open.repo, ends));
            }
            self.close_in_core(path.to_owned());
        }
    }

    /// An empty name gives the tab its own back.
    pub fn set_alias(&mut self, path: &str, alias: &str, cx: &mut Context<Self>) {
        self.tabs.set_alias(path, Some(alias));
        self.tabs_changed(cx);
    }

    /// Into a gap between two tabs, as [`Tabs::landing`] counts them.
    pub fn move_tab(&mut self, path: &str, gap: usize, cx: &mut Context<Self>) {
        if self.tabs.move_to(path, gap) {
            self.tabs_changed(cx);
        }
    }

    /// After every change of the tabs. Whatever came to the front is read
    /// again: only the one in front is kept up to date completely.
    fn tabs_changed(&mut self, cx: &mut Context<Self>) {
        if self.tabs.tabs().is_empty() {
            self.pages.leave_focus();
        }
        let active = self.tabs.active().map(str::to_owned);
        let mut came = None;
        for (path, open) in &self.open {
            let is_shown = active.as_ref() == Some(path);
            let was_shown = open.repo.update(cx, |repo, _| repo.set_shown(is_shown));
            if is_shown && !was_shown {
                came = Some(path.clone());
            }
        }
        if let Some(path) = came {
            self.refresh(&path, Scope::All, cx);
        }
        self.record(cx);
        self.save_session_soon(cx);
        cx.notify();
    }

    // ---- repositories ----

    /// Reads a repository again.
    pub fn refresh(&mut self, path: &str, scope: Scope, cx: &mut Context<Self>) {
        self.refresh_for(path, Wanted::now(scope), cx);
    }

    fn refresh_for(&mut self, path: &str, wanted: Wanted, cx: &mut Context<Self>) {
        let Some(repo) = self.repo(path).cloned() else { return };
        if repo.read(cx).is_open() {
            repo.update(cx, |repo, cx| drop(repo.refresh_for(wanted, cx)));
        } else if self.tabs.is_missing(path) {
            // Perhaps its drive is there by now.
            let path = path.to_owned();
            self.open_in_core(path.clone(), false, cx, move |this, opened, cx| match opened {
                Ok(summary) => this.has_opened(&path, summary, cx),
                Err(error) => this.has_not_opened(&path, error, cx),
            });
        }
    }

    /// The window has the focus again: anything can have happened.
    pub fn refresh_active(&mut self, cx: &mut Context<Self>) {
        self.refresh_active_for(Instant::now(), cx);
    }

    /// The same, but nothing is read again that was read after it had `changed`.
    pub fn refresh_active_for(&mut self, changed: Instant, cx: &mut Context<Self>) {
        if let Some(path) = self.tabs.active().map(str::to_owned) {
            self.refresh_for(&path, Wanted { scope: Scope::All, changed }, cx);
        }
    }

    /// GitGud's own commands are heard of as well, but are followed by a refresh
    /// of their own, which mostly has seen it.
    fn files_changed(&mut self, path: &str, only_files: bool, last: Instant, cx: &mut Context<Self>) {
        // Of the others only the number at the tab is seen. The rest is read
        // when they come to the front.
        let is_behind = self.tabs.active() != Some(path);
        if let Some(repo) = self.repo(path).cloned() {
            let is_enough = is_behind || (only_files && !repo.read(cx).is_due());
            let scope = if is_enough { Scope::Files } else { Scope::All };
            repo.update(cx, |repo, cx| drop(repo.refresh_for(Wanted { scope, changed: last }, cx)));
        }
    }

    fn repo_changed(&mut self, repo: &Entity<RepoState>, cx: &mut Context<Self>) {
        let state = repo.read(cx);
        let path = state.path().to_owned();
        let Some(open) = self.open.get_mut(&path) else { return };
        let status = state.data().status.clone();
        let changes = status.as_ref().map_or(0, |status| gud_ui_core::changes::split(status).total);
        let is_busy = state.operations().is_any();
        if (changes, is_busy) != (open.changes, open.is_busy) {
            (open.changes, open.is_busy) = (changes, is_busy);
            cx.notify();
        }
        let is_new = match (&open.status, &status) {
            (Some(old), Some(new)) => !Arc::ptr_eq(old, new),
            (old, new) => old.is_none() != new.is_none(),
        };
        if is_new {
            open.status = status.clone();
        }
        if let Some(status) = status.filter(|_| is_new) {
            self.follow_status(&path, &status, cx);
        }
        self.record(cx);
    }

    fn follow_status(&mut self, path: &str, status: &StatusReport, cx: &mut Context<Self>) {
        notices(cx).update(cx, |all, cx| all.change(cx, |all| all.settle_commits(path, status)));
        let moved = drafts(cx).update(cx, |drafts, cx| {
            let moved = drafts.drafts().get(path).amend;
            // Without this every status would count as a change of the drafts.
            moved.then(|| {
                drafts.change(cx, |drafts| match drafts.follow_head(path, status) {
                    Some(moved) => (moved.save, moved.message_of),
                    None => (None, None),
                })
            })
        });
        let Some(oid) = moved.flatten() else { return };
        // Clears the message that ticking "Amend" had loaded, unless it was
        // changed.
        let (bridge, ticket, path) = (self.bridge.clone(), self.ticket(), path.to_owned());
        let of = path.clone();
        let done = move |_: &mut Self, message: Result<String, String>, cx: &mut Context<Self>| {
            let Ok(message) = message else { return };
            drafts(cx).update(cx, |drafts, cx| {
                drafts.change(cx, |drafts| (drafts.forget_message(&path, &message), ()));
            });
        };
        bridge.call(ticket, |core| async move { core.commit_message(of, oid).await }, done, cx);
    }

    /// How many files of a tab are changed.
    pub fn changes(&self, path: &str) -> usize {
        self.open.get(path).map_or(0, |open| open.changes)
    }

    // ---- back and forward ----

    fn here(&self, cx: &App) -> Place {
        match self.page() {
            Page::Settings(tab) => return Place::Settings(tab),
            Page::Focus => return Place::Focus,
            Page::Repositories => {}
        }
        let Some(repo) = self.active() else { return Place::Home };
        let repo = repo.read(cx);
        let view = repo.view();
        Place::Repo {
            path: repo.path().to_owned(),
            commit: view.commit().map(str::to_owned),
            commit_file: view.commit_file.clone(),
            changed_file: view.changed_file.clone(),
        }
    }

    fn record(&mut self, cx: &App) {
        if self.is_ready && !self.is_switching {
            self.history.record(now(), self.here(cx));
        }
    }

    /// Where the user was before, or after that.
    pub fn go(&mut self, step: Step, cx: &mut Context<Self>) {
        if !self.is_ready || self.is_switching {
            return;
        }
        let (here, open) = (self.here(cx), &self.open);
        let exists = |place: &Place| match place {
            Place::Home | Place::Settings(_) => true,
            Place::Focus => !open.is_empty(),
            Place::Repo { path, commit, changed_file, .. } => open.get(path).is_some_and(|open| {
                let repo = open.repo.read(cx);
                let status = repo.data().status.as_deref();
                commit.as_ref().is_none_or(|oid| repo.has_commit(oid))
                    && changed_file.as_ref().is_none_or(|file| {
                        status.is_some_and(|status| gud_ui_core::changes::locate(status, file).is_some())
                    })
            }),
        };
        let place = self.history.go(now(), step, here, exists);
        match place {
            Some(Place::Repo { path, commit, commit_file, changed_file }) => {
                let Some(repo) = self.repo(&path).cloned() else { return };
                repo.update(cx, |repo, cx| {
                    let file = changed_file
                        .and_then(|file| gud_ui_core::changes::locate(repo.data().status.as_deref()?, &file));
                    match commit {
                        Some(oid) => drop(repo.go_to_commit(&oid, cx)),
                        None => repo.select(None, cx),
                    }
                    repo.open_commit_file(commit_file, cx);
                    repo.open_changed_file(file, cx);
                });
                self.tabs.show(&path);
                self.pages.close();
                self.tabs_changed(cx);
            }
            Some(Place::Home) => self.go_home(cx),
            Some(Place::Settings(tab)) => self.show_page(Page::Settings(tab), cx),
            Some(Place::Focus) => self.show_page(Page::Focus, cx),
            None => {}
        }
    }

    // ---- the panels that are the same for all repositories ----

    pub fn log(&self) -> Option<&CommandLog> {
        self.log.as_ref()
    }

    fn set_log(&mut self, log: CommandLog, cx: &mut Context<Self>) {
        self.log = Some(log);
        cx.notify();
    }

    pub fn is_log_open(&self) -> bool {
        self.is_log_open
    }

    pub fn show_log(&mut self, open: bool, cx: &mut Context<Self>) {
        self.is_log_open = open;
        cx.notify();
    }

    pub fn is_terminal_open(&self) -> bool {
        self.is_terminal_open
    }

    pub fn show_terminal(&mut self, open: bool, cx: &mut Context<Self>) {
        self.is_terminal_open = open;
        cx.notify();
    }
}
