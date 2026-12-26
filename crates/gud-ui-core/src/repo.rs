//! One open repository: when to read it again, what runs in it, and what the
//! user looks at.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use gud_git::ops::SolvedFile;
use gud_git::{BranchInfo, GraphFeed, RemoteBranchInfo, RemoteInfo, StashEntry, StatusReport};
use gud_i18n::Texts;
use serde_json::Value;

use crate::changes::{locate, OpenFile, Side};
use crate::links::split_remote_ref;
use crate::{t, Label, Save};

/// The commit that is checked out. Before the first one, git says `(initial)`.
pub fn head(status: &StatusReport) -> Option<&str> {
    status.head_oid.as_deref().filter(|oid| !oid.starts_with('('))
}

// ---- refreshing ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    /// Only the folder and the index: far quicker to read.
    Files,
    All,
}

/// After so long a change of files is a reason to read everything again: not
/// all that is shown has a file that is watched, such as the folder of another
/// worktree.
pub const FULL_AGAIN: Duration = Duration::from_secs(5 * 60);

/// What somebody wants to have read, and by when it had changed. A refresh that
/// began later has seen it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wanted {
    pub scope: Scope,
    pub changed: Instant,
}

impl Wanted {
    /// Whatever there is now.
    pub fn now(scope: Scope) -> Self {
        Self { scope, changed: Instant::now() }
    }
}

/// When the last refresh began that could read everything it was for.
#[derive(Debug, Default)]
struct Read {
    files: Option<Instant>,
    all: Option<Instant>,
}

impl Read {
    fn has(&self, wanted: Wanted) -> bool {
        let began = if wanted.scope == Scope::All { self.all } else { self.files };
        began.is_some_and(|began| began > wanted.changed)
    }
}

/// One refresh of a repository at a time. Requests that come in meanwhile
/// share a single one after it, unless it has seen all they are about. `W` is
/// whatever wakes up who asked.
#[derive(Debug)]
pub struct Refresh<W> {
    /// What it reads, when it began, and who waits for it. None when none runs.
    running: Option<(Scope, Instant, Vec<W>)>,
    again: Option<Wanted>,
    waiting: Vec<W>,
    read: Read,
    /// When the last one for everything began, whether it could read it or not.
    tried: Option<Instant>,
    /// How many of those in a row have missed something.
    misses: u32,
}

impl<W> Default for Refresh<W> {
    fn default() -> Self {
        Refresh {
            running: None,
            again: None,
            waiting: Vec::new(),
            read: Read::default(),
            tried: None,
            misses: 0,
        }
    }
}

impl<W> Refresh<W> {
    /// What to read now. None when a refresh is running, and when the last one
    /// has seen it already: then `waiter` is dropped.
    pub fn ask(&mut self, wanted: Wanted, waiter: W) -> Option<Scope> {
        if self.running.is_none() {
            if self.read.has(wanted) {
                return None;
            }
            self.running = Some((wanted.scope, Instant::now(), vec![waiter]));
            return Some(wanted.scope);
        }
        self.again = Some(self.again.map_or(wanted, |other| Wanted {
            scope: other.scope.max(wanted.scope),
            changed: other.changed.max(wanted.changed),
        }));
        self.waiting.push(waiter);
        None
    }

    /// Whether it is time to read everything, as said at [`FULL_AGAIN`]; also when
    /// something is missing since the last time, but only once: what is missing
    /// twice may never be there.
    pub fn is_due(&self, now: Instant) -> bool {
        let is_old = |tried| now.saturating_duration_since(tried) > FULL_AGAIN;
        !self.is_reading_all() && (self.misses == 1 || self.tried.is_none_or(is_old))
    }

    fn is_reading_all(&self) -> bool {
        self.running.as_ref().is_some_and(|(scope, ..)| *scope == Scope::All)
    }

