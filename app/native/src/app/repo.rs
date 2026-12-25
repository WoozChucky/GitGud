//! One open repository: what is known about it, and what of it the user looks
//! at. Views observe it. What they get are shared lists that stay the same
//! object until something in them changes, so `Arc::ptr_eq` tells whether there
//! is anything to do.

mod history;

use std::future::Future;
use std::sync::Arc;

use futures::channel::oneshot;
use gpui::{prelude::*, SharedString};
use gud_app::{Core, ProfileId};
use gud_git::ops::cherry::CherryPickStatus;
use gud_git::ops::conflicts::ConflictFile;
use gud_git::ops::rebase::RebaseStatus;
use gud_git::{
    BranchInfo, GraphFeed, GraphRow, RemoteBranchInfo, RemoteInfo, StashEntry, StatusReport, SubmoduleInfo,
    TagInfo, WorktreeInfo,
};
use gud_graph::GraphModel;
use gud_ui_core::changes::OpenFile;
use gud_ui_core::menus::Facts;
use gud_ui_core::repo::{Failure, Operation, Operations, Refresh, Scope, View, Window as Loaded};
use gud_ui_core::tabs::repo_name;
use tokio::sync::{Mutex, OwnedMutexGuard};

use super::flow::takes_turns;
use crate::bridge::{Bridge, Epoch, Ticket};
use crate::memory;

/// What Git says about a repository. `None` means not read yet.
#[derive(Clone, Default)]
pub struct Data {
    pub status: Option<Arc<StatusReport>>,
    /// The newest commits, without the lines between them.
    pub graph: Option<Arc<GraphFeed>>,
    /// All commits, as far as they are read.
    pub history: Option<Arc<GraphModel>>,
    pub branches: Option<Arc<Vec<BranchInfo>>>,
    pub conflicts: Arc<Vec<ConflictFile>>,
    pub rebase: Option<Arc<RebaseStatus>>,
    pub cherry_pick: Option<Arc<CherryPickStatus>>,
    // Only read while the repository is in front.
    pub remotes: Option<Arc<Vec<RemoteInfo>>>,
    pub remote_branches: Option<Arc<Vec<RemoteBranchInfo>>>,
    pub tags: Option<Arc<Vec<TagInfo>>>,
    pub stashes: Option<Arc<Vec<StashEntry>>>,
    pub worktrees: Option<Arc<Vec<WorktreeInfo>>>,
    pub submodules: Option<Arc<Vec<SubmoduleInfo>>>,
}

impl Data {
    /// For the menus of `gud-ui-core`.
    pub fn facts<'a>(&'a self, hidden: &'a [String]) -> Facts<'a> {
        fn list<T>(list: &Option<Arc<Vec<T>>>) -> &[T] {
            list.as_ref().map_or(&[], |list| list.as_slice())
        }
        Facts {
            current: self.status.as_ref().and_then(|status| status.branch.as_deref()),
            branches: list(&self.branches),
            remotes: list(&self.remotes),
            remote_branches: list(&self.remote_branches),
            worktrees: list(&self.worktrees),
            hidden,
        }
    }

    fn is_same(&self, other: &Data) -> bool {
        fn same<T>(one: &Option<Arc<T>>, other: &Option<Arc<T>>) -> bool {
            match (one, other) {
                (Some(one), Some(other)) => Arc::ptr_eq(one, other),
                (one, other) => one.is_none() == other.is_none(),
            }
        }
        same(&self.status, &other.status)
            && same(&self.graph, &other.graph)
            && same(&self.history, &other.history)
            && same(&self.branches, &other.branches)
            && Arc::ptr_eq(&self.conflicts, &other.conflicts)
            && same(&self.rebase, &other.rebase)
            && same(&self.cherry_pick, &other.cherry_pick)
            && same(&self.remotes, &other.remotes)
            && same(&self.remote_branches, &other.remote_branches)
            && same(&self.tags, &other.tags)
            && same(&self.stashes, &other.stashes)
            && same(&self.worktrees, &other.worktrees)
            && same(&self.submodules, &other.submodules)
    }
}

/// The old one where nothing changed. Runs on the threads of the core: a list
/// can be long.
fn kept<T: PartialEq>(old: Option<Arc<T>>, new: T) -> Arc<T> {
    old.filter(|old| **old == new).unwrap_or_else(|| Arc::new(new))
}

/// What a view has to do itself. Whoever sends one does not have to know who
/// is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoEvent {
    /// The graph should scroll to this commit.
    Reveal(String),
    /// Ctrl+F: search the commits. A view that has something of its own to
    /// search stops the key while it has the focus.
    Find,
    /// Ctrl+Alt+F: to the filter of the sidebar.
    Filter,
    /// Everything was read again, also when it is the same as before. A file
    /// can have another text although Git says the same about it. Of a long
    /// history the older part may still be on its way.
    Refreshed,
}

