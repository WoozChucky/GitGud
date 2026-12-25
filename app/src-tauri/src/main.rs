//! GitGud desktop app — Tauri 2 shell.
//!
//! Thin glue only: Tauri commands that pass their arguments on, dialogs,
//! installing updates and the window. All real logic lives in the UI-agnostic
//! `gud-*` crates, first of all `gud-app` (a native-UI frontend can replace
//! this shell without touching the core).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod launch;
mod sink;
mod switch;
mod webview;
mod window_state;

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use gud_app::diffs::HunkDiffView;
use gud_app::lifecycle;
use gud_app::lifecycle::handover;
use gud_app::lifecycle::instance::Instance;
use gud_app::lifecycle::interface::{self, Interface, InterfaceState, OfferAnswer};
use gud_app::remotes::RemoteOpOutput;
use gud_app::repos::RepoSummary;
use gud_app::terminals::TerminalOptions;
use gud_app::ui_state::UiState;
use gud_app::updating::{self, UpdateInfo};
use gud_app::{
    ai, commits, editor, external, hosting, links, problems, prompts, pulls, rebase, sign_in, trackers, Core,
    CoreOptions, ProfileId,
};
use gud_git::ops;
use gud_repos::RepoInfo;
use gud_store::{DamagedFile, ProfileDraft, Profiles, Session, Settings, UiSettings};
use serde_json::Value;
use sink::TauriSink;
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Manager, RunEvent, State, WindowEvent};

#[tauri::command]
fn take_pending_open(state: State<'_, Core>) -> Vec<String> {
    state.take_pending_open()
}

#[tauri::command]
fn list_recent(state: State<'_, Core>) -> Result<Vec<String>, String> {
    state.list_recent()
}

#[tauri::command]
fn remove_recent(state: State<'_, Core>, profile: Option<ProfileId>, path: String) -> Result<(), String> {
    state.of(profile.as_ref())?.remove_recent(path)
}

#[tauri::command]
fn list_favorites(state: State<'_, Core>) -> Result<Vec<String>, String> {
    state.list_favorites()
}

#[tauri::command]
fn add_favorite(state: State<'_, Core>, profile: Option<ProfileId>, path: String) -> Result<(), String> {
    state.of(profile.as_ref())?.add_favorite(path)
}

#[tauri::command]
fn remove_favorite(state: State<'_, Core>, profile: Option<ProfileId>, path: String) -> Result<(), String> {
    state.of(profile.as_ref())?.remove_favorite(path)
}

#[tauri::command]
fn reorder_favorites(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    order: Vec<String>,
) -> Result<(), String> {
    state.of(profile.as_ref())?.reorder_favorites(order)
}

// ---- external tools (part 4c-ii) ----

#[tauri::command]
fn resolve_editor(state: State<'_, Core>) -> Result<Option<String>, String> {
    state.resolve_editor()
}

/// Off the UI thread: Windows may first ask the user whether the program
/// may start.
#[tauri::command(async)]
fn open_externally(
    state: State<'_, Core>,
    path: String,
    what: external::ExternalTarget,
    editor_profile: Option<String>,
) -> Result<(), String> {
    state.open_externally(path, what, editor_profile)
}

// ---- profiles ----

#[tauri::command]
fn list_profiles(state: State<'_, Core>) -> Result<Profiles, String> {
    state.list_profiles()
}

#[tauri::command]
fn create_profile(state: State<'_, Core>, draft: ProfileDraft) -> Result<Profiles, String> {
    state.create_profile(draft)
}

#[tauri::command]
fn update_profile(state: State<'_, Core>, id: String, draft: ProfileDraft) -> Result<Profiles, String> {
    state.update_profile(id, draft)
}

#[tauri::command]
fn delete_profile(state: State<'_, Core>, id: String) -> Result<Profiles, String> {
    state.delete_profile(id)
}

#[tauri::command]
fn switch_profile(state: State<'_, Core>, id: String) -> Result<Profiles, String> {
    state.switch_profile(id)
}

#[tauri::command]
fn set_session(state: State<'_, Core>, session: Session, profile: String) -> Result<(), String> {
    state.set_session(session, profile)
}

// Not `async`, so that changes arrive in order.
#[tauri::command]
fn ui_state_all(state: State<'_, Core>) -> Result<UiState, String> {
    state.ui_state_all()
}

#[tauri::command]
fn ui_state_set(state: State<'_, Core>, key: String, value: Value) -> Result<(), String> {
    state.ui_state_set(key, value)
}

#[tauri::command]
fn ui_state_import(state: State<'_, Core>, values: BTreeMap<String, Value>) -> Result<UiState, String> {
    state.ui_state_import(values)
}

// ---- settings UI (Phase 4 part 4) ----

#[tauri::command]
fn take_damaged_settings(state: State<'_, Core>) -> Vec<DamagedFile> {
    state.take_damaged_settings()
}

#[tauri::command]
fn get_settings(state: State<'_, Core>) -> Result<Settings, String> {
    state.get_settings()
}

#[tauri::command]
fn set_ui_settings(
    state: State<'_, Core>,
    profile: ProfileId,
    before: UiSettings,
    ui: UiSettings,
) -> Result<UiSettings, String> {
    state.set_ui_settings(profile, before, ui)
}

#[tauri::command]
fn list_shells() -> Result<external::ShellList, String> {
    external::list_shells()
}

// ---- updates and problems ----

#[tauri::command]
async fn about(state: State<'_, Core>) -> Result<problems::About, String> {
    state.about().await
}

#[tauri::command]
async fn check_for_updates(state: State<'_, Core>) -> Result<UpdateInfo, String> {
    state.check_for_updates().await
}

#[tauri::command]
async fn download_update(state: State<'_, Core>) -> Result<String, String> {
    state.download_update().await
}

// Not `async`, so that it can leave the instance.
#[tauri::command]
fn install_update(app: AppHandle, state: State<'_, Core>) -> Result<(), String> {
    state.install_update(leave_instance)?;
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.close(); // which saves where it was
    }
    app.exit(0);
    Ok(())
}

#[tauri::command]
async fn interface_state(state: State<'_, Core>) -> Result<InterfaceState, String> {
    state.interface_state().await
}

/// Whether a program runs in a terminal, which a change of the interface ends.
#[tauri::command]
async fn terminals_at_work(state: State<'_, Core>) -> Result<bool, String> {
    Ok(state.terminals_at_work())
}

#[tauri::command]
fn answer_offer(state: State<'_, Core>, answer: OfferAnswer) -> Result<(), String> {
    state.answer_offer(answer)
}

