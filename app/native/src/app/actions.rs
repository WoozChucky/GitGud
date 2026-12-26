//! What the user can do to a repository, from whatever menu or button: every
//! [`Action`] of `gud-ui-core` with its questions, and what the toolbar does.
#![allow(clippy::disallowed_methods)] // all of them within `Flow::run`

use std::collections::{HashMap, HashSet};

use gpui::{point, px, App, Bounds, Entity, PathPromptOptions, Pixels, Point, Task, Window};
use gud_app::account::OTHER_PROFILE;
use gud_app::external::{open_in_browser, ExternalTarget};
use gud_git::ops::How;
use gud_git::{StatusReport, Stopped, StoppedKind};
use gud_ui_core::changes::{Change, Discard};
use gud_ui_core::menus::{delete_remote_branch, Action, Entry, ResetMode, Start};
use gud_ui_core::notices::Facts;
use gud_ui_core::repo::{after_pull, find_stash, AfterPull, Operation, Push, RemoteCheckout, Review};
use gud_ui_core::{stopped, t, Label};

use super::flow::{self, Ended, Flow};
use super::{drafts, notices, now, settings, tell, tell_error, ticket, AppModel, RepoState};
use crate::hosting::create_pull;
use crate::overlay::{self, FormField, Menu, MenuItem, PromptDialog, Toast};
use crate::texts::{texts, Translate as _};
use crate::ui::SelectOption;
use crate::{assist, clipboard};

/// Git allows no spaces in a name.
fn branch_name(typed: &str) -> String {
    let mut name = String::with_capacity(typed.len());
    for part in typed.split_inclusive(char::is_whitespace) {
        let word = part.trim_end_matches(char::is_whitespace);
        name.push_str(word);
        if word.len() < part.len() && !name.ends_with('-') {
            name.push('-');
        }
    }
    name
}