impl gpui::EventEmitter<RepoEvent> for RepoState {}

pub struct RepoState {
    path: String,
    /// In whose tab it is.
    profile: ProfileId,
    bridge: Bridge,
    opening: Epoch,
    /// The core has it open, so that it can be read.
    is_open: bool,
    /// It is in front, so that all of it is read.
    is_shown: bool,
    data: Data,
    error: Option<SharedString>,
    view: View,
    loaded: Loaded,
    reading: history::Reading,
    operations: Operations,
    /// See [`Self::is_committing`].
    is_committing: bool,
    /// Whose turn it is to change the index: see [`Self::index_turn`].
    index: Arc<Mutex<()>>,
    /// The last of the commands in a turn that failed, how many did, and of
    /// how many the user knows.
    failure: Option<Failure>,
    failures: usize,
    known_failures: usize,
    refresh: Refresh<oneshot::Sender<()>>,
}

impl RepoState {
    pub(super) fn new(path: &str, profile: ProfileId, bridge: Bridge, cx: &mut Context<Self>) -> Self {
        Self {
            path: path.to_owned(),
            profile,
            bridge,
            opening: Epoch::default(),
            is_open: false,
            is_shown: false,
            data: Data::default(),
            error: None,
            view: View::load(path, |key| memory::get(key, cx)),
            loaded: Loaded::new(history::AT_ONCE),
            reading: history::Reading::default(),
            operations: Operations::default(),
            is_committing: false,
            index: Arc::default(),
            failure: None,
            failures: 0,
            known_failures: 0,
            refresh: Refresh::default(),
        }
    }

    /// As the core knows it. Every command takes it.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The name of its folder. The user may have given the tab another one:
    /// see [`super::AppModel::label`].
    pub fn name(&self) -> &str {
        repo_name(&self.path)
    }

    /// The profile that shows it, for every command that uses an account.
    pub fn profile(&self) -> &ProfileId {
        &self.profile
    }

    pub fn bridge(&self) -> &Bridge {
        &self.bridge
    }

    /// Holds as long as this tab is open, together with
    /// [`super::AppModel::ticket`] for what also depends on the profile.
    pub fn ticket(&self) -> Ticket {
        self.opening.ticket()
    }

    pub fn data(&self) -> &Data {
        &self.data
    }

    /// Why it could not be read the last time. What was read before is still
    /// there.
    pub fn error(&self) -> Option<&SharedString> {
        self.error.as_ref().or(self.reading.error.as_ref())
    }

    /// What the user looks at.
    pub fn view(&self) -> &View {
        &self.view
    }

    /// The commands that run in it.
    pub fn operations(&self) -> &Operations {
        &self.operations
    }

    /// What to say that it is doing, and what waits for that: the command whose
    /// turn it is to change the index, or else the oldest one.
    pub fn doing(&self) -> Option<(&Operation, Vec<Operation>)> {
        let mut turns = self.operations.all().filter(|operation| takes_turns(operation));
        let first = turns.next();
        first.or(self.operations.first()).map(|first| (first, turns.cloned().collect()))
    }

    /// From the press of the button to the end of the commit, with all that it
    /// asks and waits for in between. Not something the commit box knows by
    /// itself: another one can come in its place meanwhile.
    pub fn is_committing(&self) -> bool {
        self.is_committing || self.operations.is_running(&Operation::Commit)
    }

    pub fn set_committing(&mut self, on: bool, cx: &mut Context<Self>) {
        self.is_committing = on;
        cx.notify();
    }

    /// Whether something goes on in it that outlives its tab.
    pub(super) fn is_at_work(&self) -> bool {
        self.is_committing || self.operations.is_any()
    }

    /// Git locks the index while it changes it, and a second command that
    /// wants to would fail. So they take turns, in the order they ask; the turn
    /// ends when the answer is dropped. [`super::flow::Flow::run`] does this for
    /// the short ones, such as staging a file.
    pub fn index_turn(&self) -> impl Future<Output = OwnedMutexGuard<()>> + use<> {
        self.index.clone().lock_owned()
    }