    /// The refresh is over; `well` when nothing is missing because it could not
    /// be read. Who to wake up, and what to read next.
    #[must_use]
    pub fn done(&mut self, well: bool) -> (Vec<W>, Option<Scope>) {
        let Some((scope, began, mut finished)) = self.running.take() else { return (Vec::new(), None) };
        let read = well.then_some(began);
        self.read.files = read;
        if scope == Scope::All {
            self.read.all = read;
            self.tried = Some(began);
            self.misses = if well { 0 } else { self.misses.saturating_add(1) };
        }
        let again = self.again.take();
        if again.is_some_and(|wanted| self.read.has(wanted)) {
            finished.append(&mut self.waiting);
            return (finished, None);
        }
        if let Some(Wanted { scope, .. }) = again {
            self.running = Some((scope, Instant::now(), std::mem::take(&mut self.waiting)));
        }
        (finished, again.map(|wanted| wanted.scope))
    }

    /// Something of what was read turned out not to be there: whoever asks gets
    /// a refresh.
    pub fn forget(&mut self) {
        self.read = Read::default();
        // One that still runs will say so itself.
        if !self.is_reading_all() {
            self.misses = self.misses.max(1);
        }
    }

    /// The repository is closed: wakes up everybody.
    #[must_use]
    pub fn stop(&mut self) -> Vec<W> {
        let mut all = self.running.take().map_or(Vec::new(), |(.., waiting)| waiting);
        all.append(&mut self.waiting);
        *self = Self::default();
        all
    }
}

// ---- operations ----

/// What the user can do to a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    Fetch,
    Pull,
    Push,
    PushTags,
    AddRemote,
    /// With its name.
    EditRemote(String),
    RemoveRemote,
    SetUpstream,
    Checkout,
    CreateBranch,
    RenameBranch,
    DeleteBranch,
    DeleteRemoteBranch,
    DeleteBothBranches,
    Merge,
    Rebase,
    InteractiveRebase,
    CherryPick,
    Continue,
    Skip,
    Abort,
    Revert,
    Reset,
    Stage,
    Unstage,
    StageHunk,
    UnstageHunk,
    Discard,
    Commit,
    EditMessage,
    RecomposeMessage,
    ResolveConflict,
    ApplyPatch,
    Stash,
    StashPop,
    StashApply,
    StashDrop,
    CreateTag,
    DeleteTag,
    AddWorktree,
    PruneWorktrees,
    RemoveWorktree,
    UpdateSubmodules,
}

/// What these are called, each name once.
pub fn titles<'a>(operations: impl IntoIterator<Item = &'a Operation>, texts: &Texts) -> String {
    let mut titles: Vec<String> = Vec::new();
    for operation in operations {
        let title = operation.title().text(texts);
        if !titles.contains(&title) {
            titles.push(title);
        }
    }
    titles.join(", ")
}

impl Operation {
    pub fn title(&self) -> Label {
        match self {
            Operation::Fetch => t("repoHeader.fetch"),
            Operation::Pull => t("repoHeader.pull"),
            Operation::Push => t("repoHeader.push"),
            Operation::PushTags => t("tabs.tags.pushAll"),
            Operation::AddRemote => t("modal.addRemote"),
            Operation::EditRemote(name) => t("modal.editRemote").with("name", name),
            Operation::RemoveRemote => t("modal.removeRemote"),
            Operation::SetUpstream => t("menu.setUpstream"),
            Operation::Checkout => t("menu.checkout"),
            Operation::CreateBranch => t("modal.createBranch"),
            Operation::RenameBranch => t("modal.renameBranch"),
            Operation::DeleteBranch => t("modal.deleteBranch"),
            Operation::DeleteRemoteBranch => t("modal.deleteRemoteBranch"),
            Operation::DeleteBothBranches => t("modal.deleteBothBranches"),
            Operation::Merge => t("menu.merge"),
            Operation::Rebase => t("menu.rebase"),
            Operation::InteractiveRebase => t("tabs.branches.rebase"),
            Operation::CherryPick => t("tabs.commits.cherryPick"),
            Operation::Continue => t("common.continue"),
            Operation::Skip => t("merge.stopped.skip"),
            Operation::Abort => t("common.abort"),
            Operation::Revert => t("menu.revertCommit"),
            Operation::Reset => t("menu.reset"),
            Operation::Stage => t("tabs.changes.stage"),
            Operation::Unstage => t("tabs.changes.unstage"),
            Operation::StageHunk => t("tabs.changes.stageHunk"),
            Operation::UnstageHunk => t("tabs.changes.unstageHunk"),
            Operation::Discard => t("modal.discard"),
            Operation::Commit => t("tabs.changes.commit"),
            Operation::EditMessage => t("modal.editCommitMessage"),
            Operation::RecomposeMessage => t("modal.recomposeCommit"),
            Operation::ResolveConflict => t("tabs.changes.conflicts"),
            Operation::ApplyPatch => t("menu.applyPatch"),
            Operation::Stash => t("tabs.changes.stash"),
            Operation::StashPop => t("tabs.changes.stashPop"),
            Operation::StashApply => t("tabs.changes.stashApply"),
            Operation::StashDrop => t("modal.dropStash"),
            Operation::CreateTag => t("modal.createTag"),
            Operation::DeleteTag => t("tabs.tags.deleteTitle"),
            Operation::AddWorktree => t("modal.addWorktree"),
            Operation::PruneWorktrees => t("tabs.worktrees.prune"),
            Operation::RemoveWorktree => t("menu.removeWorktree"),
            Operation::UpdateSubmodules => t("tabs.submodules.updateAll"),
        }
    }

