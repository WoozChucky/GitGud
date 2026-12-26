//! What the context menus offer, as data. `tests/it/menus.rs` compares them
//! with those of the web interface, for the situations in
//! `app/ui/app/menu-cases.json`.

use std::collections::HashSet;

use gud_git::{
    BranchInfo, GraphRow, RemoteBranchInfo, RemoteInfo, StashEntry, SubmoduleInfo, SubmoduleState, TagInfo,
    WorktreeInfo,
};

use crate::changes::{to_discard, to_stage, to_unstage, Change, Discard, Kind, Side};
use crate::links::{branch_url, commit_url, split_remote_ref};
use crate::repo::{main_remote, Failure};
use crate::{t, Label, Question};

/// What is known about the repository. A list that is not loaded yet is empty.
#[derive(Debug, Clone, Copy, Default)]
pub struct Facts<'a> {
    /// The branch that is checked out.
    pub current: Option<&'a str>,
    pub branches: &'a [BranchInfo],
    pub remotes: &'a [RemoteInfo],
    pub remote_branches: &'a [RemoteBranchInfo],
    pub worktrees: &'a [WorktreeInfo],
    /// Local branches left out of the graph.
    pub hidden: &'a [String],
}

impl<'a> Facts<'a> {
    fn remote(&self, name: Option<&str>) -> Option<&'a RemoteInfo> {
        let named = self.remotes.iter().find(|remote| Some(remote.name.as_str()) == name);
        named.or_else(|| main_remote(self.remotes))
    }
}

/// Where a new branch, tag or worktree starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    pub revision: String,
    /// For `modal.startingAt`.
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
}

/// What an entry does. The names are enough to do it, also when the lists have
/// changed since the menu was opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Only tells something.
    None,
    /// Opens another menu beside this one.
    Menu(Vec<Entry>),
    Copy(String),
    /// None when there is no page GitGud knows about: say `toasts.noWebPage`.
    CopyLink(Option<String>),
    /// The whole message of a commit.
    CopyMessage(String),

    Fetch(String),
    EditRemote {
        name: String,
        url: String,
    },
    RemoveRemote(String),

    Checkout(String),
    /// See `repo::RemoteCheckout`.
    CheckoutRemote {
        remote: String,
        name: String,
    },
    Pull,
    /// See `repo::Push::branch`.
    PushBranch(String),
    /// See `repo::Review`.
    PushForReview(String),
    PullRequest {
        remote: String,
        branch: String,
    },
    SetUpstream {
        branch: String,
        upstream: String,
    },
    /// `name` for the message that it is done.
    Merge {
        revision: String,
        name: String,
        ff_only: bool,
    },
    Rebase(String),
    InteractiveRebase(String),
    /// Merges `source` into another branch, which has to be checked out first.
    /// Without that, nothing is merged.
    CheckoutAndMerge {
        branch: String,
        source: String,
        ff_only: bool,
    },
    /// Pushes the current branch under the name of another one.
    PushTo {
        remote: String,
        branch: String,
    },
    SetHidden {
        branches: Vec<String>,
        hidden: bool,
    },
    RenameBranch(String),
    DeleteBranch(String),
    /// Ask with [`delete_remote_branch`] first. With `local`, that branch goes
    /// too, but only after the remote one: when the remote refuses, nothing
    /// is deleted.
    DeleteRemoteBranch {
        remote: String,
        name: String,
        local: Option<String>,
    },

    CreateBranch(Start),
    CreateTag(Start),
    AddWorktree(Start),

    CherryPick(String),
    /// With the first parent as the main line for a merge.
    Revert {
        oid: String,
        is_merge: bool,
    },
    Reset {
        oid: String,
        mode: ResetMode,
    },
    /// Only for the commit that is checked out.
    EditMessage(String),
    /// The same with a message from the AI.
    RecomposeMessage(String),
    /// `target` as `Core::ai_explain_changes` takes it.
    Explain {
        target: String,
        subject: String,
    },

    PushTag(String),
    DeleteTag(String),

    /// The commit of the stash; see `repo::find_stash`.
    StashPop(String),
    StashApply(String),
    StashDrop {
        oid: String,
        subject: String,
    },

    /// Opens it as `openRepo` does, which reloads the recent list.
    OpenWorktree(String),
    PruneWorktrees,
    RemoveWorktree(String),
    /// Ask with [`Action::question`] whether to download it first.
    OpenSubmodule {
        path: String,
        download: bool,
    },
    /// To what the repository asks for, or with `newest` to what is newest on
    /// its remote.
    UpdateSubmodule {
        path: String,
        newest: bool,
    },

    Stage(Vec<String>),
    Unstage(Vec<String>),
    Discard(Discard),
    OpenInEditor(String),
    OpenInDiffTool {
        path: String,
        staged: bool,
    },
}