/// GitGud ends after that, unless it fails or shows this one already. The page has sent everything the
/// user did before it asks.
#[tauri::command]
async fn switch_interface(app: AppHandle, state: State<'_, Core>, to: Interface) -> Result<(), String> {
    if to == Interface::Web {
        // It runs already; the native one was chosen, and did not open.
        return interface::choose(to).map_err(|e| e.to_string());
    }
    let (core, page) = (state.inner().clone(), app.clone());
    let switched = tauri::async_runtime::spawn_blocking(move || switch::switch(&page, &core, to)).await;
    switched.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
fn note_problem(text: String) {
    problems::note_problem(text);
}

#[tauri::command]
fn recent_problems() -> String {
    problems::recent_problems()
}

#[tauri::command]
fn open_problem_log() -> Result<(), String> {
    problems::open_problem_log()
}

// ---- dialogs ----

#[tauri::command]
async fn pick_folder(app: AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let picked = tauri::async_runtime::spawn_blocking(move || app.dialog().file().blocking_pick_folder())
        .await
        .map_err(|e| e.to_string())?;
    Ok(match picked {
        Some(tauri_plugin_dialog::FilePath::Path(p)) => Some(p.display().to_string()),
        _ => None,
    })
}

/// File picker for the "Apply patch…" flow: any file, the
/// caller (git apply) judges the contents. `None` = dialog cancelled.
#[tauri::command]
async fn pick_file(app: AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let picked = tauri::async_runtime::spawn_blocking(move || app.dialog().file().blocking_pick_file())
        .await
        .map_err(|e| e.to_string())?;
    Ok(match picked {
        Some(tauri_plugin_dialog::FilePath::Path(p)) => Some(p.display().to_string()),
        _ => None,
    })
}

#[tauri::command]
async fn open_repo(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    remember: Option<bool>,
) -> Result<RepoSummary, String> {
    state.of(profile.as_ref())?.open_repo(path, remember).await
}

#[tauri::command]
fn close_repo(state: State<'_, Core>, path: String) -> Result<(), String> {
    state.close_repo(path)
}

#[tauri::command]
async fn list_repos(state: State<'_, Core>) -> Result<Vec<RepoInfo>, String> {
    state.list_repos().await
}

#[tauri::command]
fn clone_dir(state: State<'_, Core>) -> Result<String, String> {
    state.clone_dir()
}

#[tauri::command]
async fn clone_repo(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    id: String,
    url: String,
    parent: String,
    name: String,
) -> Result<String, String> {
    state.of(profile.as_ref())?.clone_repo(id, url, parent, name).await
}

#[tauri::command]
fn cancel_clone(state: State<'_, Core>, id: String) -> Result<(), String> {
    state.cancel_clone(id)
}

#[tauri::command]
async fn repo_status(state: State<'_, Core>, path: String) -> Result<ops::StatusReport, String> {
    state.repo_status(path).await
}

// ---- Phase 1: graph feed, staging, branches, remotes ----

#[tauri::command]
async fn repo_files(state: State<'_, Core>, path: String) -> Result<ops::RepoFiles, String> {
    state.repo_files(path).await
}

#[tauri::command]
async fn repo_overview(state: State<'_, Core>, path: String) -> Result<ops::Overview, String> {
    state.repo_overview(path).await
}

#[tauri::command]
async fn repo_lists(state: State<'_, Core>, path: String) -> Result<ops::RepoLists, String> {
    state.repo_lists(path).await
}

#[tauri::command]
async fn repo_graph(
    state: State<'_, Core>,
    path: String,
    limit: Option<u32>,
    exclude: Option<Vec<String>>,
) -> Result<ops::GraphFeed, String> {
    state.repo_graph(path, limit, exclude).await
}

#[tauri::command]
async fn stage_files(state: State<'_, Core>, path: String, paths: Vec<String>) -> Result<(), String> {
    state.stage_files(path, paths).await
}

#[tauri::command]
async fn unstage_files(state: State<'_, Core>, path: String, paths: Vec<String>) -> Result<(), String> {
    state.unstage_files(path, paths).await
}

#[tauri::command]
async fn discard_files(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    tracked: Vec<String>,
    untracked: Vec<String>,
) -> Result<(), String> {
    state.of(profile.as_ref())?.discard_files(path, tracked, untracked).await
}

#[tauri::command]
async fn apply_patch(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    patch_path: String,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.apply_patch(path, patch_path).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // those of the interface
async fn commit(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    message: String,
    amend: Option<bool>,
    sign_off: Option<bool>,
    message_only: Option<bool>,
    expected_head: Option<String>,
) -> Result<(), String> {
    state.of(profile.as_ref())?.commit(path, message, amend, sign_off, message_only, expected_head).await
}

#[tauri::command]
async fn commit_file_sides(
    state: State<'_, Core>,
    path: String,
    oid: String,
    file: String,
) -> Result<gud_git::CommitFileSides, String> {
    state.commit_file_sides(path, oid, file).await
}

#[tauri::command]
async fn commit_details(
    state: State<'_, Core>,
    path: String,
    oid: String,
) -> Result<ops::CommitDetails, String> {
    state.commit_details(path, oid).await
}

#[tauri::command]
async fn commit_message(state: State<'_, Core>, path: String, oid: String) -> Result<String, String> {
    state.commit_message(path, oid).await
}

#[tauri::command]
async fn repo_blame(
    state: State<'_, Core>,
    path: String,
    oid: String,
    file: String,
) -> Result<Vec<gud_git::BlameLine>, String> {
    state.repo_blame(path, oid, file).await
}

#[tauri::command]
fn gravatar_url(email: String) -> String {
    commits::gravatar_url(email)
}

#[tauri::command]
async fn create_branch(
    state: State<'_, Core>,
    path: String,
    name: String,
    start_point: Option<String>,
) -> Result<(), String> {
    state.create_branch(path, name, start_point).await
}

#[tauri::command]
async fn delete_branch(
    state: State<'_, Core>,
    path: String,
    name: String,
    force: Option<bool>,
) -> Result<(), String> {
    state.delete_branch(path, name, force).await
}

#[tauri::command]
async fn commits_only_on(
    state: State<'_, Core>,
    path: String,
    local: Option<String>,
    remote: Option<String>,
) -> Result<usize, String> {
    state.commits_only_on(path, local, remote).await
}

#[tauri::command]
async fn delete_remote_branch(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    remote: String,
    name: String,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.delete_remote_branch(path, remote, name).await
}

#[tauri::command]
async fn checkout_branch(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    target: String,
) -> Result<(), String> {
    state.of(profile.as_ref())?.checkout_branch(path, target).await
}

#[tauri::command]
async fn rename_branch(state: State<'_, Core>, path: String, old: String, new: String) -> Result<(), String> {
    state.rename_branch(path, old, new).await
}

#[tauri::command]
async fn set_upstream(
    state: State<'_, Core>,
    path: String,
    name: String,
    upstream: String,
) -> Result<(), String> {
    state.set_upstream(path, name, upstream).await
}

#[tauri::command]
async fn add_remote(state: State<'_, Core>, path: String, name: String, url: String) -> Result<(), String> {
    state.add_remote(path, name, url).await
}

#[tauri::command]
async fn set_remote_url(
    state: State<'_, Core>,
    path: String,
    name: String,
    url: String,
) -> Result<(), String> {
    state.set_remote_url(path, name, url).await
}

#[tauri::command]
async fn remove_remote(state: State<'_, Core>, path: String, name: String) -> Result<(), String> {
    state.remove_remote(path, name).await
}

#[tauri::command]
async fn repo_diff(
    state: State<'_, Core>,
    path: String,
    target: String,
    file: Option<String>,
) -> Result<String, String> {
    state.repo_diff(path, target, file).await
}

#[tauri::command]
async fn repo_diff_hunks(
    state: State<'_, Core>,
    path: String,
    target: String,
    file: String,
) -> Result<HunkDiffView, String> {
    state.repo_diff_hunks(path, target, file).await
}

#[tauri::command]
async fn working_file_sides(
    state: State<'_, Core>,
    path: String,
    file: String,
    staged: bool,
) -> Result<gud_git::CommitFileSides, String> {
    state.working_file_sides(path, file, staged).await
}

#[tauri::command]
async fn stage_hunk(
    state: State<'_, Core>,
    path: String,
    file: String,
    hunk_index: usize,
    expected_header: Option<String>,
    expected_lines: Option<Vec<String>>,
) -> Result<(), String> {
    state.stage_hunk(path, file, hunk_index, expected_header, expected_lines).await
}

#[tauri::command]
async fn unstage_hunk(
    state: State<'_, Core>,
    path: String,
    file: String,
    hunk_index: usize,
    expected_header: Option<String>,
    expected_lines: Option<Vec<String>>,
) -> Result<(), String> {
    state.unstage_hunk(path, file, hunk_index, expected_header, expected_lines).await
}

#[tauri::command]
async fn fetch_remote(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    remote: Option<String>,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.fetch_remote(path, remote).await
}

#[tauri::command]
async fn fetch_in_background(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
) -> Result<gud_app::remotes::BackgroundFetch, String> {
    state.of(profile.as_ref())?.fetch_in_background(path).await
}

#[tauri::command]
async fn pull_repo(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.pull_repo(path).await
}

#[tauri::command]
async fn push_repo(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    remote: Option<String>,
    branch: Option<String>,
    set_upstream: Option<bool>,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.push_repo(path, remote, branch, set_upstream).await
}

// ---- Phase 2: credential prompts ----

#[tauri::command]
async fn prompt_pending(state: State<'_, Core>) -> Result<Vec<prompts::PromptInfo>, String> {
    state.prompt_pending().await
}

#[tauri::command]
async fn prompt_answer(
    state: State<'_, Core>,
    session_id: String,
    value: String,
    remember: Option<bool>,
) -> Result<(), String> {
    state.prompt_answer(session_id, value, remember).await
}

#[tauri::command]
async fn prompt_cancel(state: State<'_, Core>, session_id: String) -> Result<(), String> {
    state.prompt_cancel(session_id).await
}

#[tauri::command]
fn forget_credential(
    state: State<'_, Core>,
    profile: ProfileId,
    kind: String,
    target: String,
) -> Result<(), String> {
    state.forget_credential(profile, kind, target)
}

// ---- Phase 3: interactive rebase ----

#[tauri::command]
async fn repo_rebase_start(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    base: String,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_rebase_start(path, base).await
}

#[tauri::command]
async fn repo_rebase_continue(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_rebase_continue(path).await
}

#[tauri::command]
async fn repo_rebase_abort(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_rebase_abort(path).await
}

#[tauri::command]
async fn rebase_todo_pending(state: State<'_, Core>) -> Result<Vec<rebase::TodoInfo>, String> {
    state.rebase_todo_pending().await
}

#[tauri::command]
async fn rebase_todo_apply(
    state: State<'_, Core>,
    session_id: String,
    order: Vec<usize>,
    actions: Vec<String>,
) -> Result<(), String> {
    state.rebase_todo_apply(session_id, order, actions).await
}

#[tauri::command]
async fn rebase_todo_cancel(state: State<'_, Core>, session_id: String) -> Result<(), String> {
    state.rebase_todo_cancel(session_id).await
}

// ---- Phase 3 part 2: commit-message editor ----

#[tauri::command]
async fn editor_pending(state: State<'_, Core>) -> Result<Vec<editor::MessageInfo>, String> {
    state.editor_pending().await
}

#[tauri::command]
async fn editor_apply(state: State<'_, Core>, session_id: String, content: String) -> Result<(), String> {
    state.editor_apply(session_id, content).await
}

#[tauri::command]
async fn editor_cancel(state: State<'_, Core>, session_id: String) -> Result<(), String> {
    state.editor_cancel(session_id).await
}

// ---- Phase 3 part 3: conflict resolver ----

#[tauri::command]
async fn repo_conflicts(state: State<'_, Core>, path: String) -> Result<Vec<ops::ConflictFile>, String> {
    state.repo_conflicts(path).await
}

#[tauri::command]
async fn repo_resolve_conflict(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    file: String,
    strategy: String,
    content: Option<String>,
) -> Result<(), String> {
    state.of(profile.as_ref())?.repo_resolve_conflict(path, file, strategy, content).await
}

// ---- solving conflicts, and what waits for that ----

#[tauri::command]
async fn repo_to_merge(
    state: State<'_, Core>,
    path: String,
    file: String,
    start_again: bool,
) -> Result<ops::MergeText, String> {
    state.repo_to_merge(path, file, start_again).await
}

#[tauri::command]
async fn repo_stopped(state: State<'_, Core>, path: String) -> Result<Option<ops::Stopped>, String> {
    state.repo_stopped(path).await
}

#[tauri::command]
async fn repo_stopped_continue(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    kind: ops::StoppedKind,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_stopped_continue(path, kind).await
}

#[tauri::command]
async fn repo_stopped_loses(
    state: State<'_, Core>,
    path: String,
    kind: ops::StoppedKind,
    how: ops::How,
) -> Result<ops::Losses, String> {
    state.repo_stopped_loses(path, kind, how).await
}

#[tauri::command]
async fn repo_stopped_skip(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    kind: ops::StoppedKind,
    agreed: Option<String>,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_stopped_skip(path, kind, agreed).await
}

#[tauri::command]
async fn repo_stopped_abort(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    kind: ops::StoppedKind,
    agreed: Option<String>,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_stopped_abort(path, kind, agreed).await
}

#[tauri::command]
async fn repo_kept(state: State<'_, Core>, path: String) -> Result<Vec<ops::Kept>, String> {
    state.repo_kept(path).await
}

#[tauri::command]
async fn repo_kept_delete(state: State<'_, Core>, path: String, id: String) -> Result<(), String> {
    state.repo_kept_delete(path, id).await
}

#[tauri::command]
async fn repo_kept_bring_back(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    id: String,
    to: String,
) -> Result<ops::BroughtBack, String> {
    state.of(profile.as_ref())?.repo_kept_bring_back(path, id, to).await
}

// ---- Phase 6 part 6c: external merge tool ----

#[tauri::command]
async fn open_in_merge_tool(state: State<'_, Core>, path: String, file: String) -> Result<String, String> {
    state.open_in_merge_tool(path, file).await
}

// ---- Phase 6 part 6d: file-level actions ----

#[tauri::command(async)]
fn open_file_in_editor(state: State<'_, Core>, path: String, file: String) -> Result<String, String> {
    state.open_file_in_editor(path, file)
}

#[tauri::command]
async fn open_in_diff_tool(
    state: State<'_, Core>,
    path: String,
    file: String,
    staged: bool,
) -> Result<String, String> {
    state.open_in_diff_tool(path, file, staged).await
}

// ---- Phase 3 part 4: cherry-pick + stash ----

#[tauri::command]
async fn repo_cherry_pick(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    oids: Vec<String>,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_cherry_pick(path, oids).await
}

#[tauri::command]
async fn repo_cherry_pick_continue(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_cherry_pick_continue(path).await
}

#[tauri::command]
async fn repo_cherry_pick_abort(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_cherry_pick_abort(path).await
}

// ---- Commit context menu: reset + revert ----

#[tauri::command]
async fn repo_reset(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    oid: String,
    mode: String,
) -> Result<(), String> {
    state.of(profile.as_ref())?.repo_reset(path, oid, mode).await
}

#[tauri::command]
async fn repo_revert(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    oid: String,
    mainline: Option<u32>,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_revert(path, oid, mainline).await
}

#[tauri::command]
async fn repo_merge(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    oid: String,
    ff_only: Option<bool>,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_merge(path, oid, ff_only).await
}

#[tauri::command]
async fn repo_rebase_onto(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    base: String,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_rebase_onto(path, base).await
}

#[tauri::command]
async fn repo_push_head_to(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    remote: String,
    branch: String,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_push_head_to(path, remote, branch).await
}

#[tauri::command(async)]
fn open_in_browser(url: String) -> Result<(), String> {
    external::open_in_browser(url)
}

#[tauri::command]
async fn repo_stash_list(
    state: State<'_, Core>,
    path: String,
) -> Result<Vec<ops::stash::StashEntry>, String> {
    state.repo_stash_list(path).await
}

#[tauri::command]
async fn repo_stash_push(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    message: Option<String>,
    untracked: bool,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_stash_push(path, message, untracked).await
}

#[tauri::command]
async fn repo_stash_apply(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    index: String,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_stash_apply(path, index).await
}

#[tauri::command]
async fn repo_stash_pop(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    index: String,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_stash_pop(path, index).await
}

#[tauri::command]
async fn repo_stash_drop(
    state: State<'_, Core>,
    path: String,
    index: String,
) -> Result<RemoteOpOutput, String> {
    state.repo_stash_drop(path, index).await
}

// ---- AI subsystem (Phase 3 part 5) ----

#[tauri::command]
fn ai_get_config(state: State<'_, Core>, profile: ProfileId) -> Result<ai::AiConfigView, String> {
    state.ai_get_config(profile)
}

#[tauri::command]
fn ai_save_provider(
    state: State<'_, Core>,
    profile: ProfileId,
    name: String,
    base_url: String,
    models: Vec<String>,
    default_model: Option<String>,
    api_key: Option<String>,
) -> Result<ai::AiConfigView, String> {
    state.ai_save_provider(profile, name, base_url, models, default_model, api_key)
}

#[tauri::command]
fn ai_delete_provider(
    state: State<'_, Core>,
    profile: ProfileId,
    name: String,
) -> Result<ai::AiConfigView, String> {
    state.ai_delete_provider(profile, name)
}

#[tauri::command]
fn ai_set_active(
    state: State<'_, Core>,
    profile: ProfileId,
    name: Option<String>,
) -> Result<ai::AiConfigView, String> {
    state.ai_set_active(profile, name)
}

#[tauri::command]
fn ai_set_instructions(
    state: State<'_, Core>,
    profile: ProfileId,
    instructions: String,
) -> Result<ai::AiConfigView, String> {
    state.ai_set_instructions(profile, instructions)
}

#[tauri::command]
fn ai_set_task_model(
    state: State<'_, Core>,
    profile: ProfileId,
    task: String,
    model: Option<String>,
) -> Result<ai::AiConfigView, String> {
    state.ai_set_task_model(profile, task, model)
}

#[tauri::command]
async fn ai_generate_commit_message(
    state: State<'_, Core>,
    profile: ProfileId,
    path: String,
    scope: String,
    draft: String,
) -> Result<String, String> {
    state.ai_generate_commit_message(profile, path, scope, draft).await
}

#[tauri::command]
async fn ai_explain_changes(
    state: State<'_, Core>,
    profile: ProfileId,
    path: String,
    target: String,
) -> Result<String, String> {
    state.ai_explain_changes(profile, path, target).await
}

#[tauri::command]
async fn ai_recompose_commit_message(
    state: State<'_, Core>,
    profile: ProfileId,
    path: String,
    oid: String,
) -> Result<String, String> {
    state.ai_recompose_commit_message(profile, path, oid).await
}

// ---- hosting integrations (Phase 5 parts 5c + 5l + 5n) ----

#[tauri::command]
async fn integrations_status(
    state: State<'_, Core>,
    profile: ProfileId,
    path: String,
) -> Result<hosting::IntegrationsStatus, String> {
    state.integrations_status(profile, path).await
}

#[tauri::command]
async fn github_connect(
    state: State<'_, Core>,
    profile: ProfileId,
    server: Option<String>,
    token: String,
) -> Result<String, String> {
    state.github_connect(profile, server, token).await
}

#[tauri::command]
fn github_disconnect(state: State<'_, Core>, profile: ProfileId) -> Result<(), String> {
    state.github_disconnect(profile)
}

#[tauri::command]
fn github_token_status(state: State<'_, Core>, profile: ProfileId) -> bool {
    state.github_token_status(profile)
}

#[tauri::command]
async fn gitlab_connect(
    state: State<'_, Core>,
    profile: ProfileId,
    server: Option<String>,
    token: String,
) -> Result<String, String> {
    state.gitlab_connect(profile, server, token).await
}

#[tauri::command]
fn gitlab_disconnect(state: State<'_, Core>, profile: ProfileId) -> Result<(), String> {
    state.gitlab_disconnect(profile)
}

#[tauri::command]
fn gitlab_token_status(state: State<'_, Core>, profile: ProfileId) -> bool {
    state.gitlab_token_status(profile)
}

#[tauri::command]
async fn bitbucket_connect(
    state: State<'_, Core>,
    profile: ProfileId,
    token: String,
) -> Result<String, String> {
    state.bitbucket_connect(profile, token).await
}

#[tauri::command]
fn bitbucket_disconnect(state: State<'_, Core>, profile: ProfileId) -> Result<(), String> {
    state.bitbucket_disconnect(profile)
}

#[tauri::command]
fn bitbucket_token_status(state: State<'_, Core>, profile: ProfileId) -> bool {
    state.bitbucket_token_status(profile)
}

#[tauri::command]
async fn azure_connect(
    state: State<'_, Core>,
    profile: ProfileId,
    organization: String,
    token: String,
) -> Result<String, String> {
    state.azure_connect(profile, organization, token).await
}

#[tauri::command]
fn azure_organization(state: State<'_, Core>, profile: ProfileId) -> Result<Option<String>, String> {
    state.azure_organization(profile)
}

#[tauri::command]
async fn azure_set_organization(
    state: State<'_, Core>,
    profile: ProfileId,
    organization: String,
) -> Result<(), String> {
    state.azure_set_organization(profile, organization).await
}

#[tauri::command]
fn azure_disconnect(state: State<'_, Core>, profile: ProfileId) -> Result<(), String> {
    state.azure_disconnect(profile)
}

#[tauri::command]
fn azure_token_status(state: State<'_, Core>, profile: ProfileId) -> bool {
    state.azure_token_status(profile)
}

#[tauri::command]
async fn codeberg_connect(
    state: State<'_, Core>,
    profile: ProfileId,
    token: String,
) -> Result<String, String> {
    state.codeberg_connect(profile, token).await
}

#[tauri::command]
fn codeberg_disconnect(state: State<'_, Core>, profile: ProfileId) -> Result<(), String> {
    state.codeberg_disconnect(profile)
}

#[tauri::command]
fn codeberg_token_status(state: State<'_, Core>, profile: ProfileId) -> bool {
    state.codeberg_token_status(profile)
}

// ---- Jira issue tracking (Phase 6 part 6j) ----

#[tauri::command]
fn jira_status(state: State<'_, Core>, profile: ProfileId) -> Result<trackers::JiraStatus, String> {
    state.jira_status(profile)
}

#[tauri::command]
async fn jira_connect(
    state: State<'_, Core>,
    profile: ProfileId,
    site_url: String,
    email: String,
    token: String,
) -> Result<String, String> {
    state.jira_connect(profile, site_url, email, token).await
}

#[tauri::command]
fn jira_disconnect(state: State<'_, Core>, profile: ProfileId) -> Result<(), String> {
    state.jira_disconnect(profile)
}

#[tauri::command]
fn jira_token_status(state: State<'_, Core>, profile: ProfileId) -> bool {
    state.jira_token_status(profile)
}

#[tauri::command]
async fn jira_list(
    state: State<'_, Core>,
    account: trackers::TrackerAccount,
    mine: bool,
    state_filter: Option<String>,
    project: Option<String>,
    text: Option<String>,
    limit: Option<u64>,
) -> Result<Vec<gud_integrations::TrackerIssue>, String> {
    state.jira_list(account, mine, state_filter, project, text, limit).await
}

#[tauri::command]
async fn jira_issue(
    state: State<'_, Core>,
    account: trackers::TrackerAccount,
    key: String,
) -> Result<gud_integrations::TrackerIssue, String> {
    state.jira_issue(account, key).await
}

#[tauri::command]
async fn jira_transitions(
    state: State<'_, Core>,
    account: trackers::TrackerAccount,
    key: String,
) -> Result<Vec<gud_integrations::StatusTransition>, String> {
    state.jira_transitions(account, key).await
}

#[tauri::command]
async fn jira_transition(
    state: State<'_, Core>,
    account: trackers::TrackerAccount,
    key: String,
    transition_id: String,
) -> Result<(), String> {
    state.jira_transition(account, key, transition_id).await
}

#[tauri::command]
async fn jira_list_comments(
    state: State<'_, Core>,
    account: trackers::TrackerAccount,
    key: String,
) -> Result<gud_integrations::Discussion, String> {
    state.jira_list_comments(account, key).await
}

#[tauri::command]
async fn jira_add_comment(
    state: State<'_, Core>,
    account: trackers::TrackerAccount,
    key: String,
    body: String,
) -> Result<gud_integrations::Comment, String> {
    state.jira_add_comment(account, key, body).await
}

// ---- Trello issue tracking (Phase 6 part 6k) ----

#[tauri::command]
fn trello_status(state: State<'_, Core>, profile: ProfileId) -> Result<trackers::TrelloStatus, String> {
    state.trello_status(profile)
}

#[tauri::command]
async fn trello_connect(
    state: State<'_, Core>,
    profile: ProfileId,
    api_key: String,
    token: String,
) -> Result<String, String> {
    state.trello_connect(profile, api_key, token).await
}

#[tauri::command]
fn trello_disconnect(state: State<'_, Core>, profile: ProfileId) -> Result<(), String> {
    state.trello_disconnect(profile)
}

#[tauri::command]
fn trello_token_status(state: State<'_, Core>, profile: ProfileId) -> bool {
    state.trello_token_status(profile)
}

#[tauri::command]
async fn trello_boards(
    state: State<'_, Core>,
    account: trackers::TrackerAccount,
) -> Result<Vec<gud_integrations::TrelloBoard>, String> {
    state.trello_boards(account).await
}

#[tauri::command]
async fn trello_list(
    state: State<'_, Core>,
    account: trackers::TrackerAccount,
    board: Option<String>,
    state_filter: Option<String>,
    text: Option<String>,
    limit: Option<u64>,
) -> Result<Vec<gud_integrations::TrackerIssue>, String> {
    state.trello_list(account, board, state_filter, text, limit).await
}

#[tauri::command]
async fn trello_issue(
    state: State<'_, Core>,
    account: trackers::TrackerAccount,
    key: String,
) -> Result<gud_integrations::TrackerIssue, String> {
    state.trello_issue(account, key).await
}

#[tauri::command]
async fn trello_lists(
    state: State<'_, Core>,
    account: trackers::TrackerAccount,
    key: String,
) -> Result<Vec<gud_integrations::StatusTransition>, String> {
    state.trello_lists(account, key).await
}

#[tauri::command]
async fn trello_move(
    state: State<'_, Core>,
    account: trackers::TrackerAccount,
    key: String,
    list_id: String,
) -> Result<(), String> {
    state.trello_move(account, key, list_id).await
}

#[tauri::command]
async fn trello_list_comments(
    state: State<'_, Core>,
    account: trackers::TrackerAccount,
    key: String,
) -> Result<gud_integrations::Discussion, String> {
    state.trello_list_comments(account, key).await
}

#[tauri::command]
async fn trello_add_comment(
    state: State<'_, Core>,
    account: trackers::TrackerAccount,
    key: String,
    body: String,
) -> Result<gud_integrations::Comment, String> {
    state.trello_add_comment(account, key, body).await
}

// ---- OAuth browser sign-in ----

#[tauri::command]
fn oauth_client_ids(state: State<'_, Core>, profile: ProfileId) -> Result<sign_in::OAuthClientIds, String> {
    state.oauth_client_ids(profile)
}

#[tauri::command]
fn oauth_set_client_id(
    state: State<'_, Core>,
    profile: ProfileId,
    provider: String,
    id: String,
) -> Result<(), String> {
    state.oauth_set_client_id(profile, provider, id)
}

#[tauri::command]
async fn oauth_login(
    state: State<'_, Core>,
    profile: ProfileId,
    provider: String,
) -> Result<Option<String>, String> {
    state.oauth_login(profile, provider).await
}

#[tauri::command]
fn oauth_cancel(state: State<'_, Core>) -> Result<(), String> {
    state.oauth_cancel()
}

// ---- Self-hosted servers (Phase 5 part 5n) ----

#[tauri::command]
fn hosting_servers(state: State<'_, Core>, profile: ProfileId) -> Result<sign_in::HostingServers, String> {
    state.hosting_servers(profile)
}

#[tauri::command]
fn hosting_set_server(
    state: State<'_, Core>,
    profile: ProfileId,
    provider: String,
    url: String,
) -> Result<(), String> {
    state.hosting_set_server(profile, provider, url)
}

#[tauri::command]
async fn list_account_repos(
    state: State<'_, Core>,
    profile: ProfileId,
    provider: String,
) -> Result<Vec<gud_integrations::AccountRepo>, String> {
    state.list_account_repos(profile, provider).await
}

#[tauri::command]
async fn repo_pulls(
    state: State<'_, Core>,
    host: hosting::Host,
    state_filter: String,
    limit: Option<u32>,
) -> Result<Vec<gud_integrations::PullRequest>, String> {
    state.repo_pulls(host, state_filter, limit).await
}

#[tauri::command]
async fn repo_pr(
    state: State<'_, Core>,
    host: hosting::Host,
    number: u64,
) -> Result<gud_integrations::PullRequest, String> {
    state.repo_pr(host, number).await
}

#[tauri::command]
async fn repo_pr_merge(
    state: State<'_, Core>,
    host: hosting::Host,
    number: u64,
    method: String,
    head: Option<String>,
) -> Result<gud_integrations::MergeOutcome, String> {
    state.repo_pr_merge(host, number, method, head).await
}

#[tauri::command]
async fn pull_targets(
    state: State<'_, Core>,
    profile: ProfileId,
    path: String,
    remote: String,
) -> Result<Option<pulls::PullTargets>, String> {
    state.pull_targets(profile, path, remote).await
}

#[tauri::command]
async fn pull_commits(
    state: State<'_, Core>,
    path: String,
    base: String,
    head: String,
) -> Result<pulls::PullCommits, String> {
    state.pull_commits(path, base, head).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // the fields of the dialog
async fn create_pull(
    state: State<'_, Core>,
    host: hosting::Host,
    repo: gud_integrations::RepoRef,
    head: String,
    base: String,
    title: String,
    body: String,
    draft: bool,
) -> Result<gud_integrations::PullRequest, String> {
    state.create_pull(host, repo, head, base, title, body, draft).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn ai_generate_pull_request(
    state: State<'_, Core>,
    profile: ProfileId,
    path: String,
    base: String,
    head: String,
    branch: String,
    into: String,
    draft: String,
) -> Result<String, String> {
    state.ai_generate_pull_request(profile, path, base, head, branch, into, draft).await
}

#[tauri::command]
async fn repo_pr_comments(
    state: State<'_, Core>,
    host: hosting::Host,
    number: u64,
) -> Result<gud_integrations::Discussion, String> {
    state.repo_pr_comments(host, number).await
}

#[tauri::command]
async fn repo_pr_comment(
    state: State<'_, Core>,
    host: hosting::Host,
    number: u64,
    body: String,
) -> Result<gud_integrations::Comment, String> {
    state.repo_pr_comment(host, number, body).await
}

#[tauri::command]
async fn repo_pr_reviews(
    state: State<'_, Core>,
    host: hosting::Host,
    number: u64,
) -> Result<Vec<gud_integrations::Review>, String> {
    state.repo_pr_reviews(host, number).await
}

#[tauri::command]
async fn repo_pr_review(
    state: State<'_, Core>,
    host: hosting::Host,
    number: u64,
    review_state: String,
    body: String,
    head: Option<String>,
) -> Result<gud_integrations::Review, String> {
    state.repo_pr_review(host, number, review_state, body, head).await
}

#[tauri::command]
async fn repo_pr_stack(
    state: State<'_, Core>,
    host: hosting::Host,
    number: u64,
) -> Result<gud_integrations::PrStack, String> {
    state.repo_pr_stack(host, number).await
}

// ---- Focus View (part 6g) ----

#[tauri::command]
async fn focus_prs(
    state: State<'_, Core>,
    profile: ProfileId,
    paths: Vec<String>,
    state_filter: String,
    limit: Option<u32>,
) -> Result<pulls::FocusFeed, String> {
    state.focus_prs(profile, paths, state_filter, limit).await
}

#[tauri::command]
async fn repo_issues(
    state: State<'_, Core>,
    host: hosting::Host,
    state_filter: String,
    limit: Option<u32>,
) -> Result<Vec<gud_integrations::Issue>, String> {
    state.repo_issues(host, state_filter, limit).await
}

#[tauri::command]
async fn repo_issue_comments(
    state: State<'_, Core>,
    host: hosting::Host,
    number: u64,
) -> Result<gud_integrations::Discussion, String> {
    state.repo_issue_comments(host, number).await
}

#[tauri::command]
async fn repo_issue_comment(
    state: State<'_, Core>,
    host: hosting::Host,
    number: u64,
    body: String,
) -> Result<gud_integrations::Comment, String> {
    state.repo_issue_comment(host, number, body).await
}

// ---- worktrees (Phase 3 part 6) ----

#[tauri::command]
async fn repo_worktree_add(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    dir: String,
    branch: Option<String>,
    base: Option<String>,
    detach: bool,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_worktree_add(path, dir, branch, base, detach).await
}

#[tauri::command]
async fn repo_worktree_remove(
    state: State<'_, Core>,
    path: String,
    dir: String,
    force: bool,
) -> Result<RemoteOpOutput, String> {
    state.repo_worktree_remove(path, dir, force).await
}

#[tauri::command]
async fn repo_worktree_prune(state: State<'_, Core>, path: String) -> Result<RemoteOpOutput, String> {
    state.repo_worktree_prune(path).await
}

// ---- tags (Phase 3 part 7) ----

#[tauri::command]
async fn repo_tag_create(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    name: String,
    target: Option<String>,
    message: Option<String>,
    force: bool,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_tag_create(path, name, target, message, force).await
}

#[tauri::command]
async fn repo_tag_delete(
    state: State<'_, Core>,
    path: String,
    name: String,
) -> Result<RemoteOpOutput, String> {
    state.repo_tag_delete(path, name).await
}

#[tauri::command]
async fn repo_push_tags(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    remote: Option<String>,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_push_tags(path, remote).await
}

// ---- reflog (Phase 3 part 8) ----

#[tauri::command]
async fn repo_reflog(
    state: State<'_, Core>,
    path: String,
    target: Option<String>,
) -> Result<Vec<ops::reflog::ReflogEntry>, String> {
    state.repo_reflog(path, target).await
}

// ---- submodules (Phase 3 part 9) ----

#[tauri::command]
async fn repo_submodules(
    state: State<'_, Core>,
    path: String,
) -> Result<Vec<ops::submodule::SubmoduleInfo>, String> {
    state.repo_submodules(path).await
}

#[tauri::command]
async fn repo_submodule_update(
    state: State<'_, Core>,
    profile: Option<ProfileId>,
    path: String,
    submodule: Option<String>,
    init: bool,
    remote: bool,
    force: bool,
) -> Result<RemoteOpOutput, String> {
    state.of(profile.as_ref())?.repo_submodule_update(path, submodule, init, remote, force).await
}

// ---- terminals ----

#[tauri::command]
fn terminal_open(
    state: State<'_, Core>,
    path: Option<String>,
    repo: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<String, String> {
    let events = state.events().clone();
    let options = TerminalOptions { path, repo, cols, rows };
    state.terminal_open(options, move |id, event| events.send(event.into_event(id)))
}

// Not `async`, like the two below: what is typed has to arrive in order.
#[tauri::command]
fn terminal_write(state: State<'_, Core>, id: String, data: String) -> Result<(), String> {
    state.terminal_write(&id, data.as_bytes())
}

#[tauri::command]
fn terminal_resize(state: State<'_, Core>, id: String, cols: u16, rows: u16) -> Result<(), String> {
    state.terminal_resize(&id, cols, rows)
}

#[tauri::command]
fn terminal_close(state: State<'_, Core>, id: String) -> Result<(), String> {
    state.terminal_close(&id)
}

thread_local! {
    /// Stays on the main thread, which its window belongs to. Commands that are
    /// not `async` run there as well.
    static INSTANCE: OnceCell<Instance> = const { OnceCell::new() };
}

/// Only on the main thread; elsewhere there is none.
fn with_instance(act: impl FnOnce(&Instance)) {
    INSTANCE.with(|instance| instance.get().map_or((), act));
}

/// From now on, further starts wait until this GitGud has ended.
fn leave_instance() {
    with_instance(Instance::leave);
}

fn main() {
    problems::note_panics();
    let incoming = launch::incoming();
    let reopened = handover::is_reopened();
    let mut args = std::env::args_os().collect();
    let forced = interface::take_forced(&mut args);
    let opened = args.iter().skip(1).cloned().collect();
    let folder = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from));
    let folder = folder.unwrap_or_default();
    lifecycle::name_for_the_taskbar(&folder);
    // Before anything of the user is read: there may be a GitGud already.
    let (instance, ready) = match incoming.map(launch::take_over) {
        Some((instance, ready)) => (instance, Some(ready)),
        None => match lifecycle::only_one(args, std::env::current_dir().unwrap_or_default()) {
            Ok(instance) => {
                launch::interface(forced, &instance, &folder, reopened);
                (instance, None)
            }
            Err(code) => std::process::exit(code),
        },
    };
    // One runtime for Tauri and the core, before Tauri makes its own.
    let runtime = tokio::runtime::Runtime::new().expect("error while starting the runtime");
    tauri::async_runtime::set(runtime.handle().clone());
    let sink = Arc::new(TauriSink::default());
    let core = Core::new(CoreOptions {
        events: sink.clone(),
        runtime: runtime.handle().clone(),
        helpers: folder.clone(),
        version: env!("CARGO_PKG_VERSION"),
        interface: Interface::Web,
        opened,
    });
    updating::clear_leftovers();
    let (loading, crashed, starting) = (core.clone(), core.clone(), core.clone());
    let ready = Mutex::new(ready);
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        // Also when the page is loaded again.
        .on_page_load(move |_, load| {
            match load.event() {
                PageLoadEvent::Started => loading.interface_left(),
                // The window is in sight by now.
                PageLoadEvent::Finished => {
                    let ready = ready.lock().ok().and_then(|mut ready| ready.take());
                    ready.into_iter().for_each(|ready| with_instance(|instance| ready.tell(instance)));
                }
            }
        })
        .manage(core.clone())
        .invoke_handler(tauri::generate_handler![
            list_profiles,
            create_profile,
            update_profile,
            delete_profile,
            switch_profile,
            set_session,
            ui_state_all,
            ui_state_set,
            ui_state_import,
            list_repos,
            clone_dir,
            clone_repo,
            cancel_clone,
            list_account_repos,
            discard_files,
            add_remote,
            set_remote_url,
            remove_remote,
            delete_remote_branch,
            commits_only_on,
            list_recent,
            remove_recent,
            list_favorites,
            add_favorite,
            remove_favorite,
            reorder_favorites,
            resolve_editor,
            open_externally,
            open_in_browser,
            open_in_merge_tool,
            open_file_in_editor,
            open_in_diff_tool,
            take_pending_open,
            get_settings,
            take_damaged_settings,
            set_ui_settings,
            list_shells,
            check_for_updates,
            download_update,
            install_update,
            interface_state,
            terminals_at_work,
            answer_offer,
            switch_interface,
            about,
            note_problem,
            recent_problems,
            open_problem_log,
            pick_folder,
            open_repo,
            close_repo,
            repo_status,
            repo_files,
            repo_overview,
            repo_lists,
            repo_graph,
            gravatar_url,
            repo_diff,
            repo_diff_hunks,
            working_file_sides,
            commit_file_sides,
            commit_details,
            commit_message,
            repo_blame,
            stage_hunk,
            unstage_hunk,
            stage_files,
            unstage_files,
            apply_patch,
            pick_file,
            commit,
            create_branch,
            delete_branch,
            checkout_branch,
            rename_branch,
            set_upstream,
            fetch_remote,
            fetch_in_background,
            pull_repo,
            push_repo,
            repo_push_head_to,
            prompt_pending,
            prompt_answer,
            prompt_cancel,
            forget_credential,
            repo_rebase_start,
            repo_rebase_onto,
            repo_rebase_continue,
            repo_rebase_abort,
            rebase_todo_pending,
            rebase_todo_apply,
            rebase_todo_cancel,
            editor_pending,
            editor_apply,
            editor_cancel,
            repo_conflicts,
            repo_resolve_conflict,
            repo_to_merge,
            repo_stopped,
            repo_stopped_continue,
            repo_stopped_loses,
            repo_stopped_skip,
            repo_stopped_abort,
            repo_kept,
            repo_kept_delete,
            repo_kept_bring_back,
            repo_cherry_pick,
            repo_cherry_pick_continue,
            repo_cherry_pick_abort,
            repo_reset,
            repo_revert,
            repo_merge,
            repo_stash_list,
            repo_stash_push,
            repo_stash_apply,
            repo_stash_pop,
            repo_stash_drop,
            ai_get_config,
            ai_save_provider,
            ai_delete_provider,
            ai_set_active,
            ai_set_instructions,
            ai_set_task_model,
            ai_generate_commit_message,
            ai_explain_changes,
            ai_recompose_commit_message,
            integrations_status,
            github_connect,
            github_disconnect,
            github_token_status,
            gitlab_connect,
            gitlab_disconnect,
            gitlab_token_status,
            bitbucket_connect,
            bitbucket_disconnect,
            bitbucket_token_status,
            azure_connect,
            azure_disconnect,
            azure_token_status,
            azure_organization,
            azure_set_organization,
            codeberg_connect,
            codeberg_disconnect,
            codeberg_token_status,
            jira_status,
            jira_connect,
            jira_disconnect,
            jira_token_status,
            jira_list,
            jira_issue,
            jira_transitions,
            jira_transition,
            jira_list_comments,
            jira_add_comment,
            trello_status,
            trello_connect,
            trello_disconnect,
            trello_token_status,
            trello_boards,
            trello_list,
            trello_issue,
            trello_lists,
            trello_move,
            trello_list_comments,
            trello_add_comment,
            oauth_client_ids,
            oauth_set_client_id,
            oauth_login,
            oauth_cancel,
            hosting_servers,
            hosting_set_server,
            repo_pulls,
            repo_pr,
            repo_pr_merge,
            pull_targets,
            pull_commits,
            create_pull,
            ai_generate_pull_request,
            repo_pr_comments,
            repo_pr_comment,
            repo_pr_reviews,
            repo_pr_review,
            repo_pr_stack,
            focus_prs,
            repo_issues,
            repo_issue_comments,
            repo_issue_comment,
            repo_worktree_add,
            repo_worktree_remove,
            repo_worktree_prune,
            repo_tag_create,
            repo_tag_delete,
            repo_push_tags,
            repo_reflog,
            repo_submodules,
            repo_submodule_update,
            terminal_open,
            terminal_write,
            terminal_resize,
            terminal_close
        ])
        .setup(move |app| {
            sink.connect(app.handle());
            let window = webview::open(app.handle())?;
            app.manage(window_state::restore(&window));
            webview::watch(&window, move || crashed.interface_left());

            if !folder.as_os_str().is_empty() {
                links::register(&folder);
            }
            tauri::async_runtime::block_on(starting.start(starting.handler()))?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building GitGud");

    let (window, opening) = (app.handle().clone(), core.clone());
    instance.on_start(move |targets| {
        opening.open(targets);
        // Whoever starts GitGud again wants to see it. At the first call there
        // is no window yet.
        if let Some(window) = window.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    });
    INSTANCE.with(|here| here.set(instance).map_err(drop)).expect("only set here");

    // Cleanup on every exit path. `RunEvent::Exit` fires when the
    // event loop ends (window close / app exit); empirically the code after
    // `run` did NOT execute on window close, so the callback is primary and
    // the rest is belt-and-braces (a second time is a no-op).
    let ending = core.clone();
    app.run(move |_, event| {
        if is_closing(&event) {
            leave_instance();
        }
        if let RunEvent::Exit = event {
            eprintln!("GitGud: event loop exiting; clearing port file");
            ending.shutdown();
        }
    });
    core.shutdown();
    runtime.shutdown_background(); // dropping it would wait for what still runs
}

/// Whether nobody will see any more what further starts ask for. Messages, such
/// as theirs, are handled until the window and WebView2 are gone, and only then
/// comes `ExitRequested`. So the wish to close the only window counts already;
/// nothing in GitGud refuses it.
fn is_closing(event: &RunEvent) -> bool {
    matches!(
        event,
        RunEvent::WindowEvent { event: WindowEvent::CloseRequested { .. }, .. }
            | RunEvent::ExitRequested { .. }
    )
}

#[cfg(test)]
mod tests {
    use tauri::test::{mock_builder, mock_context, noop_assets};
    use tauri::WebviewWindowBuilder;

    use super::*;

    #[test]
    fn closing_begins_before_the_window_goes() {
        let app = mock_builder().build(mock_context(noop_assets())).unwrap();
        WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (all, mut rounds) = (seen.clone(), 0);
        app.run(move |app, event| match event {
            RunEvent::Ready => app.get_webview_window("main").unwrap().close().unwrap(),
            RunEvent::MainEventsCleared => {
                rounds += 1; // one takes a second
                assert!(rounds < 20 && !is_closing(&event), "it does not end");
            }
            _ => all.lock().unwrap().push((is_closing(&event), format!("{event:?}"))),
        });
        let seen = seen.lock().unwrap();
        let (closing, events): (Vec<_>, Vec<_>) = seen.iter().cloned().unzip();
        assert!(events[0].contains("CloseRequested") && events[1].contains("ExitRequested"), "{events:?}");
        assert_eq!(closing[..2], [true; 2], "{events:?}");
    }
}