    /// What to read again afterwards.
    pub fn changes(&self) -> Scope {
        match self {
            Operation::Stage
            | Operation::Unstage
            | Operation::StageHunk
            | Operation::UnstageHunk
            | Operation::Discard => Scope::Files,
            _ => Scope::All,
        }
    }

    /// What to say instead of git's own words when it stops on conflicts.
    fn stopped_on_conflicts(&self) -> Option<Label> {
        match self {
            // Git keeps the stash then.
            Operation::StashPop => Some(t("toasts.stashConflicts")),
            Operation::StashApply
            | Operation::Merge
            | Operation::Rebase
            | Operation::InteractiveRebase
            | Operation::CherryPick
            | Operation::Continue
            | Operation::Skip
            | Operation::Revert => Some(t("toasts.stoppedOnConflicts")),
            _ => None,
        }
    }
}

/// The operations running in a repository.
#[derive(Debug, Default)]
pub struct Operations {
    running: Vec<(u64, Operation)>,
    last: u64,
}

impl Operations {
    /// Give the number to [`Self::end`].
    pub fn start(&mut self, operation: Operation) -> u64 {
        self.last += 1;
        self.running.push((self.last, operation));
        self.last
    }

    pub fn end(&mut self, number: u64) {
        self.running.retain(|(running, _)| *running != number);
    }

    pub fn is_running(&self, operation: &Operation) -> bool {
        self.running.iter().any(|(_, running)| running == operation)
    }

    pub fn is_any(&self) -> bool {
        !self.running.is_empty()
    }

    /// The oldest first.
    pub fn all(&self) -> impl Iterator<Item = &Operation> {
        self.running.iter().map(|(_, operation)| operation)
    }

    /// The oldest of them, to say what is going on.
    pub fn first(&self) -> Option<&Operation> {
        self.running.first().map(|(_, operation)| operation)
    }
}

/// How an operation ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub failure: Option<Failure>,
    /// It stopped because files are in conflict: say this and not the failure.
    pub conflict: Option<Label>,
    /// For the output panel.
    pub log: Option<String>,
}

/// `result` is what git returned and said on both of its channels, or the
/// error of the core. `conflicts` is how many files are in conflict after the
/// repository was read again.
pub fn judge(
    operation: &Operation,
    result: Result<(Option<i32>, &str, &str), &str>,
    conflicts: usize,
    texts: &Texts,
) -> Outcome {
    let (output, failed) = match result {
        Ok((code, stdout, stderr)) => {
            let said: Vec<&str> =
                [stdout, stderr].into_iter().map(str::trim).filter(|text| !text.is_empty()).collect();
            (said.join("\n"), code != Some(0))
        }
        Err(error) => (Failure::new(error).text, true),
    };
    let title = || operation.title().text(texts);
    let failure = failed.then(|| if output.is_empty() { title() } else { output.clone() });
    Outcome {
        conflict: operation.stopped_on_conflicts().filter(|_| failed && conflicts > 0),
        log: (failed || !output.is_empty()).then_some(output),
        failure: failure.map(|text| Failure { text }),
    }
}