    /// The same for what must not wait, because by the time it came to it the
    /// user could have gone on: it is refused while anything else has a turn or
    /// waits for one. The error is what that is.
    pub fn index_turn_now(&self) -> Result<OwnedMutexGuard<()>, Vec<Operation>> {
        let mut runs: Vec<_> = self.operations.all().filter(|other| takes_turns(other)).cloned().collect();
        if self.is_committing && !runs.contains(&Operation::Commit) {
            runs.push(Operation::Commit);
        }
        if !runs.is_empty() {
            return Err(runs);
        }
        // Whoever has a turn is in the list above, so this one is free.
        self.index.clone().try_lock_owned().map_err(|_| vec![Operation::ResolveConflict])
    }

    /// How many commands in a turn have failed as far as the user knows. Who
    /// waits for a turn keeps it from the moment the user decided, and gives
    /// it to [`Self::failed_since`].
    pub fn known_failures(&self) -> usize {
        self.known_failures
    }

    /// Why a command failed that the user counted on by then. It has failed
    /// before its turn ends.
    pub fn failed_since(&self, known: usize) -> Option<&Failure> {
        self.failure.as_ref().filter(|_| self.failures > known)
    }

    pub fn facts(&self) -> Facts<'_> {
        self.data.facts(self.view.hidden())
    }

    // ---- opening and closing ----

    pub(super) fn opened(&mut self, path: String, status: StatusReport, cx: &mut Context<Self>) {
        self.path = path;
        self.is_open = true;
        self.error = None;
        let status = kept(self.data.status.take(), status);
        self.data.status = Some(status);
        cx.notify();
    }

    pub(super) fn not_opened(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error.into());
        cx.notify();
    }

    pub(super) fn is_open(&self) -> bool {
        self.is_open
    }

    /// Something may still hold it; nothing for it counts any more.
    pub(super) fn close(&mut self) {
        self.is_open = false;
        self.opening.end();
        self.reading.stop();
        for waiting in self.refresh.stop() {
            let _ = waiting.send(());
        }
    }

    /// It is open in a tab again while something still runs in it. That goes on
    /// and others wait for it as before; the rest begins anew.
    pub(super) fn reopen(&mut self, profile: ProfileId, cx: &mut Context<Self>) {
        let new = Self::new(&self.path, profile, self.bridge.clone(), cx);
        let old = std::mem::replace(self, new);
        self.operations = old.operations;
        self.is_committing = old.is_committing;
        self.index = old.index;
        (self.failure, self.failures) = (old.failure, old.failures);
        self.known_failures = old.known_failures;
        cx.notify();
    }

    /// Answers whether it was before.
    pub(super) fn set_shown(&mut self, shown: bool) -> bool {
        std::mem::replace(&mut self.is_shown, shown)
    }

    // ---- reading ----

    /// Reads it again. The answer comes when that is done, well or not. One
    /// read runs at a time; who asks meanwhile gets the next one.
    pub fn refresh(&mut self, scope: Scope, cx: &mut Context<Self>) -> impl Future<Output = ()> + use<> {
        let (done, is_done) = oneshot::channel();
        if self.is_open {
            if let Some(scope) = self.refresh.ask(scope, done) {
                self.read(scope, cx);
            }
        }
        async { is_done.await.unwrap_or_default() }
    }

    fn read(&mut self, scope: Scope, cx: &mut Context<Self>) {
        let (core, ticket) = (self.bridge.core().clone(), self.ticket());
        let (path, old, is_shown) = (self.path.clone(), self.data.clone(), self.is_shown);
        if scope == Scope::Files {
            let files = core.run(|core| read_files(core, path, old));
            cx.spawn(async move |this, cx| {
                let files = files.await;
                let _ = this.update(cx, |this, cx| {
                    if ticket.holds() {
                        this.has_files(files, cx);
                        this.has_read(cx);
                    }
                });
            })
            .detach();
            return;
        }
        // The graph never shows a branch that the rest does not know: it waits
        // until the others are there.
        let (known, is_known) = oneshot::channel();
        let history = self.read_history(Some(is_known), cx);
        let commits = core.run({
            let (path, old) = (path.clone(), old.clone());
            |core| read_commits(core, path, old)
        });
        let state = core.run({
            let (path, old) = (path.clone(), old.clone());
            |core| read_state(core, path, old)
        });
        let lists = is_shown.then(|| core.run(|core| read_lists(core, path, old)));
        cx.spawn(async move |this, cx| {
            // Each part as soon as it is there.
            let update = |cx: &mut gpui::AsyncApp, apply: &mut dyn FnMut(&mut Self, &mut Context<Self>)| {
                let _ = this.update(cx, |this, cx| {
                    if ticket.holds() {
                        apply(this, cx);
                    }
                });
            };
            let (mut one, mut two, mut three) = (cx.clone(), cx.clone(), cx.clone());
            let commits = async {
                let mut read = Some(commits.await);
                update(&mut one, &mut |this, cx| {
                    if let Some(read) = read.take() {
                        this.has_commits(read, cx);
                    }
                });
                let _ = known.send(());
                let _ = history.await; // dropped when more commits were asked for
            };
            let state = async {
                let Ok((conflicts, rebase, cherry_pick)) = state.await else { return };
                update(&mut two, &mut |this, cx| {
                    let (conflicts, rebase, cherry_pick) =
                        (conflicts.clone(), rebase.clone(), cherry_pick.clone());
                    this.set_data(Data { conflicts, rebase, cherry_pick, ..this.data.clone() }, cx);
                });
            };
            let lists = async {
                let Some(lists) = lists else { return };
                let Ok(lists) = lists.await else { return };
                update(&mut three, &mut |this, cx| {
                    let Data { remotes, remote_branches, tags, stashes, worktrees, submodules, .. } =
                        lists.clone();
                    let now = this.data.clone();
                    this.set_data(
                        Data { remotes, remote_branches, tags, stashes, worktrees, submodules, ..now },
                        cx,
                    );
                });
            };
            futures::join!(commits, state, lists);
            update(cx, &mut |this, cx| this.has_read(cx));
        })
        .detach();
    }

    fn has_read(&mut self, cx: &mut Context<Self>) {
        cx.emit(RepoEvent::Refreshed);
        let (waiting, next) = self.refresh.done();
        for waiting in waiting {
            let _ = waiting.send(()); // perhaps nobody waits any more
        }
        if let Some(scope) = next {
            self.read(scope, cx);
        }
    }

    fn has_files(&mut self, read: Result<Files, String>, cx: &mut Context<Self>) {
        match read {
            Ok((status, conflicts)) => {
                self.view.follow_status(&status);
                self.set_error(None, cx);
                self.set_data(Data { status: Some(status), conflicts, ..self.data.clone() }, cx);
            }
            Err(error) => self.set_error(Some(error), cx),
        }
    }

    fn has_commits(&mut self, read: Result<Commits, String>, cx: &mut Context<Self>) {
        match read {
            Ok((status, branches)) => {
                self.set_error(None, cx);
                let now = self.data.clone();
                self.set_data(Data { status: Some(status), branches: Some(branches), ..now }, cx);
            }
            Err(error) => self.set_error(Some(error), cx),
        }
    }

    fn set_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        let error = error.map(SharedString::from);
        if self.error != error {
            self.error = error;
            cx.notify();
        }
    }

    /// Puts in what was read, as [`refresh`](Self::refresh) does; what is
    /// looked at follows it. For tests of a view it stands in for a repository.
    pub fn set_data(&mut self, data: Data, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.data, data);
        if self.data.is_same(&before) {
            return;
        }
        if let Some(status) = &self.data.status {
            self.view.follow_status(status);
        }
        match (&self.data.history, &self.data.graph) {
            (Some(_), _) => self.follow_history(false),
            (None, Some(graph)) => self.view.follow_graph(graph),
            (None, None) => {}
        }
        let is_new = |new: &Arc<_>| !before.branches.as_ref().is_some_and(|old| Arc::ptr_eq(old, new));
        if let Some(branches) = self.data.branches.as_ref().filter(|new| is_new(new)) {
            let save = self.view.follow_branches(branches);
            memory::set(save, cx);
        }
        cx.notify();
    }

    // ---- commits ----

    /// Older commits, when the end of a very long list comes near.
    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        if !self.is_open || !self.loaded.grow() {
            return;
        }
        drop(self.read_history(None, cx));
        cx.notify();
    }

    pub fn is_loading_more(&self) -> bool {
        self.loaded.is_growing()
    }

    /// The selected commit or one of the newest. For any other there is
    /// [`has_commit`](Self::has_commit).
    pub fn commit(&self, oid: &str) -> Option<&GraphRow> {
        let newest = self.data.graph.iter().flat_map(|graph| &graph.rows);
        self.reading.selected.iter().chain(newest).find(|row| row.oid == oid)
    }

    // ---- what is looked at ----

    /// A commit, or None for the changes in the folder.
    pub fn select(&mut self, commit: Option<String>, cx: &mut Context<Self>) {
        self.look(cx, |view| view.select(commit));
    }

    /// Shows a file of the selected commit in the middle, or the graph again.
    pub fn open_commit_file(&mut self, file: Option<String>, cx: &mut Context<Self>) {
        self.look(cx, |view| view.commit_file = file);
    }

    /// Shows a changed file in the middle, or the graph again.
    pub fn open_changed_file(&mut self, file: Option<OpenFile>, cx: &mut Context<Self>) {
        self.look(cx, |view| view.changed_file = file);
    }

    /// Whether a file covers the graph.
    pub fn has_open_file(&self) -> bool {
        if self.view.commit().is_some() {
            self.view.commit_file.is_some()
        } else {
            self.view.changed_file.is_some()
        }
    }

    fn look(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut View)) {
        let look = |view: &View| {
            (view.commit().map(str::to_owned), view.commit_file.clone(), view.changed_file.clone())
        };
        let before = look(&self.view);
        self.reading.wanted = None;
        change(&mut self.view);
        if look(&self.view) != before {
            self.follow_history(self.has_whole_history());
            cx.notify();
        }
    }

    /// Changed files in folders, or one after the other with their paths.
    pub fn set_tree(&mut self, tree: bool, cx: &mut Context<Self>) {
        if let Some(save) = self.view.set_tree(tree) {
            memory::set(save, cx);
            cx.notify();
        }
    }

    /// Leaves branches out of the graph, or shows them again.
    pub fn set_hidden(&mut self, names: &[&str], hidden: bool, cx: &mut Context<Self>) {
        if let Some(save) = self.view.set_hidden(names, hidden) {
            memory::set(save, cx);
            cx.notify();
            drop(self.refresh(Scope::All, cx));
        }
    }

    pub(super) fn renamed(&mut self, old: &str, new: &str, cx: &mut Context<Self>) {
        let save = self.view.renamed(old, new);
        memory::set(save, cx);
    }

    // ---- operations ----

    pub(super) fn start(&mut self, operation: Operation, cx: &mut Context<Self>) -> u64 {
        cx.notify();
        self.operations.start(operation)
    }

    pub(super) fn end(&mut self, number: u64, cx: &mut Context<Self>) {
        cx.notify();
        self.operations.end(number);
    }

    /// A command failed in its turn. [`Self::knows_failure`] follows when that
    /// is told.
    pub(super) fn failed(&mut self, failure: Failure) {
        self.failure = Some(failure);
        self.failures += 1;
    }

    pub(super) fn knows_failure(&mut self) {
        self.known_failures += 1;
    }
}