impl Action {
    /// What to ask before. [`Action::DeleteRemoteBranch`] needs to know more:
    /// see [`delete_remote_branch`].
    pub fn question(&self) -> Option<Question> {
        Some(match self {
            Action::RemoveRemote(name) => {
                Question::new(t("modal.removeRemote"), t("modal.removeRemoteHint").with("name", name))
                    .danger(t("modal.remove"))
            }
            Action::DeleteBranch(name) => {
                Question::new(t("modal.deleteBranch"), t("toasts.confirmDeleteBranch").with("name", name))
                    .danger(t("common.delete"))
            }
            Action::Revert { is_merge: true, .. } => {
                Question::new(t("menu.revertCommit"), t("modal.revertMerge"))
            }
            Action::Reset { mode: ResetMode::Hard, .. } => {
                Question::new(t("menu.resetHard"), t("modal.resetHard")).danger(t("menu.reset"))
            }
            Action::DeleteTag(name) => {
                Question::new(t("tabs.tags.deleteTitle"), t("modal.deleteTagHint").with("name", name))
                    .danger(t("common.delete"))
            }
            Action::StashDrop { subject, .. } => {
                Question::new(t("modal.dropStash"), t("modal.dropStashHint").with("subject", subject))
                    .danger(t("tabs.changes.stashDrop"))
            }
            Action::RemoveWorktree(dir) => {
                Question::new(t("menu.removeWorktree"), t("modal.removeWorktreeHint").with("dir", dir))
                    .danger(t("common.remove"))
            }
            Action::OpenSubmodule { path, download: true } => Question::new(
                t("tabs.submodules.downloadTitle"),
                t("tabs.submodules.downloadHint").with("name", path),
            )
            .yes(t("tabs.submodules.download")),
            Action::Discard(Discard { tracked, untracked, .. }) => {
                let message = match (tracked.as_slice(), untracked.as_slice()) {
                    ([file], []) | ([], [file]) => t("modal.discardFileHint").with("file", file),
                    _ => t("modal.discardAllHint").with("n", tracked.len() + untracked.len()),
                };
                Question::new(t("modal.discard"), message).danger(t("modal.discardConfirm"))
            }
            _ => return None,
        })
    }

    /// What to ask when git refused. After a yes, do it by force; for a
    /// checkout, stash the changes and try again. None when the failure is one
    /// to tell about.
    pub fn question_after(&self, failure: &Failure) -> Option<Question> {
        Some(match self {
            Action::Checkout(target) if failure.is_in_the_way() => Question::new(
                t("modal.checkoutBlocked"),
                t("modal.checkoutBlockedHint").with("target", target),
            )
            .yes(t("modal.stashAndCheckout")),
            // Unless the user has switched this one off.
            Action::DeleteBranch(name) if failure.is_not_merged() => {
                Question::new(t("modal.deleteBranchForce"), t("toasts.confirmForceDelete").with("name", name))
                    .danger(t("common.delete"))
            }
            Action::RemoveWorktree(dir) if failure.is_dirty() => {
                Question::new(t("menu.removeWorktree"), t("modal.removeWorktreeDirty").with("dir", dir))
                    .danger(t("modal.discardAndRemove"))
            }
            _ => return None,
        })
    }
}