// ---- failures ----

/// What git said when something did not work. The git that comes with GitGud
/// only speaks English.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub text: String,
}

impl Failure {
    pub fn new(text: &str) -> Self {
        Failure { text: text.to_owned() }
    }

    /// The line that says what went wrong.
    pub fn reason(&self) -> &str {
        let lines =
            || self.text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("hint:"));
        let tells = |line: &&str| {
            let line = line.to_ascii_lowercase();
            ["error", "fatal", "conflict", "! ["].iter().any(|start| line.starts_with(start))
        };
        lines().find(tells).or_else(|| lines().next()).unwrap_or(&self.text)
    }

    fn says(&self, words: &[&str]) -> bool {
        let text = self.text.to_ascii_lowercase();
        words.iter().any(|words| text.contains(words))
    }

    /// Both sides have commits of their own.
    pub fn is_diverged(&self) -> bool {
        self.says(&["not possible to fast-forward", "diverg"])
    }

    /// The remote has commits that are not here: say `toasts.pushRejected`.
    pub fn is_rejected(&self) -> bool {
        self.says(&["fetch first", "non-fast-forward"])
    }

    /// Local changes would be lost: offer to stash them.
    pub fn is_in_the_way(&self) -> bool {
        self.says(&["would be overwritten"])
    }

    /// Deleting the branch would lose commits: ask again.
    pub fn is_not_merged(&self) -> bool {
        self.says(&["not fully merged"])
    }

    /// The worktree has work that is not committed: ask again.
    pub fn is_dirty(&self) -> bool {
        self.says(&["contains modified or untracked files"])
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfterPull {
    /// Ask whether to merge or to rebase onto this.
    Combine(String),
    Say(String),
}

/// What to do about a pull that did not work.
pub fn after_pull(failure: &Failure, upstream: Option<&str>) -> AfterPull {
    match upstream {
        Some(upstream) if failure.is_diverged() => AfterPull::Combine(upstream.to_owned()),
        _ => AfterPull::Say(failure.reason().to_owned()),
    }
}

// ---- what is on the screen ----

/// Both are followed by the path of the repository.
const HIDDEN_KEY: &str = "gg.hiddenBranches.";
const VIEW_KEY: &str = "gg.rpView.";

/// What the user looks at in a repository.
#[derive(Debug, Clone)]
pub struct View {
    path: String,
    /// None for the changes in the folder.
    commit: Option<String>,
    /// The file of the selected commit in the middle.
    pub commit_file: Option<String>,
    /// The changed file in the middle.
    pub changed_file: Option<OpenFile>,
    /// Local branches left out of the graph.
    hidden: Vec<String>,
    /// Whether changed files are shown in folders.
    tree: bool,
}

impl View {
    /// `saved` answers what is remembered under a key.
    pub fn load(path: &str, saved: impl Fn(&str) -> Option<Value>) -> Self {
        let hidden = saved(&format!("{HIDDEN_KEY}{path}"));
        let names = hidden.as_ref().and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
        let tree = saved(&format!("{VIEW_KEY}{path}"));
        View {
            path: path.to_owned(),
            commit: None,
            commit_file: None,
            changed_file: None,
            hidden: names.map(str::to_owned).collect(),
            tree: tree.as_ref().and_then(Value::as_str) == Some("tree"),
        }
    }

    pub fn commit(&self) -> Option<&str> {
        self.commit.as_deref()
    }

    /// A commit, or None for the changes in the folder.
    pub fn select(&mut self, commit: Option<String>) {
        (self.commit, self.commit_file, self.changed_file) = (commit, None, None);
    }

    /// The graph on the screen was replaced by this one. Selects the changes
    /// when the commit is not in it any more. Not for a graph that came too
    /// late to be shown.
    pub fn follow_graph(&mut self, graph: &GraphFeed) {
        let is_there = |oid: &String| graph.rows.iter().any(|row| row.oid == *oid);
        if !self.commit.as_ref().is_none_or(is_there) {
            self.select(None);
        }
    }

    /// `solved` can be looked at too when nothing is left of their changes.
    pub fn follow_status(&mut self, status: &StatusReport, solved: &[SolvedFile]) {
        self.changed_file = self.changed_file.take().and_then(|file| {
            let is_solved = file.side == Side::Staged && solved.iter().any(|solved| solved.path == file.path);
            if is_solved {
                Some(file)
            } else {
                locate(status, &file)
            }
        });
    }

    pub fn is_tree(&self) -> bool {
        self.tree
    }

    pub fn set_tree(&mut self, tree: bool) -> Option<Save> {
        let changed = std::mem::replace(&mut self.tree, tree) != tree;
        let value = if tree { "tree" } else { "path" };
        changed.then(|| Save { key: format!("{VIEW_KEY}{}", self.path), value: value.into() })
    }

    pub fn hidden(&self) -> &[String] {
        &self.hidden
    }

    fn change_hidden(&mut self, hidden: Vec<String>) -> Option<Save> {
        if hidden == self.hidden {
            return None;
        }
        self.hidden = hidden;
        Some(Save { key: format!("{HIDDEN_KEY}{}", self.path), value: self.hidden.clone().into() })
    }

    /// Hides branches or shows them again. When something changed, the graph
    /// has to be read again.
    pub fn set_hidden(&mut self, names: &[&str], hide: bool) -> Option<Save> {
        let mut hidden = self.hidden.clone();
        if hide {
            let mut known: HashSet<&str> = self.hidden.iter().map(String::as_str).collect();
            hidden.extend(names.iter().filter(|name| known.insert(name)).map(|name| name.to_string()));
        } else {
            let names: HashSet<&str> = names.iter().copied().collect();
            hidden.retain(|name| !names.contains(name.as_str()));
        }
        self.change_hidden(hidden)
    }

    /// A hidden branch stays hidden under its new name.
    pub fn renamed(&mut self, old: &str, new: &str) -> Option<Save> {
        let name = |name: &String| if name == old { new.to_owned() } else { name.clone() };
        self.change_hidden(self.hidden.iter().map(name).collect())
    }

    /// Forgets branches that are gone, so that a new one with the same name is
    /// not hidden from the start. After a rename, call [`Self::renamed`] first.
    pub fn follow_branches(&mut self, branches: &[BranchInfo]) -> Option<Save> {
        if self.hidden.is_empty() {
            return None;
        }
        let names: HashSet<&String> = branches.iter().map(|branch| &branch.name).collect();
        self.change_hidden(self.hidden.iter().filter(|name| names.contains(name)).cloned().collect())
    }
}

/// How many of the newest commits the graph has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    size: u32,
    /// The size to go back to when loading more does not work.
    before: Option<u32>,
    more: bool,
}