fn short(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

fn optional(text: &str) -> Option<String> {
    Some(text.trim()).filter(|text| !text.is_empty()).map(str::to_owned)
}

// ---- menus ----

/// Whether the native interface can do it already. What it cannot is shown
/// disabled.
fn is_there(action: &Action) -> bool {
    match action {
        Action::Explain { .. } | Action::RecomposeMessage(_) => assist::IS_THERE,
        _ => true,
    }
}

/// The entries of a menu of `gud-ui-core`, ready to be shown.
pub fn menu_items(repo: &Entity<RepoState>, entries: Vec<Entry>, cx: &App) -> Vec<MenuItem> {
    let item = |entry: Entry| {
        let label = entry.label.text(&texts(cx));
        let is_there = is_there(&entry.action);
        let item = match entry.action {
            Action::Menu(entries) => MenuItem::more(label, menu_items(repo, entries, cx)),
            action => {
                let repo = repo.clone();
                MenuItem::new(label, move |window, cx| perform(&repo, action.clone(), window, cx))
            }
        };
        let item = item.disabled(!entry.enabled || !is_there);
        let item = if entry.danger { item.danger() } else { item };
        if entry.separator {
            item.separated()
        } else {
            item
        }
    };
    entries.into_iter().map(item).collect()
}

/// Opens such a menu where the mouse is.
pub fn open_menu(
    repo: &Entity<RepoState>,
    entries: Vec<Entry>,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let items = menu_items(repo, entries, cx);
    overlay::open_menu(Menu::new(at, items), window, cx);
}

/// Opens a menu below what it belongs to.
pub fn open_menu_below(
    anchor: Bounds<Pixels>,
    items: Vec<MenuItem>,
    on_close: impl FnOnce(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let at = point(anchor.left(), anchor.bottom() + px(4.));
    overlay::open_menu(Menu::new(at, items).anchor(anchor).on_close(on_close), window, cx);
}

// ---- small things ----

/// And says so.
pub fn copy(text: impl Into<String>, cx: &mut App) {
    clipboard::copy(text, cx, |cx| tell(cx.t("toasts.copied"), cx));
}

/// Stands in for the browser. Every test has one, so that none opens a page.
pub struct Browser(pub fn(String) -> Result<(), String>);

impl gpui::Global for Browser {}

/// Opens a page in the browser. None when there is none GitGud knows about.
pub fn open_web(url: Option<String>, cx: &mut App) {
    match url {
        Some(url) => {
            let open = cx.try_global::<Browser>().map_or(open_in_browser as _, |browser| browser.0);
            // Starting a browser can take a moment.
            let opened = cx.background_executor().spawn(async move { open(url) });
            tell_failure(opened, cx);
        }
        None => tell_error(cx.t("toasts.noWebPage"), cx),
    }
}

fn tell_failure(done: Task<Result<(), String>>, cx: &mut App) {
    cx.spawn(async move |cx| {
        if let Err(error) = done.await {
            cx.update(|cx| tell_error(error, cx));
        }
    })
    .detach();
}

/// Opens the folder with another program. `editor` is one of those the user
/// has named in the settings.
pub fn open_externally(path: &str, what: ExternalTarget, editor: Option<String>, cx: &mut App) {
    let (core, path) = (AppModel::get(cx).read(cx).bridge().core().clone(), path.to_owned());
    let opened = core.run_ordered(move |core| core.open_externally(path, what, editor));
    let opened = cx.spawn(async move |_| opened.await);
    tell_failure(opened, cx);
}

/// Asks for a folder with the dialog of Windows. None when that is cancelled.
pub fn pick_folder(cx: &App) -> Task<Result<Option<String>, String>> {
    pick(true, cx)
}

fn pick(folder: bool, cx: &App) -> Task<Result<Option<String>, String>> {
    let options = PathPromptOptions { files: !folder, directories: folder, multiple: false, prompt: None };
    let picked = cx.prompt_for_paths(options);
    cx.spawn(async move |_| {
        let picked = picked.await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:#}"))?;
        let path = picked.and_then(|paths| paths.into_iter().next());
        Ok(path.map(|path| path.to_string_lossy().into_owned()))
    })
}

/// Asks for a folder and opens the repository in it.
pub fn open_folder(cx: &mut App) {
    let picked = pick_folder(cx);
    cx.spawn(async move |cx| {
        let picked = picked.await;
        cx.update(|cx| match picked {
            Ok(Some(path)) => AppModel::get(cx).update(cx, |model, cx| model.open(&path, cx)),
            Ok(None) => {}
            Err(error) => tell_error(error, cx),
        });
    })
    .detach();
}

/// Another name for a tab.
pub fn set_alias(path: &str, window: &mut Window, cx: &mut App) {
    let model = AppModel::get(cx);
    let alias = model.read(cx).tabs().get(path).and_then(|tab| tab.alias.clone()).unwrap_or_default();
    let title = cx.t("modal.aliasPrompt");
    let answer = PromptDialog::new(title).message(cx.t("repoTabs.aliasPrompt")).value(alias).ask(window, cx);
    let path = path.to_owned();
    cx.spawn(async move |cx| {
        if let Some(alias) = answer.await {
            model.update(cx, |model, cx| model.set_alias(&path, &alias, cx));
        }
    })
    .detach();
}

// ---- every action of a menu ----

/// Does what an entry of a menu says, after asking what has to be asked.
pub fn perform(repo: &Entity<RepoState>, action: Action, window: &mut Window, cx: &mut App) {
    match action {
        Action::None | Action::Menu(_) => {}
        Action::Copy(text) => copy(text, cx),
        Action::CopyLink(Some(url)) => copy(url, cx),
        Action::CopyLink(None) => open_web(None, cx),
        Action::SetHidden { branches, hidden } => repo.update(cx, |repo, cx| {
            let names: Vec<&str> = branches.iter().map(String::as_str).collect();
            repo.set_hidden(&names, hidden, cx);
        }),
        Action::OpenWorktree(path) => AppModel::get(cx).update(cx, |model, cx| model.open(&path, cx)),
        Action::Explain { target, subject } => {
            assist::explain(repo, target, subject, window, cx);
        }
        Action::RecomposeMessage(oid) => assist::recompose(repo, oid, window, cx),
        Action::Discard(files) => flow::start(repo, window, cx, async move |flow| {
            discard(flow, files).await;
        }),
        action => flow::start(repo, window, cx, async move |flow| {
            if let Some(question) = action.question() {
                if !flow.ask(question).await {
                    return;
                }
            }
            Box::pin(act(flow, action)).await;
        }),
    }
}

/// What a user who discards files has seen of them: Git's two letters and the
/// old name.
fn seen(status: &StatusReport, files: &Discard) -> HashMap<String, (String, Option<String>)> {
    let names: HashSet<&str> = files.tracked.iter().chain(&files.untracked).map(String::as_str).collect();
    let changes = status.entries.iter().filter_map(Change::of);
    let changes = changes.filter(|change| names.contains(change.path));
    let seen = |change: Change| (change.xy.to_owned(), change.old_path.map(str::to_owned));
    changes.map(|change| (change.path.to_owned(), seen(change))).collect()
}

/// What is discarded is gone for good, so this never waits for its turn: until
/// then the user could have written something new into the files, or staging one
/// that Git does not have yet could have failed.
async fn discard(flow: &mut Flow, files: Discard) {
    let Some(before) = flow.turn_now("toasts.discardBusy") else { return };
    drop(before); // nobody waits for the answer
    let known = flow.read(|repo| repo.data().status.as_ref().map(|status| seen(status, &files)));
    if let Some(question) = Action::Discard(files.clone()).question() {
        if !flow.ask(question).await {
            return;
        }
    }
    let Some(turn) = flow.turn_now("toasts.discardBusy") else { return };
    let known = known.unwrap_or_default();
    let steps = async |flow: &mut Flow| {
        let status = match flow.ask_core(|core, path| async move { core.repo_status(path).await }).await {
            Ok(status) => status,
            Err(error) => return Some(Err(error)),
        };
        // One without changes by now has nothing to lose.
        let now = seen(&status, &files);
        if let Some((file, _)) = now.iter().find(|(name, change)| known.get(*name) != Some(*change)) {
            return Some(Err(flow.with(|cx| texts(cx).with("toasts.discardChanged", &[("file", file)]))));
        }
        if !flow.settled().await {
            return None;
        }
        let (tracked, untracked) = files.into_paths();
        let work =
            |core: gud_app::Core, path| async move { core.discard_files(path, tracked, untracked).await };
        Some(flow.ask_core(work).await)
    };
    let ended = flow.run_steps(Some(turn), Operation::Discard, steps).await;
    flow.say(ended, t("toasts.discarded"));
}

async fn act(flow: &mut Flow, action: Action) {
    match action.clone() {
        // Done above, without waiting for anything.
        Action::None
        | Action::Menu(_)
        | Action::Copy(_)
        | Action::CopyLink(_)
        | Action::SetHidden { .. }
        | Action::OpenWorktree(_)
        | Action::Discard(_)
        | Action::Explain { .. }
        | Action::RecomposeMessage(_) => {}

        Action::CopyMessage(oid) => {
            let message = flow.get(|core, path| async move { core.commit_message(path, oid).await }).await;
            if let Some(message) = message {
                flow.with(|cx| copy(message, cx));
            }
        }

        Action::Fetch(remote) => {
            fetch_from(flow, Some(remote)).await;
        }
        Action::EditRemote { name, url } => edit_remote(flow, name, url),
        Action::RemoveRemote(name) => {
            let work = |core: gud_app::Core, path| async move { core.remove_remote(path, name).await };
            let ended = flow.run(Operation::RemoveRemote, work).await;
            flow.say(ended, None);
        }

        Action::Checkout(target) => {
            checkout(flow, target).await;
        }
        Action::CheckoutRemote { remote, name } => checkout_remote(flow, remote, name).await,
        Action::Pull => pull_now(flow).await,
        Action::PushBranch(name) => {
            let push = flow.read(|repo| {
                let facts = repo.facts();
                let branch = facts.branches.iter().find(|branch| branch.name == name)?;
                Some(Push::branch(branch, facts.remotes))
            });
            if let Some(push) = push {
                push_now(flow, push).await;
            }
        }
        Action::PushForReview(name) => push_for_review(flow, name).await,
        Action::PullRequest { remote, branch } => pull_request(flow, &remote, &branch),
        Action::SetUpstream { branch, upstream } => {
            let work =
                |core: gud_app::Core, path| async move { core.set_upstream(path, branch, upstream).await };
            let ended = flow.run(Operation::SetUpstream, work).await;
            flow.say(ended, None);
        }
        Action::Merge { revision, name, ff_only } => merge(flow, revision, name, ff_only).await,
        Action::Rebase(base) => rebase(flow, base).await,
        Action::InteractiveRebase(base) => {
            let work = |core: gud_app::Core, path| async move { core.repo_rebase_start(path, base).await };
            let ended = flow.run(Operation::InteractiveRebase, work).await;
            flow.say(ended, None);
        }
        Action::CheckoutAndMerge { branch, source, ff_only } => {
            if checkout(flow, branch).await {
                merge(flow, source.clone(), source, ff_only).await;
            }
        }
        Action::PushTo { remote, branch } => {
            let work =
                |core: gud_app::Core, path| async move { core.repo_push_head_to(path, remote, branch).await };
            let ended = flow.run(Operation::Push, work).await;
            say_push(flow, ended);
        }
        Action::RenameBranch(name) => rename_branch(flow, name),
        Action::DeleteBranch(name) => delete_branch(flow, name, &action).await,
        Action::DeleteRemoteBranch { remote, name, local } => {
            delete_on_remote(flow, remote, name, local).await;
        }

        Action::CreateBranch(start) => create_branch_at(flow, Some(start), String::new()),
        Action::CreateTag(start) => create_tag_at(flow, Some(start)),
        Action::AddWorktree(start) => add_worktree_at(flow, Some(start)),

        Action::CherryPick(oid) => {
            let done = t("toasts.cherryPicked").with("oid", short(&oid));
            let work =
                |core: gud_app::Core, path| async move { core.repo_cherry_pick(path, vec![oid]).await };
            let ended = flow.run(Operation::CherryPick, work).await;
            flow.say(ended, done);
        }
        Action::Revert { oid, is_merge } => {
            let done = t("toasts.reverted").with("oid", short(&oid));
            let mainline = is_merge.then_some(1);
            let work = |core: gud_app::Core, path| async move { core.repo_revert(path, oid, mainline).await };
            let ended = flow.run(Operation::Revert, work).await;
            flow.say(ended, done);
        }
        Action::Reset { oid, mode } => {
            let done = t("toasts.resetTo").with("oid", short(&oid));
            let mode = match mode {
                ResetMode::Soft => "soft",
                ResetMode::Mixed => "mixed",
                ResetMode::Hard => "hard",
            };
            let work =
                |core: gud_app::Core, path| async move { core.repo_reset(path, oid, mode.into()).await };
            let ended = flow.run(Operation::Reset, work).await;
            flow.say(ended, done);
        }
        Action::EditMessage(oid) => edit_message(flow, oid).await,

        Action::PushTag(name) => {
            let push = flow.read(|repo| Push::tag(&name, repo.facts().remotes));
            push_now(flow, push).await;
        }
        Action::DeleteTag(name) => {
            let done = t("toasts.tagDeleted").with("name", &name);
            let work = |core: gud_app::Core, path| async move { core.repo_tag_delete(path, name).await };
            let ended = flow.run(Operation::DeleteTag, work).await;
            flow.say(ended, done);
        }

        Action::StashPop(oid) => on_stash(flow, Operation::StashPop, oid).await,
        Action::StashApply(oid) => on_stash(flow, Operation::StashApply, oid).await,
        Action::StashDrop { oid, .. } => on_stash(flow, Operation::StashDrop, oid).await,

        Action::PruneWorktrees => {
            let work = |core: gud_app::Core, path| async move { core.repo_worktree_prune(path).await };
            let ended = flow.run(Operation::PruneWorktrees, work).await;
            flow.say(ended, t("toasts.worktreesPruned"));
        }
        Action::RemoveWorktree(dir) => {
            for force in [false, true] {
                let dir = dir.clone();
                let work = move |core: gud_app::Core, path| async move {
                    core.repo_worktree_remove(path, dir, force).await
                };
                let ended = flow.run(Operation::RemoveWorktree, work).await;
                // Work in it that is not committed needs a second yes.
                match asks_again(flow, &action, &ended, force).await {
                    Again::Yes => {}
                    Again::No => return,
                    Again::NotAsked => {
                        flow.say(ended, t("toasts.worktreeRemoved"));
                        return;
                    }
                }
            }
        }
        Action::OpenSubmodule { path, download } => {
            if download && !update_submodule(flow, Some(path.clone()), false).await {
                return;
            }
            let parent = flow.read(|repo| repo.path().to_owned());
            flow.with(|cx| {
                AppModel::get(cx).update(cx, |model, cx| {
                    model.open_submodule(&format!("{parent}/{path}"), &parent, cx);
                });
            });
        }
        Action::UpdateSubmodule { path, newest } => {
            update_submodule(flow, Some(path), newest).await;
        }

        Action::Stage(files) => {
            let work = |core: gud_app::Core, path| async move { core.stage_files(path, files).await };
            let ended = flow.run(Operation::Stage, work).await;
            flow.say(ended, None);
        }
        Action::Unstage(files) => {
            let work = |core: gud_app::Core, path| async move { core.unstage_files(path, files).await };
            let ended = flow.run(Operation::Unstage, work).await;
            flow.say(ended, None);
        }
        Action::OpenInEditor(file) => {
            let of = file.clone();
            let editor = flow.get(|core, path| async move { core.open_file_in_editor(path, of) }).await;
            if let Some(editor) = editor {
                flow.tell(t("tabs.changes.fileOpenedInEditor").with("path", file).with("editor", editor));
            }
        }
        Action::OpenInDiffTool { path: file, staged } => {
            let of = file.clone();
            let work =
                |core: gud_app::Core, path| async move { core.open_in_diff_tool(path, of, staged).await };
            if let Some(tool) = flow.get(work).await {
                flow.tell(t("tabs.changes.diffOpenedInTool").with("path", file).with("tool", tool));
            }
        }
    }
}

/// Whether to do it once more, by force.
enum Again {
    Yes,
    /// The question has told why it did not work; nothing is left to say.
    No,
    NotAsked,
}

/// Never after the second time.
async fn asks_again(flow: &mut Flow, action: &Action, ended: &Ended, forced: bool) -> Again {
    let Ended::Failed(failure) = ended else { return Again::NotAsked };
    let Some(question) = action.question_after(failure).filter(|_| !forced) else { return Again::NotAsked };
    match flow.ask(question).await {
        true => Again::Yes,
        false => Again::No,
    }
}

// ---- remotes ----

pub fn fetch(repo: &Entity<RepoState>, window: &mut Window, cx: &mut App) {
    flow::start(repo, window, cx, async |flow| {
        fetch_from(flow, None).await;
    });
}

/// One remote, or all. The status bar says when all were, also when another
/// profile shows by then: the commits are there.
async fn run_fetch(flow: &mut Flow, remote: Option<String>) -> Ended {
    let is_all = remote.is_none();
    let work = |core: gud_app::Core, path| async move { core.fetch_remote(path, remote).await };
    let steps = async |flow: &mut Flow| {
        let answer = flow.ask_core(work).await;
        if is_all && answer.as_ref().is_ok_and(|output| output.code == Some(0)) {
            let path = flow.read(|repo| repo.path().to_owned());
            flow.with(|cx| AppModel::get(cx).update(cx, |model, cx| model.fetched(&path, now(), cx)));
        }
        Some(answer)
    };
    flow.run_steps(None, Operation::Fetch, steps).await
}

async fn fetch_from(flow: &mut Flow, remote: Option<String>) -> bool {
    let ended = run_fetch(flow, remote).await;
    flow.say(ended, t("toasts.fetched"))
}

/// Fast-forwards; when both sides moved, asks how to combine them.
pub fn pull(repo: &Entity<RepoState>, window: &mut Window, cx: &mut App) {
    flow::start(repo, window, cx, async |flow| pull_now(flow).await);
}

async fn pull_now(flow: &mut Flow) {
    let work = |core: gud_app::Core, path| async move { core.pull_repo(path).await };
    let ended = flow.run(Operation::Pull, work).await;
    let Ended::Failed(failure) = &ended else {
        flow.say(ended, t("toasts.pulled"));
        return;
    };
    let upstream = flow.read(|repo| repo.data().status.as_ref()?.upstream.clone());
    match after_pull(failure, upstream.as_deref()) {
        AfterPull::Combine(upstream) => combine(flow, upstream),
        AfterPull::Say(reason) => flow.fail(&reason),
    }
}

/// Both the current branch and `upstream` have commits of their own.
fn combine(flow: &mut Flow, upstream: String) {
    let name = upstream.clone();
    let fields = move |cx: &App| {
        let how = |key| texts(cx).with(key, &[("upstream", &name)]);
        let options = vec![
            SelectOption::new("merge", how("modal.divergedMerge")),
            SelectOption::new("rebase", how("modal.divergedRebase")),
        ];
        vec![FormField::select("how", cx.t("modal.divergedHow"), options)]
    };
    let message = t("modal.divergedHint").with("upstream", &upstream);
    flow.form(t("modal.diverged"), Some(message), "modal.combine", fields, async move |flow, values| {
        let upstream = upstream.clone();
        if values.text("how") == "rebase" {
            rebase(flow, upstream).await;
        } else {
            merge(flow, upstream.clone(), upstream, false).await;
        }
        Ok(())
    });
}

pub fn push(repo: &Entity<RepoState>, window: &mut Window, cx: &mut App) {
    flow::start(repo, window, cx, async |flow| {
        let push = flow.read(|repo| {
            let facts = repo.facts();
            Push::current(facts.branches, facts.remotes)
        });
        push_now(flow, push).await;
    });
}

async fn push_now(flow: &mut Flow, push: Result<Push, Label>) -> bool {
    let push = match push {
        Ok(push) => push,
        Err(text) => {
            flow.with(|cx| tell_error(text.text(&texts(cx)), cx));
            return false;
        }
    };
    let Push { remote, branch, set_upstream } = push;
    let work = move |core: gud_app::Core, path| async move {
        core.push_repo(path, remote, branch, Some(set_upstream)).await
    };
    let ended = flow.run(Operation::Push, work).await;
    say_push(flow, ended)
}

fn say_push(flow: &mut Flow, ended: Ended) -> bool {
    match &ended {
        Ended::Failed(failure) if failure.is_rejected() => {
            flow.with(|cx| tell_error(cx.t("toasts.pushRejected"), cx));
            false
        }
        _ => flow.say(ended, t("toasts.pushed")),
    }
}

/// Pushes a branch, unless the remote has all of it, and starts its pull
/// request.
async fn push_for_review(flow: &mut Flow, name: String) {
    let review = flow.read(|repo| {
        let facts = repo.facts();
        let branch = facts.branches.iter().find(|branch| branch.name == name)?;
        Some(Review::of(branch, facts.remotes, facts.remote_branches))
    });
    match review {
        Some(Ok(Review { push, remote })) => {
            let pushed = match push {
                Some(push) => push_now(flow, Ok(push)).await,
                None => true,
            };
            if pushed {
                pull_request(flow, &remote, &name);
            }
        }
        Some(Err(text)) => {
            push_now(flow, Err(text)).await;
        }
        None => {}
    }
}

fn pull_request(flow: &mut Flow, remote: &str, branch: &str) {
    flow.show(|repo, window, cx| create_pull::open(repo, remote, branch, window, cx));
}

pub fn add_remote(repo: &Entity<RepoState>, window: &mut Window, cx: &mut App) {
    flow::start(repo, window, cx, async |flow| {
        let has_some = flow.read(|repo| !repo.facts().remotes.is_empty());
        let fields = move |cx: &App| {
            vec![
                FormField::text("name", cx.t("modal.name"))
                    .value(if has_some { "" } else { "origin" })
                    .required()
                    .transform(branch_name),
                FormField::text("url", cx.t("repoDialog.url"))
                    .placeholder("https://github.com/owner/repo.git")
                    .required(),
            ]
        };
        let message = Some(t("modal.addRemoteHint"));
        flow.form(t("modal.addRemote"), message, "common.add", fields, async |flow, values| {
            let (name, url) = (values.text("name").to_string(), values.text("url").trim().to_owned());
            let of = name.clone();
            let work = |core: gud_app::Core, path| async move { core.add_remote(path, of, url).await };
            let ended = flow.run(Operation::AddRemote, work).await;
            let worked = matches!(ended, Ended::Worked);
            flow.form_error(ended, None)?;
            if worked {
                let mut then = flow.clone();
                flow.with(|cx| cx.spawn(async move |_| fetch_from(&mut then, Some(name)).await).detach());
            }
            Ok(())
        });
    });
}

fn edit_remote(flow: &mut Flow, name: String, url: String) {
    let title = t("modal.editRemote").with("name", &name);
    let fields = |cx: &App| vec![FormField::text("url", cx.t("repoDialog.url")).value(url).required()];
    flow.form(title, None, "common.save", fields, async move |flow, values| {
        let (name, url) = (name.clone(), values.text("url").trim().to_owned());
        let operation = Operation::EditRemote(name.clone());
        let work = |core: gud_app::Core, path| async move { core.set_remote_url(path, name, url).await };
        let ended = flow.run(operation, work).await;
        flow.form_error(ended, None)
    });
}

/// Fetches or pulls every open repository, one after the other.
pub fn all_repos(fetching: bool, window: &mut Window, cx: &mut App) {
    let model = AppModel::get(cx).read(cx);
    let repos: Vec<_> = model.tabs().top_level().filter_map(|tab| model.repo(&tab.path)).cloned().collect();
    let Some(first) = repos.first().cloned() else { return };
    flow::start(&first, window, cx, async move |flow| {
        let (total, mut failures) = (repos.len(), Vec::new());
        for repo in repos {
            *flow = flow.on(repo);
            let ended = if fetching {
                run_fetch(flow, None).await
            } else {
                flow.run(Operation::Pull, |core, path| async move { core.pull_repo(path).await }).await
            };
            match ended {
                Ended::Worked => {}
                Ended::Failed(failure) => {
                    let path = flow.read(|repo| repo.path().to_owned());
                    let label = flow.with(|cx| AppModel::get(cx).read(cx).label(&path));
                    failures.push(format!("{label}: {}", failure.reason()));
                }
                // Another profile was chosen.
                ended => {
                    flow.say(ended, None);
                    return;
                }
            }
        }
        let ok = total - failures.len();
        let Some(fail) = failures.first() else {
            flow.tell(
                if fetching { t("toasts.bulkFetchAllOk") } else { t("toasts.bulkPullAllOk") }.with("ok", ok),
            );
            return;
        };
        let text = if fetching { t("toasts.bulkFetchPartial") } else { t("toasts.bulkPullPartial") };
        let text = text.with("ok", ok).with("total", total).with("fail", fail);
        let more = (failures.len() > 1).then(|| t("toasts.more").with("n", failures.len() - 1));
        flow.with(|cx| {
            let texts = texts(cx);
            let more = more.map(|more| more.text(&texts)).unwrap_or_default();
            tell_error(text.text(&texts) + &more, cx);
        });
    });
}

// ---- checkout, merge, rebase ----

/// Offers to stash when local changes are in the way.
async fn checkout(flow: &mut Flow, target: String) -> bool {
    let switch =
        |target: String| |core: gud_app::Core, path| async move { core.checkout_branch(path, target).await };
    let ended = flow.run(Operation::Checkout, switch(target.clone())).await;
    let done = t("toasts.checkedOut").with("target", &target);
    let blocked = match &ended {
        Ended::Failed(failure) => Action::Checkout(target.clone()).question_after(failure),
        _ => None,
    };
    let Some(question) = blocked else { return flow.say(ended, done) };
    if !flow.ask(question).await {
        return false;
    }
    let message = flow.with(|cx| texts(cx).with("modal.autoStash", &[("target", &target)]));
    let work =
        |core: gud_app::Core, path| async move { core.repo_stash_push(path, Some(message), true).await };
    let ended = flow.run(Operation::Stash, work).await;
    if !flow.say(ended, None) {
        return false;
    }
    let ended = flow.run(Operation::Checkout, switch(target.clone())).await;
    flow.say(ended, t("toasts.checkedOutStashed").with("target", target))
}

/// Switches to the local branch of that name and moves it there, creating it
/// when it is missing.
async fn checkout_remote(flow: &mut Flow, remote: String, name: String) {
    let full = format!("{remote}/{name}");
    // Each step brings it closer; more than these there are not.
    for _ in 0..4 {
        let next = flow.read(|repo| {
            let facts = repo.facts();
            let target = facts.remote_branches.iter().find(|one| one.remote == remote && one.name == name)?;
            Some(RemoteCheckout::next(target, facts.branches, repo.data().status.as_deref()?))
        });
        match next {
            Some(RemoteCheckout::Create { name, start }) => {
                let work = |core: gud_app::Core, path| async move {
                    core.create_branch(path, name, Some(start)).await
                };
                let ended = flow.run(Operation::CreateBranch, work).await;
                if !flow.say(ended, None) {
                    return;
                }
            }
            Some(RemoteCheckout::Switch(name)) => {
                if !checkout(flow, name).await {
                    return;
                }
            }
            Some(RemoteCheckout::Forward(target)) => return forward(flow, name, target).await,
            Some(RemoteCheckout::Done) | None => return,
        }
    }
    log::error!("checking out {full} does not come to an end");
}

/// The last step: the branch follows the remote one, as far as it can.
async fn forward(flow: &mut Flow, branch: String, target: String) {
    let head = |repo: &RepoState| {
        repo.data().status.as_ref().and_then(|status: &std::sync::Arc<StatusReport>| status.head_oid.clone())
    };
    let before = flow.read(head);
    let of = target.clone();
    let work = |core: gud_app::Core, path| async move { core.repo_merge(path, of, Some(true)).await };
    let ended = flow.run(Operation::Merge, work).await;
    match ended {
        Ended::Worked => {
            // Without moving, the branch already has everything and more.
            let text = if flow.read(head) == before { t("toasts.aheadOf") } else { t("toasts.movedTo") };
            flow.tell(text.with("branch", branch).with("target", target));
        }
        Ended::Failed(failure) if failure.is_diverged() => combine(flow, target),
        ended => {
            flow.say(ended, None);
        }
    }
}

async fn merge(flow: &mut Flow, revision: String, name: String, ff_only: bool) {
    let work =
        move |core: gud_app::Core, path| async move { core.repo_merge(path, revision, Some(ff_only)).await };
    let ended = flow.run(Operation::Merge, work).await;
    flow.say(ended, t("toasts.merged").with("name", name));
}

async fn rebase(flow: &mut Flow, base: String) {
    let done = t("toasts.rebased").with("base", &base);
    let work = |core: gud_app::Core, path| async move { core.repo_rebase_onto(path, base).await };
    let ended = flow.run(Operation::Rebase, work).await;
    flow.say(ended, done);
}

// ---- what stopped ----

pub fn go_on(repo: &Entity<RepoState>, what: Stopped, window: &mut Window, cx: &mut App) {
    flow::start(repo, window, cx, async move |flow| {
        let path = flow.read(|repo| repo.path().to_owned());
        let draft = flow.with(|cx| drafts(cx).read(cx).get(&path).clone());
        if let Some(question) = stopped::before_continue(&what, &draft) {
            if !flow.ask(question).await {
                return;
            }
        }
        let work =
            move |core: gud_app::Core, path| async move { core.repo_stopped_continue(path, what.kind).await };
        let ended = flow.run(Operation::Continue, work).await;
        flow.say(ended, None);
    });
}

/// Goes back to where it began, or leaves the commit out that it waits with. It
/// asks before, and names the work that is in no commit.
pub fn end(repo: &Entity<RepoState>, kind: StoppedKind, how: How, window: &mut Window, cx: &mut App) {
    flow::start(repo, window, cx, async move |flow| {
        let look =
            move |core: gud_app::Core, path| async move { core.repo_stopped_loses(path, kind, how).await };
        let Some(losses) = flow.get(look).await else { return };
        let (question, warnings) = stopped::before_end(kind, how, &losses);
        // To leave out a commit of which nothing is left takes nothing away.
        let is_asked = how == How::Abort || !losses.is_nothing();
        if is_asked && !flow.ask_with(question, warnings).await {
            return;
        }
        let agreed = Some(losses.seen);
        let operation = if how == How::Abort { Operation::Abort } else { Operation::Skip };
        let mut copy = None;
        let work = move |core: gud_app::Core, path| async move {
            match how {
                How::Abort => core.repo_stopped_abort(path, kind, agreed).await,
                How::Skip => core.repo_stopped_skip(path, kind, agreed).await,
            }
        };
        let steps = async |flow: &mut Flow| {
            let ended = flow.ask_core(work).await;
            copy = ended.as_ref().ok().and_then(|ended| ended.kept.clone());
            Some(ended)
        };
        let ended = flow.run_steps(None, operation, steps).await;
        // What went wrong is told first, and the copy only behind the bell.
        let is_over = flow.say(ended, None);
        if let Some(copy) = copy.filter(|_| flow.holds()) {
            let path = flow.read(|repo| repo.path().to_owned());
            flow.with(|cx| tell_kept(path, copy, is_over, cx));
        }
    });
}

/// Tells of a copy that was made before something was taken away.
pub(crate) fn tell_kept(path: String, copy: String, has_place: bool, cx: &mut App) {
    let repo = AppModel::get(cx).read(cx).label(&path);
    let facts = Facts::Kept { path: path.clone(), repo, copy: copy.clone() };
    if has_place {
        let toast = Toast::new(facts.label().text(&texts(cx)));
        let (label, hint) = (cx.t("notices.bringBack"), cx.t("notices.bringBackTitle"));
        let toast = toast.action(label, hint, move |_, cx| bring_back(path.clone(), copy.clone(), cx));
        overlay::show_toast(toast, cx);
    }
    notices(cx).update(cx, |notices, cx| notices.add(facts, has_place, cx));
}

/// Asks for a folder and puts such a copy into a new one inside of it. The
/// repository does not have to be open.
pub fn bring_back(path: String, copy: String, cx: &mut App) {
    let (picked, ticket) = (pick_folder(cx), ticket(cx));
    let core = AppModel::get(cx).read(cx).bridge().core().clone();
    cx.spawn(async move |cx| {
        let into = match picked.await {
            Ok(Some(into)) => into,
            Ok(None) => return,
            Err(error) => return cx.update(|cx| tell_error(error, cx)),
        };
        if !ticket.holds() {
            return cx.update(|cx| tell_error(OTHER_PROFILE, cx));
        }
        let work = |core: gud_app::Core| async move { core.repo_kept_bring_back(path, copy, into).await };
        let back = core.run(work).await;
        cx.update(|cx| match back {
            Ok(back) => {
                let texts = texts(cx);
                let lines: Vec<_> =
                    stopped::brought_back(&back).iter().map(|line| line.text(&texts)).collect();
                tell(lines.join("\n"), cx);
            }
            Err(error) => tell_error(error, cx),
        });
    })
    .detach();
}

// ---- branches ----

/// At the commit that is checked out.
pub fn create_branch(repo: &Entity<RepoState>, window: &mut Window, cx: &mut App) {
    flow::start(repo, window, cx, async |flow| create_branch_at(flow, None, String::new()));
}

/// With a name that can be changed.
pub fn create_branch_named(repo: &Entity<RepoState>, name: String, window: &mut Window, cx: &mut App) {
    flow::start(repo, window, cx, async move |flow| create_branch_at(flow, None, name));
}

fn starting_at(start: Option<&Start>, head: Option<String>) -> Label {
    let start = start.map(|start| start.label.clone()).or(head);
    t("modal.startingAt").with("start", start.unwrap_or_else(|| "HEAD".into()))
}

fn create_branch_at(flow: &mut Flow, start: Option<Start>, name: String) {
    let head = flow.read(|repo| repo.facts().current.map(str::to_owned));
    let message = starting_at(start.as_ref(), head);
    let fields = |cx: &App| {
        vec![
            FormField::text("name", cx.t("modal.name"))
                .placeholder(cx.t("modal.branchNamePlaceholder"))
                .value(name)
                .required()
                .transform(branch_name),
            FormField::checkbox("checkout", cx.t("modal.checkoutAfter"), true),
        ]
    };
    let start = start.map(|start| start.revision);
    flow.form(t("modal.createBranch"), Some(message), "common.create", fields, async move |flow, values| {
        let (name, start) = (values.text("name").to_string(), start.clone());
        let of = name.clone();
        let work = |core: gud_app::Core, path| async move { core.create_branch(path, of, start).await };
        let ended = flow.run(Operation::CreateBranch, work).await;
        let worked = matches!(ended, Ended::Worked);
        flow.form_error(ended, None)?;
        if worked && values.is_checked("checkout") {
            // The form closes meanwhile: this may have to ask something.
            let mut then = flow.clone();
            flow.with(|cx| cx.spawn(async move |_| checkout(&mut then, name).await).detach());
        }
        Ok(())
    });
}

fn rename_branch(flow: &mut Flow, old: String) {
    let name = old.clone();
    let fields = |cx: &App| {
        let field = FormField::text("name", cx.t("modal.name")).value(name);
        vec![field.required().transform(branch_name)]
    };
    flow.form(t("modal.renameBranch"), None, "modal.rename", fields, async move |flow, values| {
        let (old, new) = (old.clone(), values.text("name").to_string());
        if old == new {
            return Ok(());
        }
        let work = {
            let (old, new) = (old.clone(), new.clone());
            |core: gud_app::Core, path| async move { core.rename_branch(path, old, new).await }
        };
        if !flow.holds() {
            return Ok(());
        }
        // Before the branches are read again: a hidden one stays hidden.
        let repo = flow.repo().clone();
        flow.with(|cx| repo.update(cx, |repo, cx| repo.renamed(&old, &new, cx)));
        let ended = flow.run(Operation::RenameBranch, work).await;
        if matches!(ended, Ended::Failed(_)) {
            flow.with(|cx| repo.update(cx, |repo, cx| repo.renamed(&new, &old, cx)));
        }
        flow.form_error(ended, None)
    });
}

async fn delete_branch(flow: &mut Flow, name: String, action: &Action) {
    for force in [false, true] {
        let of = name.clone();
        let work =
            move |core: gud_app::Core, path| async move { core.delete_branch(path, of, Some(force)).await };
        let ended = flow.run(Operation::DeleteBranch, work).await;
        // One with commits of its own needs a second yes, unless the user has
        // switched that question off.
        let unmerged = matches!(&ended, Ended::Failed(failure) if failure.is_not_merged());
        if unmerged && !force && !flow.with(|cx| settings(cx).confirm.delete_remote_force) {
            continue;
        }
        match asks_again(flow, action, &ended, force).await {
            Again::Yes => {}
            Again::No => return,
            Again::NotAsked => {
                flow.say(ended, t("toasts.branchDeleted").with("name", &name));
                return;
            }
        }
    }
}

async fn delete_on_remote(flow: &mut Flow, remote: String, name: String, local: Option<String>) {
    let full = format!("{remote}/{name}");
    let work = {
        let (local, full) = (local.clone(), full.clone());
        |core: gud_app::Core, path| async move { core.commits_only_on(path, local, Some(full)).await }
    };
    let Some(lost) = flow.get(work).await else { return };
    let lost = u64::try_from(lost).unwrap_or(u64::MAX);
    let (question, warning) = delete_remote_branch(&remote, &name, local.as_deref(), lost);
    if !flow.ask_with(question, warning).await {
        return;
    }
    let (operation, done) = match &local {
        None => (Operation::DeleteRemoteBranch, t("toasts.branchDeleted").with("name", full)),
        Some(local) => (
            Operation::DeleteBothBranches,
            t("toasts.branchesDeleted").with("local", local).with("remote", full),
        ),
    };
    let work = |core: gud_app::Core, path: String| async move {
        // The remote first: when it refuses, nothing is deleted.
        let output = core.delete_remote_branch(path.clone(), remote, name).await?;
        if let Some(local) = local.filter(|_| output.code == Some(0)) {
            core.delete_branch(path, local, Some(true)).await?;
        }
        Ok(output)
    };
    let ended = flow.run(operation, work).await;
    flow.say(ended, done);
}

// ---- commits, tags, worktrees ----

/// Edits the message of the commit that is checked out. Staged files stay
/// staged.
async fn edit_message(flow: &mut Flow, oid: String) {
    let of = oid.clone();
    let message = flow.get(|core, path| async move { core.commit_message(path, of).await }).await;
    let Some(message) = message else { return };
    reword(flow, t("modal.editCommitMessage"), oid, message);
}

/// Asks for another message for the last commit, with this one to begin with.
pub fn reword(flow: &mut Flow, title: Label, oid: String, message: String) {
    let fields =
        |cx: &App| vec![FormField::multiline("message", cx.t("modal.message")).value(message).required()];
    flow.form(title, None, "modal.amend", fields, async move |flow, values| {
        let (oid, message) = (oid.clone(), values.text("message").to_string());
        let work =
            |core: gud_app::Core, path| core.commit(path, message, Some(true), None, Some(true), Some(oid));
        let ended = flow.run(Operation::EditMessage, work).await;
        flow.form_error(ended, None)
    });
}

pub fn create_tag(repo: &Entity<RepoState>, window: &mut Window, cx: &mut App) {
    flow::start(repo, window, cx, async |flow| create_tag_at(flow, None));
}

fn create_tag_at(flow: &mut Flow, start: Option<Start>) {
    let message = starting_at(start.as_ref(), None);
    let fields = |cx: &App| {
        vec![
            FormField::text("name", cx.t("modal.name"))
                .placeholder("v1.0.0")
                .required()
                .transform(branch_name),
            FormField::text("message", cx.t("modal.tagMessage")).hint(cx.t("modal.tagMessageHint")),
        ]
    };
    let target = start.map(|start| start.revision);
    flow.form(t("modal.createTag"), Some(message), "common.create", fields, async move |flow, values| {
        let (name, target) = (values.text("name").to_string(), target.clone());
        let message = optional(&values.text("message"));
        let work = |core: gud_app::Core, path| async move {
            core.repo_tag_create(path, name, target, message, false).await
        };
        let ended = flow.run(Operation::CreateTag, work).await;
        flow.form_error(ended, None)
    });
}

pub fn push_tags(repo: &Entity<RepoState>, window: &mut Window, cx: &mut App) {
    flow::start(repo, window, cx, async |flow| {
        let work = |core: gud_app::Core, path| async move { core.repo_push_tags(path, None).await };
        let ended = flow.run(Operation::PushTags, work).await;
        flow.say(ended, t("toasts.tagsPushed"));
    });
}

pub fn add_worktree(repo: &Entity<RepoState>, window: &mut Window, cx: &mut App) {
    flow::start(repo, window, cx, async |flow| add_worktree_at(flow, None));
}

fn add_worktree_at(flow: &mut Flow, start: Option<Start>) {
    let message = starting_at(start.as_ref(), None);
    let fields = |cx: &App| {
        vec![
            FormField::text("dir", cx.t("modal.worktreeFolder"))
                .hint(cx.t("modal.worktreeFolderHint"))
                .required()
                .browse(|_, cx| pick_folder(cx)),
            FormField::text("branch", cx.t("modal.worktreeBranch"))
                .hint(cx.t("modal.worktreeBranchHint"))
                .transform(branch_name),
        ]
    };
    let base = start.map(|start| start.revision);
    flow.form(t("modal.addWorktree"), Some(message), "common.add", fields, async move |flow, values| {
        let (dir, base) = (values.text("dir").trim().to_owned(), base.clone());
        let branch = optional(&values.text("branch"));
        let work = |core: gud_app::Core, path| async move {
            core.repo_worktree_add(path, dir, branch, base, false).await
        };
        let ended = flow.run(Operation::AddWorktree, work).await;
        flow.form_error(ended, t("toasts.worktreeAdded"))
    });
}

/// All of them, to what the repository asks for.
pub fn update_submodules(repo: &Entity<RepoState>, window: &mut Window, cx: &mut App) {
    flow::start(repo, window, cx, async |flow| {
        update_submodule(flow, None, false).await;
    });
}

async fn update_submodule(flow: &mut Flow, submodule: Option<String>, newest: bool) -> bool {
    let work = move |core: gud_app::Core, path| async move {
        core.repo_submodule_update(path, submodule, true, newest, false).await
    };
    let ended = flow.run(Operation::UpdateSubmodules, work).await;
    flow.say(ended, t("toasts.submodulesUpdated"))
}

// ---- stashes and patches ----

pub fn stash(repo: &Entity<RepoState>, window: &mut Window, cx: &mut App) {
    flow::start(repo, window, cx, async |flow| {
        let fields = |cx: &App| {
            vec![
                FormField::text("message", cx.t("modal.message")).placeholder(cx.t("common.messageOptional")),
                FormField::checkbox("untracked", cx.t("modal.stashUntracked"), true),
            ]
        };
        let message = Some(t("modal.stashHint"));
        flow.form(t("modal.stash"), message, "tabs.changes.stash", fields, async |flow, values| {
            let (message, untracked) = (optional(&values.text("message")), values.is_checked("untracked"));
            let work = move |core: gud_app::Core, path| async move {
                core.repo_stash_push(path, message, untracked).await
            };
            let ended = flow.run(Operation::Stash, work).await;
            flow.form_error(ended, t("toasts.stashed"))
        });
    });
}

/// The number of a stash changes with every other one that is made or deleted,
/// so it is looked for by its commit right before.
async fn on_stash(flow: &mut Flow, operation: Operation, oid: String) {
    let done = match operation {
        Operation::StashDrop => t("toasts.stashDropped"),
        _ => t("toasts.stashApplied"),
    };
    let what = operation.clone();
    let work = |core: gud_app::Core, path: String| async move {
        let stashes = core.repo_stash_list(path.clone()).await?;
        let Some(index) = find_stash(&stashes, &oid).map(|stash| stash.index.clone()) else {
            return Err("this stash is no longer there".to_owned());
        };
        match what {
            Operation::StashPop => core.repo_stash_pop(path, index).await,
            Operation::StashDrop => core.repo_stash_drop(path, index).await,
            _ => core.repo_stash_apply(path, index).await,
        }
    };
    let ended = flow.run(operation, work).await;
    flow.say(ended, done);
}

pub fn apply_patch(repo: &Entity<RepoState>, window: &mut Window, cx: &mut App) {
    flow::start(repo, window, cx, async |flow| {
        let file = match flow.with(|cx| pick(false, cx)).await {
            Ok(Some(file)) => file,
            Ok(None) => return,
            Err(error) => return flow.fail(&error),
        };
        let work = |core: gud_app::Core, path| async move { core.apply_patch(path, file).await };
        let ended = flow.run(Operation::ApplyPatch, work).await;
        flow.say(ended, t("toasts.patchApplied"));
    });
}