/// What to ask before a branch is deleted on a remote. `lost` is the answer of
/// `Core::commits_only_on`; when that does not answer, delete nothing. The
/// second text is a warning to show below the first one.
pub fn delete_remote_branch(
    remote: &str,
    name: &str,
    local: Option<&str>,
    lost: u64,
) -> (Question, Option<Label>) {
    let remote = format!("{remote}/{name}");
    let (title, message) = match local {
        None => (t("modal.deleteRemoteBranch"), t("modal.deleteRemoteBranchHint").with("name", remote)),
        Some(local) => (
            t("modal.deleteBothBranches"),
            t("modal.deleteBothBranchesHint").with("local", local).with("remote", remote),
        ),
    };
    let warning = match lost {
        0 => None,
        1 => Some(t("modal.commitLost")),
        _ => Some(t("modal.commitsLost").with("count", lost)),
    };
    (Question::new(title, message).danger(t("common.delete")), warning)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub label: Label,
    pub action: Action,
    pub enabled: bool,
    /// Something is lost: shown in red.
    pub danger: bool,
    /// A line above it. Never on the first one.
    pub separator: bool,
}

impl Entry {
    fn new(label: Label, action: Action) -> Self {
        Entry { label, action, enabled: true, danger: false, separator: false }
    }

    fn only_if(self, enabled: bool) -> Self {
        Entry { enabled, ..self }
    }

    fn red(self) -> Self {
        Entry { danger: true, ..self }
    }

    fn below_line(self) -> Self {
        Entry { separator: true, ..self }
    }
}

/// The entries that are there, without a line above the first.
fn menu(entries: impl IntoIterator<Item = Option<Entry>>) -> Vec<Entry> {
    let mut entries: Vec<Entry> = entries.into_iter().flatten().collect();
    if let Some(first) = entries.first_mut() {
        first.separator = false;
    }
    entries
}