impl Default for Window {
    fn default() -> Self {
        Window::new(500)
    }
}

impl Window {
    /// Starts with this many.
    pub fn new(size: u32) -> Self {
        Window { size, before: None, more: false }
    }

    /// For every request of the graph, also while more is being loaded.
    pub fn size(&self) -> u32 {
        self.size
    }

    /// Whether older commits are on their way.
    pub fn is_growing(&self) -> bool {
        self.before.is_some()
    }

    /// The end of the list came near. True when the graph is to be requested.
    pub fn grow(&mut self) -> bool {
        let grow = self.more && self.before.is_none();
        if grow {
            self.before = Some(self.size);
            self.size = self.size.saturating_mul(2);
        }
        grow
    }

    /// The newest request for the graph was answered with this many commits.
    pub fn loaded(&mut self, rows: usize) {
        self.more = rows >= self.size as usize;
        self.before = None;
    }

    /// The newest request for the graph did not work.
    pub fn failed(&mut self) {
        self.size = self.before.take().unwrap_or(self.size);
    }
}

// ---- pushing ----

/// The remote for something that belongs to none: `origin`, or the first one.
pub fn main_remote(remotes: &[RemoteInfo]) -> Option<&RemoteInfo> {
    remotes.iter().find(|remote| remote.name == "origin").or_else(|| remotes.first())
}

/// The arguments of `Core::push`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Push {
    pub remote: Option<String>,
    /// A branch or a whole refspec. None for the current branch.
    pub branch: Option<String>,
    pub set_upstream: bool,
}