type Files = (Arc<StatusReport>, Arc<Vec<ConflictFile>>);
type Commits = (Arc<StatusReport>, Arc<Vec<BranchInfo>>);
type State = (Arc<Vec<ConflictFile>>, Option<Arc<RebaseStatus>>, Option<Arc<CherryPickStatus>>);

async fn read_files(core: Core, path: String, old: Data) -> Result<Files, String> {
    let read = tokio::try_join!(core.repo_status(path.clone()), core.repo_conflicts(path));
    read.map(|(status, conflicts)| (kept(old.status, status), kept(Some(old.conflicts), conflicts)))
}

async fn read_commits(core: Core, path: String, old: Data) -> Result<Commits, String> {
    let read = tokio::try_join!(core.repo_status(path.clone()), core.list_branches(path));
    read.map(|(status, branches)| (kept(old.status, status), kept(old.branches, branches)))
}

/// What cannot be read counts as not there.
async fn read_state(core: Core, path: String, old: Data) -> Result<State, String> {
    let (conflicts, rebase, cherry_pick) = tokio::join!(
        core.repo_conflicts(path.clone()),
        core.repo_rebase_status(path.clone()),
        core.repo_cherry_pick_status(path),
    );
    Ok((
        kept(Some(old.conflicts), conflicts.unwrap_or_default()),
        rebase.ok().map(|new| kept(old.rebase, new)),
        cherry_pick.ok().map(|new| kept(old.cherry_pick, new)),
    ))
}

async fn read_lists(core: Core, path: String, old: Data) -> Result<Data, String> {
    let (remotes, remote_branches, tags, stashes, worktrees, submodules) = tokio::join!(
        core.list_remotes(path.clone()),
        core.list_remote_branches(path.clone()),
        core.repo_tags(path.clone()),
        core.repo_stash_list(path.clone()),
        core.repo_worktree_list(path.clone()),
        core.repo_submodules(path),
    );
    Ok(Data {
        remotes: Some(kept(old.remotes, remotes.unwrap_or_default())),
        remote_branches: Some(kept(old.remote_branches, remote_branches.unwrap_or_default())),
        tags: Some(kept(old.tags, tags.unwrap_or_default())),
        stashes: Some(kept(old.stashes, stashes.unwrap_or_default())),
        worktrees: Some(kept(old.worktrees, worktrees.unwrap_or_default())),
        submodules: Some(kept(old.submodules, submodules.unwrap_or_default())),
        ..Data::default()
    })
}