fn short(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

fn full_name(branch: &RemoteBranchInfo) -> String {
    format!("{}/{}", branch.remote, branch.name)
}

pub fn remote(remote: &RemoteInfo) -> Vec<Entry> {
    let RemoteInfo { name, url } = remote.clone();
    menu([
        Some(Entry::new(t("sidebar.fetchRemote").with("name", &name), Action::Fetch(name.clone()))),
        Some(
            Entry::new(t("menu.editRemote"), Action::EditRemote { name: name.clone(), url: url.clone() })
                .below_line(),
        ),
        Some(Entry::new(t("menu.copyUrl"), Action::Copy(url))),
        Some(Entry::new(t("menu.removeRemote"), Action::RemoveRemote(name)).red().below_line()),
    ])
}

/// Merge and rebase of `name` with the current branch.
fn combine(name: &str, current: Option<&str>) -> Vec<Option<Entry>> {
    let Some(current) = current else { return Vec::new() };
    let merge = Action::Merge { revision: name.into(), name: name.into(), ff_only: false };
    let rebase = |label: Label| label.with("branch", current).with("target", name);
    vec![
        Some(
            Entry::new(t("menu.mergeIntoX").with("source", name).with("target", current), merge).below_line(),
        ),
        Some(Entry::new(rebase(t("menu.rebaseOntoX")), Action::Rebase(name.into()))),
        Some(Entry::new(rebase(t("menu.interactiveRebaseOntoX")), Action::InteractiveRebase(name.into()))),
    ]
}

/// Where a branch exists both here and on a remote, asks which to delete. They
/// belong together by name, not by what one follows: a new branch often follows
/// the main branch it started from.
fn delete(facts: &Facts, name: &str, remote: Option<&RemoteBranchInfo>) -> Entry {
    let local = facts.branches.iter().find(|branch| branch.name == name);
    // Git keeps a branch that is checked out, here or in another worktree.
    let in_use = local.is_some_and(|branch| branch.is_current)
        || facts.worktrees.iter().any(|worktree| worktree.branch.as_deref() == Some(name));
    let only_local =
        |label: Label| Entry::new(label, Action::DeleteBranch(name.into())).only_if(!in_use).red();
    let Some(remote) = remote else { return only_local(t("menu.delete")) };
    let on_remote = |label: Label, local: Option<&str>| {
        let (remote, name) = (remote.remote.clone(), remote.name.clone());
        Entry::new(label, Action::DeleteRemoteBranch { remote, name, local: local.map(str::to_owned) }).red()
    };
    if local.is_none() {
        return on_remote(t("menu.deleteRemote"), None);
    }
    let children = [
        Some(only_local(t("menu.deleteOnlyLocal"))),
        Some(on_remote(t("menu.deleteOnlyRemote").with("remote", &remote.remote), None)),
        Some(on_remote(t("menu.deleteBoth"), Some(name)).only_if(!in_use)),
    ];
    Entry::new(t("common.delete"), Action::Menu(menu(children))).red()
}

pub fn branch(facts: &Facts, branch: &BranchInfo) -> Vec<Entry> {
    let name = &branch.name;
    // One that follows another local branch has no place on a remote yet.
    let upstream = branch.upstream.as_deref().map(|upstream| split_remote_ref(upstream, facts.remotes));
    let upstream = upstream.and_then(|(remote, target)| Some((remote?, target)));
    let remote = facts.remote(upstream.map(|(remote, _)| remote));
    let same_name = || facts.remote_branches.iter().filter(|other| other.name == *name);
    let on = |remote: Option<&str>| same_name().find(|other| Some(other.remote.as_str()) == remote);
    let there =
        on(upstream.map(|(remote, _)| remote)).or_else(|| on(Some("origin"))).or_else(|| same_name().next());
    let start = Start { revision: branch.oid.clone(), label: name.clone() };
    let is_hidden = facts.hidden.contains(name);
    let link = remote.zip(upstream).and_then(|(remote, (_, target))| branch_url(remote, target));
    let target = match &branch.upstream {
        Some(upstream) => format!("range:{upstream}..{name}"),
        None => format!("commit:{}", branch.oid),
    };

    let candidates: Vec<Option<Entry>> = facts
        .remote_branches
        .iter()
        .map(|other| {
            let upstream = full_name(other);
            let label = Label::Plain(upstream.clone());
            Some(Entry::new(label, Action::SetUpstream { branch: name.clone(), upstream }))
        })
        .collect();
    let set_upstream = if candidates.is_empty() {
        menu([Some(Entry::new(t("menu.noUpstreamCandidates"), Action::None).only_if(false))])
    } else {
        menu(candidates)
    };
    let copy = menu([
        Some(Entry::new(t("menu.copyBranchName"), Action::Copy(name.clone()))),
        Some(Entry::new(t("menu.copyCommitSha"), Action::Copy(branch.oid.clone()))),
        Some(
            Entry::new(t("menu.copyBranchLink"), Action::CopyLink(link))
                .only_if(remote.is_some() && upstream.is_some()),
        ),
    ]);
    let push = if upstream.is_some() { t("menu.push") } else { t("menu.publish") };
    let hide = if is_hidden { t("sidebar.showBranch") } else { t("sidebar.hideBranch") };

    let mut entries = vec![
        if branch.is_current {
            Some(Entry::new(t("menu.pullFf"), Action::Pull).only_if(branch.upstream.is_some()))
        } else {
            Some(Entry::new(t("menu.checkoutX").with("name", name), Action::Checkout(name.clone())))
        },
        Some(Entry::new(push, Action::PushBranch(name.clone())).only_if(remote.is_some())),
        Some(
            Entry::new(t("menu.pushAndPr").with("name", name), Action::PushForReview(name.clone()))
                .only_if(remote.is_some()),
        ),
        Some(Entry::new(t("menu.setUpstream"), Action::Menu(set_upstream))),
    ];
    entries.extend(combine(name, facts.current.filter(|_| !branch.is_current)));
    entries.extend([
        Some(Entry::new(t("menu.createBranchHere"), Action::CreateBranch(start.clone())).below_line()),
        Some(Entry::new(t("menu.createTagHere"), Action::CreateTag(start.clone()))),
        Some(Entry::new(t("menu.worktreeFromBranch"), Action::AddWorktree(start))),
        Some(
            Entry::new(t("menu.explainBranch"), Action::Explain { target, subject: name.clone() })
                .below_line(),
        ),
        Some(Entry::new(t("menu.copy"), Action::Menu(copy))),
        Some(Entry::new(hide, Action::SetHidden { branches: vec![name.clone()], hidden: !is_hidden })),
        Some(Entry::new(t("menu.rename"), Action::RenameBranch(name.clone())).below_line()),
        Some(delete(facts, name, there)),
    ]);
    menu(entries)
}

pub fn remote_branch(facts: &Facts, branch: &RemoteBranchInfo) -> Vec<Entry> {
    let full = full_name(branch);
    let RemoteBranchInfo { name, remote: on, .. } = branch;
    let remote = facts.remote(Some(on));
    let start = Start { revision: full.clone(), label: full.clone() };
    let checkout = Action::CheckoutRemote { remote: on.clone(), name: name.clone() };
    let pull_request = Action::PullRequest {
        remote: remote.map(|remote| remote.name.clone()).unwrap_or_default(),
        branch: name.clone(),
    };
    let link = remote.and_then(|remote| branch_url(remote, name));
    let mut entries = vec![Some(Entry::new(t("menu.checkoutX").with("name", name), checkout))];
    entries.extend(combine(&full, facts.current));
    entries.extend([
        Some(Entry::new(t("menu.createBranchHere"), Action::CreateBranch(start)).below_line()),
        Some(Entry::new(t("menu.openPullRequest"), pull_request).only_if(remote.is_some())),
        Some(Entry::new(t("menu.copyBranchName"), Action::Copy(full)).below_line()),
        Some(Entry::new(t("menu.copyBranchLink"), Action::CopyLink(link)).only_if(remote.is_some())),
        Some(delete(facts, name, Some(branch)).below_line()),
    ]);
    menu(entries)
}

fn reset(oid: &str) -> Action {
    let to = |label: Label, mode: ResetMode| Entry::new(label, Action::Reset { oid: oid.into(), mode });
    Action::Menu(menu([
        Some(to(t("menu.resetSoft"), ResetMode::Soft)),
        Some(to(t("menu.resetMixed"), ResetMode::Mixed)),
        Some(to(t("menu.resetHard"), ResetMode::Hard).red()),
    ]))
}

pub fn commit(facts: &Facts, row: &GraphRow) -> Vec<Entry> {
    let oid = &row.oid;
    let remote = facts.remote(None);
    let start = Start { revision: oid.clone(), label: format!("{} {}", short(oid), row.subject) };
    let merge = Action::Merge { revision: oid.clone(), name: short(oid).into(), ff_only: false };
    let (rebase_label, reset_label) = match facts.current {
        Some(branch) => {
            (t("menu.rebaseOnto").with("branch", branch), t("menu.resetTo").with("branch", branch))
        }
        None => (t("menu.rebaseOntoDetached"), t("menu.resetToDetached")),
    };
    let revert = Action::Revert { oid: oid.clone(), is_merge: row.parents.len() > 1 };
    let explain = Action::Explain { target: format!("commit:{oid}"), subject: start.label.clone() };
    let link = remote.and_then(|remote| commit_url(remote, oid));
    let copy = menu([
        Some(Entry::new(t("menu.copyId"), Action::Copy(oid.clone()))),
        Some(Entry::new(t("menu.copyShortId"), Action::Copy(short(oid).into()))),
        Some(Entry::new(t("menu.copySummary"), Action::Copy(row.subject.clone()))),
        Some(Entry::new(t("menu.copyMessage"), Action::CopyMessage(oid.clone()))),
        Some(Entry::new(t("menu.copyUrl"), Action::CopyLink(link)).only_if(remote.is_some())),
    ]);
    let on_head = |entry: Entry| row.is_head.then_some(entry);
    menu([
        Some(Entry::new(t("menu.checkoutCommit"), Action::Checkout(oid.clone()))),
        Some(Entry::new(t("menu.createBranchHere"), Action::CreateBranch(start.clone()))),
        Some(Entry::new(t("menu.createTagHere"), Action::CreateTag(start.clone()))),
        Some(Entry::new(t("menu.worktreeFrom"), Action::AddWorktree(start))),
        Some(
            Entry::new(t("menu.cherryPick"), Action::CherryPick(oid.clone()))
                .only_if(!row.is_head)
                .below_line(),
        ),
        Some(Entry::new(t("menu.mergeInto"), merge).only_if(!row.is_head)),
        Some(
            Entry::new(rebase_label, Action::InteractiveRebase(oid.clone())).only_if(facts.current.is_some()),
        ),
        Some(Entry::new(reset_label, reset(oid))),
        Some(Entry::new(t("menu.revertCommit"), revert)),
        on_head(Entry::new(t("menu.editCommitMessage"), Action::EditMessage(oid.clone()))),
        on_head(Entry::new(t("menu.recomposeAi"), Action::RecomposeMessage(oid.clone()))),
        Some(Entry::new(t("menu.explainCommit"), explain).below_line()),
        Some(Entry::new(t("menu.copy"), Action::Menu(copy))),
    ])
}

pub fn tag(facts: &Facts, tag: &TagInfo) -> Vec<Entry> {
    let name = &tag.name;
    let start = Start { revision: name.clone(), label: name.clone() };
    menu([
        Some(Entry::new(t("menu.checkoutX").with("name", name), Action::Checkout(name.clone()))),
        Some(Entry::new(t("menu.createBranchHere"), Action::CreateBranch(start))),
        Some(
            Entry::new(t("menu.pushTag"), Action::PushTag(name.clone()))
                .only_if(facts.remote(None).is_some()),
        ),
        Some(Entry::new(t("menu.copyTagName"), Action::Copy(name.clone())).below_line()),
        Some(Entry::new(t("menu.delete"), Action::DeleteTag(name.clone())).red().below_line()),
    ])
}

/// A line of the reflog, to bring back the commit it speaks of.
pub fn reflog(oid: &str, subject: &str) -> Vec<Entry> {
    let start = Start { revision: oid.into(), label: format!("{} {subject}", short(oid)) };
    menu([
        Some(Entry::new(t("menu.createBranchHere"), Action::CreateBranch(start))),
        Some(Entry::new(t("menu.checkoutCommit"), Action::Checkout(oid.into()))),
        Some(Entry::new(t("menu.cherryPick"), Action::CherryPick(oid.into()))),
        Some(Entry::new(t("menu.copyId"), Action::Copy(oid.into())).below_line()),
    ])
}

pub fn stash(stash: &StashEntry) -> Vec<Entry> {
    let StashEntry { oid, subject, .. } = stash.clone();
    menu([
        Some(Entry::new(t("menu.stashPop"), Action::StashPop(oid.clone()))),
        Some(Entry::new(t("menu.stashApply"), Action::StashApply(oid.clone()))),
        Some(Entry::new(t("menu.stashDrop"), Action::StashDrop { oid, subject }).red().below_line()),
    ])
}

pub fn worktree(worktree: &WorktreeInfo) -> Vec<Entry> {
    let path = &worktree.path;
    let prune = Entry::new(t("tabs.worktrees.prune"), Action::PruneWorktrees);
    menu([
        Some(Entry::new(t("menu.openWorktree"), Action::OpenWorktree(path.clone()))),
        Some(Entry::new(t("menu.copyPath"), Action::Copy(path.clone()))),
        worktree.prunable.is_some().then_some(prune),
        Some(
            Entry::new(t("menu.removeWorktree"), Action::RemoveWorktree(path.clone()))
                .only_if(!worktree.is_main)
                .red()
                .below_line(),
        ),
    ])
}

pub fn submodule(submodule: &SubmoduleInfo) -> Vec<Entry> {
    let path = &submodule.path;
    let download = matches!(submodule.state, SubmoduleState::Uninitialized);
    let update = |newest| Action::UpdateSubmodule { path: path.clone(), newest };
    menu([
        Some(Entry::new(t("menu.openSubmodule"), Action::OpenSubmodule { path: path.clone(), download })),
        Some(Entry::new(t("menu.updateSubmodule"), update(false)).below_line()),
        Some(Entry::new(t("menu.updateSubmoduleRemote"), update(true))),
        Some(Entry::new(t("menu.copyPath"), Action::Copy(path.clone())).below_line()),
    ])
}

/// A folder of local branches in the sidebar, with all branches in and below
/// it.
pub fn folder(facts: &Facts, branches: &[&BranchInfo]) -> Vec<Entry> {
    let names: Vec<String> = branches.iter().map(|branch| branch.name.clone()).collect();
    let known: HashSet<&String> = facts.hidden.iter().collect();
    let hidden = !names.iter().all(|name| known.contains(name));
    let label = if hidden { t("sidebar.hideFolder") } else { t("sidebar.showFolder") };
    menu([Some(Entry::new(label, Action::SetHidden { branches: names, hidden }))])
}

/// A changed file, in the list of one side.
pub fn change(change: &Change, side: Side) -> Vec<Entry> {
    let path = change.path.to_owned();
    let is_here = |wanted: Side| side == wanted;
    let stage = to_stage([*change]).filter(|_| is_here(Side::Unstaged));
    let unstage = to_unstage([*change]).filter(|_| is_here(Side::Staged));
    let discard = to_discard([*change]).filter(|_| is_here(Side::Unstaged));
    let compare = Action::OpenInDiffTool { path: path.clone(), staged: is_here(Side::Staged) };
    menu([
        stage.map(|paths| Entry::new(t("menu.stage"), Action::Stage(paths))),
        unstage.map(|paths| Entry::new(t("menu.unstage"), Action::Unstage(paths))),
        Some(Entry::new(t("menu.openEditor"), Action::OpenInEditor(path.clone())).below_line()),
        Some(
            Entry::new(t("menu.openDiffTool"), compare)
                .only_if(!matches!(change.kind, Kind::Untracked | Kind::Conflicted)),
        ),
        Some(Entry::new(t("menu.copyPath"), Action::Copy(path))),
        discard.map(|files| Entry::new(t("menu.discardFile"), Action::Discard(files)).red().below_line()),
    ])
}

/// What there is for every file in conflict too, and for one that is solved.
/// Unstaging that would take the other side out of the commit without a word.
pub fn solving(path: &str, is_solved: bool) -> Vec<Entry> {
    let compare = Action::OpenInDiffTool { path: path.to_owned(), staged: true };
    menu([
        Some(Entry::new(t("menu.openEditor"), Action::OpenInEditor(path.to_owned()))),
        is_solved.then(|| Entry::new(t("menu.openDiffTool"), compare)),
        Some(Entry::new(t("menu.copyPath"), Action::Copy(path.to_owned()))),
    ])
}

// ---- dropping a branch in the graph ----

/// One end of dragging a branch in the graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End<'a> {
    Branch(&'a str),
    /// With its remote, as `origin/main`.
    RemoteBranch(&'a str),
    /// Where nothing else is.
    Commit,
}

impl<'a> End<'a> {
    fn name(self) -> Option<&'a str> {
        match self {
            End::Branch(name) | End::RemoteBranch(name) => Some(name),
            End::Commit => None,
        }
    }
}

/// The place on a remote that belongs to a branch.
fn place(facts: &Facts, end: End) -> Option<(String, String)> {
    let (remote, branch) = match end {
        End::Commit => return None,
        End::Branch(name) => (facts.remote(None)?.name.as_str(), name),
        End::RemoteBranch(name) => {
            let (remote, branch) = split_remote_ref(name, facts.remotes);
            (remote?, branch)
        }
    };
    Some((remote.to_owned(), branch.to_owned()))
}

/// The menu after dropping `source` on `target`, which is at the commit `oid`.
/// None when there is nothing to offer.
pub fn after_drop(facts: &Facts, source: End, target: End, oid: &str) -> Option<Vec<Entry>> {
    let from = source.name()?;
    let is_current = |end: End| matches!(end, End::Branch(name) if Some(name) == facts.current);
    let onto = target.name();
    if source == target {
        return None;
    }

    let rebase = |branch: &str, target: &str, revision: &str| {
        let label = t("menu.rebaseOntoX").with("branch", branch).with("target", target);
        Some(Entry::new(label, Action::Rebase(revision.into())))
    };
    let rebase_steps = |branch: &str, target: &str, revision: &str| {
        let label = t("menu.interactiveRebaseOntoX").with("branch", branch).with("target", target);
        Some(Entry::new(label, Action::InteractiveRebase(revision.into())))
    };
    let reset_here = || Some(Entry::new(t("menu.resetTo").with("branch", from), reset(oid)).below_line());
    let push = |branch: &str, place: Option<(String, String)>| {
        let (remote, name) = place?;
        let label = t("menu.pushTo").with("branch", branch).with("remote", format!("{remote}/{name}"));
        Some(Entry::new(label, Action::PushTo { remote, branch: name }).below_line())
    };
    // Into another branch: that one has to be checked out first.
    let receive = || {
        let End::Branch(onto) = target else { return [None, None] };
        let action = |ff_only| Action::CheckoutAndMerge { branch: onto.into(), source: from.into(), ff_only };
        let label = |label: Label| label.with("target", onto).with("source", from);
        [
            Some(Entry::new(label(t("menu.checkoutAndFastForward")), action(true)).below_line()),
            Some(Entry::new(label(t("menu.checkoutAndMerge")), action(false))),
        ]
    };

    let entries = match onto {
        // Only the current branch can move to a bare commit.
        None if !is_current(source) => return None,
        None => menu([rebase(from, short(oid), oid), rebase_steps(from, short(oid), oid), reset_here()]),
        Some(onto) if is_current(source) => {
            let [forward, merge] = receive();
            menu([
                rebase(from, onto, onto),
                rebase_steps(from, onto, onto),
                forward,
                merge,
                reset_here(),
                push(from, place(facts, target)),
            ])
        }
        Some(onto) if is_current(target) => {
            let merge = |ff_only| Action::Merge { revision: from.into(), name: from.into(), ff_only };
            let label = |label: Label| label.with("target", onto).with("source", from);
            menu([
                Some(Entry::new(label(t("menu.fastForward")), merge(true))),
                Some(Entry::new(label(t("menu.mergeIntoX")), merge(false))),
                rebase(onto, from, from),
                push(onto, place(facts, source)),
            ])
        }
        Some(_) => menu(receive()),
    };
    (!entries.is_empty()).then_some(entries)
}