impl Push {
    /// The first push of a branch: creates it on the remote and follows it.
    fn publish(name: &str, remotes: &[RemoteInfo]) -> Result<Self, Label> {
        let remote = main_remote(remotes).ok_or_else(|| t("toasts.noRemote"))?;
        Ok(Push { remote: Some(remote.name.clone()), branch: Some(name.to_owned()), set_upstream: true })
    }

    /// The branch that is checked out. The error is for the user.
    pub fn current(branches: &[BranchInfo], remotes: &[RemoteInfo]) -> Result<Self, Label> {
        match branches.iter().find(|branch| branch.is_current) {
            Some(BranchInfo { name, upstream: None, .. }) => Push::publish(name, remotes),
            _ => Ok(Push { remote: None, branch: None, set_upstream: false }),
        }
    }

    /// Any branch, to the one it follows.
    pub fn branch(branch: &BranchInfo, remotes: &[RemoteInfo]) -> Result<Self, Label> {
        let upstream = branch.upstream.as_deref().map(|name| split_remote_ref(name, remotes));
        let Some((Some(remote), target)) = upstream else { return Push::publish(&branch.name, remotes) };
        let refspec = format!("{}:refs/heads/{target}", branch.name);
        Ok(Push { remote: Some(remote.to_owned()), branch: Some(refspec), set_upstream: false })
    }

    pub fn tag(name: &str, remotes: &[RemoteInfo]) -> Result<Self, Label> {
        Ok(Push {
            branch: Some(format!("refs/tags/{name}")),
            set_upstream: false,
            ..Push::publish(name, remotes)?
        })
    }
}

/// What to do before a pull request for a branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    /// None when the remote has all of it.
    pub push: Option<Push>,
    /// Where the pull request goes to.
    pub remote: String,
}

impl Review {
    /// A branch that was started from `origin/main` often follows that one.
    /// Pushing there would skip the review, so it gets a place of its own.
    pub fn of(
        branch: &BranchInfo,
        remotes: &[RemoteInfo],
        remote_branches: &[RemoteBranchInfo],
    ) -> Result<Self, Label> {
        let upstream = branch.upstream.as_deref().map(|name| split_remote_ref(name, remotes));
        let Some((Some(own), _)) = upstream.filter(|(_, target)| *target == branch.name) else {
            let push = Push::publish(&branch.name, remotes)?;
            let remote = push.remote.clone().unwrap_or_default();
            return Ok(Review { push: Some(push), remote });
        };
        let is_there = remote_branches.iter().any(|other| other.remote == own && other.name == branch.name);
        let push = (!is_there || branch.ahead > 0).then(|| Push::branch(branch, remotes)).transpose()?;
        Ok(Review { push, remote: own.to_owned() })
    }
}

// ---- checking out a remote branch ----

/// The next step on the way to a remote branch. Checking out the remote one
/// itself would leave no branch at all, so it goes to the local one of that
/// name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteCheckout {
    Create {
        name: String,
        start: String,
    },
    Switch(String),
    /// Fast-forward the current branch to this; the last step. If git has
    /// nothing to do and the branch is still elsewhere, it was ahead.
    Forward(String),
    Done,
}

impl RemoteCheckout {
    /// Ask again after each step that worked, with the repository as it is
    /// then. A step that did not work is the last one.
    pub fn next(target: &RemoteBranchInfo, branches: &[BranchInfo], status: &StatusReport) -> Self {
        let full = || format!("{}/{}", target.remote, target.name);
        if !branches.iter().any(|branch| branch.name == target.name) {
            RemoteCheckout::Create { name: target.name.clone(), start: full() }
        } else if status.branch.as_ref() != Some(&target.name) {
            RemoteCheckout::Switch(target.name.clone())
        } else if head(status) != Some(target.oid.as_str()) {
            RemoteCheckout::Forward(full())
        } else {
            RemoteCheckout::Done
        }
    }
}

/// The stash the user meant, in the list as it is now. Its number is only right
/// until another stash is made or deleted, so read the list again before
/// anything is done with one.
pub fn find_stash<'a>(stashes: &'a [StashEntry], oid: &str) -> Option<&'a StashEntry> {
    stashes.iter().find(|stash| stash.oid == oid)
}
