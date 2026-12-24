//! GitGud desktop app — Tauri 2 shell.
//!
//! Thin glue only: Tauri commands + the helper socket service. All real
//! logic lives in the UI-agnostic `gud-*` crates (a
//! native-UI frontend can replace this shell without touching the core).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commit_commands;
mod profile_commands;
mod pull_commands;
mod repo_commands;
mod sink;
mod updating;
mod webview;
mod window_state;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use gud_app::editor::{self, EditorHub};
use gud_app::prompts::{self, PromptHub};
use gud_app::rebase::{self, RebaseHub};
use gud_app::{problems, uri, Event, EventSink};
use gud_git::ops;
use gud_integrations::{
    GitHubAdapter, HostingAdapter, IssueState, IssueTrackerAdapter, MergeMethod, PrState,
};
use gud_ipc::{protocol, DomainHandler, Response, SocketService};
use gud_store::{Profiles, Settings, UiSettings};
use gud_terminal::{Output, PtySession, ShellCandidate, SpawnOpts};
use md5::{Digest as _, Md5};
use serde::Serialize;
use serde_json::{json, Value};
use sink::TauriSink;
use tauri::{AppHandle, Manager, State};

struct AppInner {
    /// Tells the interface what it did not ask for.
    events: Arc<dyn EventSink>,
    profiles: Mutex<Profiles>,
    /// Settings of the active profile.
    settings: Mutex<Settings>,
    executor: gud_git::GitExecutor,
    /// Kept alive for the process lifetime; the port file is cleared on exit.
    ipc: Mutex<Option<SocketService>>,
    /// Credential-prompt bridge (ask_pass domain ↔ UI), Phase 2.
    hub: Arc<PromptHub>,
    /// Rebase todo-editor bridge (seq_editor domain ↔ UI), Phase 3.
    rebase_hub: Arc<RebaseHub>,
    /// Commit-message editor bridge (editor domain ↔ UI), Phase 3 part 2.
    editor_hub: Arc<EditorHub>,
    /// FS watchers, one per open repo (Phase 4 part 1; multi-repo since
    /// part 3). `open_repo` inserts (skipping a live watcher for
    /// the same path); `close_repo` removes — dropping the entry stops the
    /// watcher, same mechanism as the old single-slot replace.
    watcher: Mutex<HashMap<PathBuf, gud_watch::FsWatcher>>,
    /// Live PTY terminal sessions keyed by frontend-assigned id
    /// (Phase 4 part 2), each paired with the repo path it was
    /// opened for (part 3) so `close_repo` can kill a repo's shells. The
    /// emitter thread for a session holds its own `Arc`, so a
    /// replaced/closed session is fully released once its emitter sees EOF.
    terms: Mutex<HashMap<String, (PathBuf, Arc<PtySession>)>>,
    /// Repo path from a first-launch argument (`gitgud://…` URI or plain
    /// directory), resolved in `setup` and pulled once by the frontend at
    /// boot. Emitting an event during setup would race the
    /// webview's listener registration; the pull pattern has no race.
    pending_open: Mutex<Option<String>>,
    /// Clones in progress, by the id the interface gave them.
    clones: Mutex<HashMap<String, tokio::sync::oneshot::Sender<()>>>,
    /// Stops the browser sign-in in progress, also by being replaced.
    sign_in: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    /// One command at a time talks to a repository's remotes: two would
    /// fight over the same refs, and the one the user asked for could fail.
    remote_turns: Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
}

impl AppInner {
    fn remote_turns(&self, path: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut turns = self.remote_turns.lock().unwrap_or_else(|e| e.into_inner());
        turns.entry(PathBuf::from(path)).or_default().clone()
    }

    /// Waits for the repository's turn; dropping the guard ends it.
    async fn remote_turn(&self, path: &str) -> tokio::sync::OwnedMutexGuard<()> {
        self.remote_turns(path).lock_owned().await
    }
}

/// Composite socket handler: routes by domain (the service takes a single
/// handler). `cli` = the `gud` CLI, `ask_pass` = credential prompts,
/// `seq_editor` = rebase todo edits, `editor` = commit messages.
struct AppHandler {
    cli: CliHandler,
    askpass: prompts::AskPassHandler,
    seqeditor: rebase::SeqEditorHandler,
    editor: editor::EditorHandler,
}

impl DomainHandler for AppHandler {
    async fn handle(&self, domain: &str, request: Value) -> Response {
        match domain {
            protocol::DOMAIN_CLI => self.cli.handle(domain, request).await,
            protocol::DOMAIN_ASK_PASS => self.askpass.handle(domain, request).await,
            protocol::DOMAIN_SEQ_EDITOR => self.seqeditor.handle(domain, request).await,
            protocol::DOMAIN_EDITOR => self.editor.handle(domain, request).await,
            other => Response::err(format!("domain not allowed: {other}")),
        }
    }
}

/// Locate a helper binary next to this executable (dev: workspace target
/// dir; packaged: beside the app binary). `None` disables the wiring —
/// the corresponding git flow then fails fast instead of hanging on a
/// terminal prompt.
fn resolve_helper_bin(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let name = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    let candidate = dir.join(&name);
    if candidate.exists() {
        return Some(candidate);
    }
    // Packaged Windows (NSIS): the bundler installs `bundle.resources` into
    // `$INSTDIR\resources`, not beside the exe.
    let in_resources = dir.join("resources").join(&name);
    in_resources.exists().then_some(in_resources)
}

fn resolve_askpass_bin() -> Option<PathBuf> {
    resolve_helper_bin("gud-askpass")
}

fn resolve_seqeditor_bin() -> Option<PathBuf> {
    resolve_helper_bin("gud-seqeditor")
}

fn resolve_editor_bin() -> Option<PathBuf> {
    resolve_helper_bin("gud-editor")
}

/// Socket-service handler for the `cli` domain (the `gud` CLI talks to the
/// app through it). Phase 0: ping + open_repo (forwarded to the frontend as
/// an event). The full command surface grows in Phase 1+.
struct CliHandler {
    events: Arc<dyn EventSink>,
}

impl DomainHandler for CliHandler {
    async fn handle(&self, domain: &str, request: Value) -> Response {
        if domain != protocol::DOMAIN_CLI {
            return Response::err(format!("domain not allowed: {domain}"));
        }
        match request.get("type").and_then(|t| t.as_str()) {
            Some("ping") => Response::ok(json!({ "pong": true })),
            Some("open_repo") => {
                let path = request.get("path").and_then(|p| p.as_str()).unwrap_or_default();
                if path.is_empty() {
                    return Response::err("missing path");
                }
                self.events.send(Event::OpenRepo { path: path.into() });
                Response::ok(json!({ "opened": path }))
            }
            other => Response::err(format!("unsupported request type: {other:?}")),
        }
    }
}

/// Take the repo path from a first-launch argument: a
/// `gitgud://repo/…` URI or a plain directory, resolved in `setup`. The
/// frontend pulls this once at boot; taking leaves `None` behind so it is
/// a one-shot.
#[tauri::command]
fn take_pending_open(state: State<'_, AppInner>) -> Option<String> {
    state.pending_open.lock().ok().and_then(|mut pending| pending.take())
}

/// Recently opened repos, most recent first (repo management view, part 3).
#[tauri::command]
fn list_recent(state: State<'_, AppInner>) -> Result<Vec<String>, String> {
    let s = state.settings.lock().map_err(|e| e.to_string())?;
    Ok(s.recent_repos.iter().map(|p| p.display().to_string()).collect())
}

/// Drop one repo from the recent list (repo management view, part 3).
#[tauri::command]
fn remove_recent(state: State<'_, AppInner>, path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    s.recent_repos.retain(|x| *x != p);
    s.save().map_err(|e| e.to_string())
}

/// Starred repos, most recently favorited first.
#[tauri::command]
fn list_favorites(state: State<'_, AppInner>) -> Result<Vec<String>, String> {
    let s = state.settings.lock().map_err(|e| e.to_string())?;
    Ok(s.favorite_repos.iter().map(|p| p.display().to_string()).collect())
}

/// Star a repo (dedup, moves to front).
#[tauri::command]
fn add_favorite(state: State<'_, AppInner>, path: String) -> Result<(), String> {
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    s.add_favorite(PathBuf::from(path));
    s.save().map_err(|e| e.to_string())
}

/// Unstar a repo (no-op when not favorited).
#[tauri::command]
fn remove_favorite(state: State<'_, AppInner>, path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    s.remove_favorite(&p);
    s.save().map_err(|e| e.to_string())
}

/// Replace the favorites order wholesale (drag-reorder): the
/// frontend sends the full new order; the command is the single persistence
/// path (same replace-wholesale shape as `set_ui_settings`).
#[tauri::command]
fn reorder_favorites(state: State<'_, AppInner>, order: Vec<String>) -> Result<(), String> {
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    s.favorite_repos = order.iter().map(PathBuf::from).collect();
    s.save().map_err(|e| e.to_string())
}

// ---- external tools (part 4c-ii) ----

/// What the repo header's ⋯ menu can launch for a repo.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum ExternalTarget {
    Editor,
    Terminal,
    Explorer,
}

/// The external editor in effect right now: the user's override when set,
/// else VS Code's `code` when on PATH. `None` = nothing usable — the ⋯ menu
/// disables the editor item and points at Settings → General.
#[tauri::command]
fn resolve_editor(state: State<'_, AppInner>) -> Result<Option<String>, String> {
    let s = state.settings.lock().map_err(|e| e.to_string())?;
    match s.ui.external_editor.as_deref() {
        Some(p) if !p.trim().is_empty() => Ok(Some(p.to_string())),
        _ if gud_terminal::on_path("code") => Ok(Some("code".to_string())),
        _ => Ok(None),
    }
}

/// Launch an external program for a repo: `editor`, `terminal` or
/// `explorer`. Fire-and-forget — the spawned program owns its window; we
/// only report whether the spawn itself failed. `editor_profile`
/// names a saved named-editor profile for the `editor` target; its program
/// replaces the default resolution. Runs off the UI thread: Windows
/// may first ask the user whether the program may start.
#[tauri::command(async)]
fn open_externally(
    state: State<'_, AppInner>,
    path: String,
    what: ExternalTarget,
    editor_profile: Option<String>,
) -> Result<(), String> {
    let repo = PathBuf::from(&path);
    if !repo.is_dir() {
        return Err(format!("not a directory: {path}"));
    }
    let (shell_override, editor_override) = {
        let s = state.settings.lock().map_err(|e| e.to_string())?;
        (s.ui.terminal_shell.clone(), s.ui.external_editor.clone())
    };
    match what {
        ExternalTarget::Editor => {
            let named = editor_profile.as_deref().map(str::trim).filter(|n| !n.is_empty());
            let editor = match named {
                Some(name) => {
                    let s = state.settings.lock().map_err(|e| e.to_string())?;
                    s.ui.editor_profiles
                        .iter()
                        .find(|p| p.name == name)
                        .map(|p| p.program.clone())
                        .ok_or_else(|| {
                            format!(
                                "named editor '{name}' not found — edit the \
                                 profiles in Settings → General"
                            )
                        })?
                }
                None => editor_override
                    .filter(|p| !p.trim().is_empty())
                    .or_else(|| gud_terminal::on_path("code").then(|| "code".to_string()))
                    .ok_or_else(|| {
                        "No external editor found: set one in Settings → General \
                         (or install VS Code)."
                            .to_string()
                    })?,
            };
            spawn_external_editor(&editor, &repo)
        }
        ExternalTarget::Terminal => {
            // Override → Windows Terminal → Command Prompt.
            #[cfg(windows)]
            let shell = shell_override
                .filter(|p| !p.trim().is_empty())
                .or_else(|| gud_terminal::on_path("wt.exe").then(|| "wt.exe".to_string()))
                .unwrap_or_else(|| "cmd.exe".to_string());
            #[cfg(not(windows))]
            let shell = shell_override
                .filter(|p| !p.trim().is_empty())
                .unwrap_or_else(|| std::env::var("SHELL").unwrap_or_else(|_| "sh".to_string()));
            spawn_external_terminal(&shell, &repo)
        }
        ExternalTarget::Explorer => {
            gud_terminal::open_folder(&repo).map_err(|e| format!("cannot open the folder: {e}"))
        }
    }
}

fn spawn_external_editor(editor: &str, path: &std::path::Path) -> Result<(), String> {
    gud_terminal::open_in_editor(editor, path).map_err(|e| format!("failed to launch {editor}: {e}"))
}

fn spawn_external_terminal(shell: &str, path: &std::path::Path) -> Result<(), String> {
    gud_terminal::open_terminal(shell, path).map_err(|e| format!("failed to launch {shell}: {e}"))
}

// ---- settings UI (Phase 4 part 4) ----

/// Whole settings snapshot; the frontend reads `ui` from it. Cloned under
/// the lock so the borrow never escapes.
#[tauri::command]
fn get_settings(state: State<'_, AppInner>) -> Result<Settings, String> {
    let s = state.settings.lock().map_err(|e| e.to_string())?;
    Ok(s.clone())
}

/// Replace the `ui` subset wholesale. The settings view is the only mutator
/// of `ui` (ai_* / add_recent touch their own fields), so a
/// whole-struct replace has no lost-update window.
#[tauri::command]
fn set_ui_settings(state: State<'_, AppInner>, ui: UiSettings) -> Result<(), String> {
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    s.ui = ui;
    s.save().map_err(|e| e.to_string())
}

/// Shell-picker data: what "Auto" resolves to now, plus the candidate list.
#[tauri::command]
fn list_shells() -> Result<ShellList, String> {
    Ok(ShellList { default: gud_terminal::default_shell(), candidates: gud_terminal::shell_candidates() })
}

#[derive(Serialize)]
struct ShellList {
    default: Option<String>,
    candidates: Vec<ShellCandidate>,
}

// ---- updates and problems ----

#[tauri::command]
async fn about(state: State<'_, AppInner>) -> Result<updating::About, String> {
    Ok(updating::about(&state.executor).await)
}

#[tauri::command]
async fn check_for_updates(app: AppHandle) -> Result<updating::UpdateInfo, String> {
    updating::check(&app).await
}

#[tauri::command]
async fn download_update(
    state: State<'_, AppInner>,
    app: AppHandle,
    ready: State<'_, updating::Ready>,
) -> Result<String, String> {
    updating::download(&app, &*state.events, &ready).await
}

#[tauri::command]
fn install_update(ready: State<'_, updating::Ready>) -> Result<(), String> {
    updating::install(&ready)
}

/// Notes a problem the page noticed.
#[tauri::command]
fn note_problem(text: String) {
    problems::note(&text.chars().take(2000).collect::<String>());
}

/// The latest noted problems, for a bug report.
#[tauri::command]
fn recent_problems() -> String {
    problems::recent(4000)
}

#[tauri::command]
fn open_problem_log() -> Result<(), String> {
    let folder = problems::folder();
    std::fs::create_dir_all(&folder)
        .and_then(|()| gud_terminal::open_folder(&folder))
        .map_err(|e| format!("cannot open {}: {e}", folder.display()))
}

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

#[derive(Serialize)]
struct RepoSummary {
    path: String,
    report: ops::StatusReport,
}

#[tauri::command]
async fn open_repo(
    state: State<'_, AppInner>,
    path: String,
    // `false` when restoring tabs: that must not reorder the recent list.
    remember: Option<bool>,
) -> Result<RepoSummary, String> {
    let p = repo_commands::repo_root(&state, &repo_commands::normalize(&path)).await?;
    let path = p.display().to_string();
    let report = ops::status::status(&state.executor, &p).await.map_err(|e| e.to_string())?;
    if remember.unwrap_or(true) {
        let mut s = state.settings.lock().map_err(|e| e.to_string())?;
        s.add_recent(p.clone());
        let _ = s.save();
    }
    // Phase 4 part 1: live status. Watch the working tree; once
    // quiet, emit gud://fs-changed so the frontend refreshes. Best-effort:
    // a watch failure only disables live refresh, never fails opening.
    // Part 3: one watcher per open repo, keyed by path.
    {
        let mut w = state.watcher.lock().map_err(|e| e.to_string())?;
        if !w.contains_key(&p) {
            let (events, emit_path) = (state.events.clone(), path.clone());
            match gud_watch::spawn(p.clone(), gud_watch::DEFAULT_QUIET, move || {
                events.send(Event::FsChanged { path: emit_path.clone() });
            }) {
                Ok(watcher) => {
                    w.insert(p.clone(), watcher);
                }
                Err(e) => eprintln!("GitGud: FS watch failed for {path}; live refresh disabled: {e}"),
            }
        }
    }
    Ok(RepoSummary { path, report })
}

/// Close a repo tab (Phase 4 part 3): stop its FS watcher and kill
/// any terminal sessions opened for it. Idempotent — closing an unwatched /
/// terminal-less path is a no-op.
#[tauri::command]
fn close_repo(state: State<'_, AppInner>, path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    {
        let mut w = state.watcher.lock().map_err(|e| e.to_string())?;
        w.remove(&p); // dropping the entry stops the watcher
    }
    {
        let mut terms = state.terms.lock().map_err(|e| e.to_string())?;
        let doomed: Vec<String> =
            terms.iter().filter(|(_, (repo, _))| **repo == p).map(|(id, _)| id.clone()).collect();
        for id in doomed {
            if let Some((_, session)) = terms.remove(&id) {
                let _ = session.kill(); // emitter sees EOF and cleans up
            }
        }
    }
    Ok(())
}

#[tauri::command]
async fn repo_status(state: State<'_, AppInner>, path: String) -> Result<ops::StatusReport, String> {
    ops::status::status(&state.executor, std::path::Path::new(&path)).await.map_err(|e| e.to_string())
}

// ---- Phase 1: graph feed, staging, branches, remotes ----

#[tauri::command]
async fn repo_graph(
    state: State<'_, AppInner>,
    path: String,
    limit: Option<u32>,
    exclude: Option<Vec<String>>,
) -> Result<ops::GraphFeed, String> {
    ops::graph::graph(
        &state.executor,
        std::path::Path::new(&path),
        limit.map(|l| l as usize),
        &exclude.unwrap_or_default(),
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn stage_files(state: State<'_, AppInner>, path: String, paths: Vec<String>) -> Result<(), String> {
    ops::staging::stage(&state.executor, std::path::Path::new(&path), &paths)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn unstage_files(state: State<'_, AppInner>, path: String, paths: Vec<String>) -> Result<(), String> {
    ops::staging::unstage(&state.executor, std::path::Path::new(&path), &paths)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Throw away unstaged changes: `tracked` files are restored, `untracked`
/// ones deleted.
#[tauri::command]
async fn discard_files(
    state: State<'_, AppInner>,
    path: String,
    tracked: Vec<String>,
    untracked: Vec<String>,
) -> Result<(), String> {
    ops::staging::discard(&state.executor, std::path::Path::new(&path), &tracked, &untracked)
        .await
        .map_err(|e| e.to_string())
}

/// `git apply <file>` onto the working tree (sidebar branch menu's
/// "Apply patch…"); git's combined output goes to the UI.
#[tauri::command]
async fn apply_patch(
    state: State<'_, AppInner>,
    path: String,
    patch_path: String,
) -> Result<RemoteOpOutput, String> {
    let run = ops::staging::apply_patch_file(&state.executor, std::path::Path::new(&path), &patch_path)
        .await
        .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

#[tauri::command]
async fn commit(
    state: State<'_, AppInner>,
    path: String,
    message: String,
    amend: Option<bool>,
    sign_off: Option<bool>,
    message_only: Option<bool>,
    expected_head: Option<String>,
) -> Result<(), String> {
    let opts = ops::CommitOptions {
        amend: amend.unwrap_or(false),
        sign_off: sign_off.unwrap_or(false),
        allow_empty: false,
        message_only: message_only.unwrap_or(false),
        expected_head,
    };
    ops::staging::commit(&state.executor, std::path::Path::new(&path), &message, &opts)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn list_branches(state: State<'_, AppInner>, path: String) -> Result<Vec<ops::BranchInfo>, String> {
    ops::branch::branches(&state.executor, std::path::Path::new(&path)).await.map_err(|e| e.to_string())
}

/// Gravatar URL for a commit author (Phase 7d): MD5 of the
/// trimmed, lowercased email — the Gravatar spec's identifier. `d=404` keeps
/// unregistered authors image-less (the graph keeps its lane node); `s=40`
/// covers the ~22px node at 2x. Empty/whitespace email → empty string (the
/// frontend draws the plain lane node).
#[tauri::command]
fn gravatar_url(email: String) -> String {
    let email = email.trim().to_lowercase();
    if email.is_empty() {
        return String::new();
    }
    let digest = Md5::digest(email.as_bytes());
    let mut hex = String::with_capacity(32);
    for b in digest.iter() {
        hex.push_str(&format!("{b:02x}"));
    }
    format!("https://www.gravatar.com/avatar/{hex}?d=404&s=40")
}

/// Remote-tracking branches for the sidebar REMOTE section (Phase 7c).
#[tauri::command]
async fn list_remote_branches(
    state: State<'_, AppInner>,
    path: String,
) -> Result<Vec<ops::RemoteBranchInfo>, String> {
    ops::branch::remote_branches(&state.executor, std::path::Path::new(&path))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn create_branch(
    state: State<'_, AppInner>,
    path: String,
    name: String,
    start_point: Option<String>,
) -> Result<(), String> {
    ops::branch::create_branch(&state.executor, std::path::Path::new(&path), &name, start_point.as_deref())
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn delete_branch(
    state: State<'_, AppInner>,
    path: String,
    name: String,
    force: Option<bool>,
) -> Result<(), String> {
    ops::branch::delete_branch(&state.executor, std::path::Path::new(&path), &name, force.unwrap_or(false))
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Commits that deleting these branches would leave on no branch or tag.
#[tauri::command]
async fn commits_only_on(
    state: State<'_, AppInner>,
    path: String,
    local: Option<String>,
    remote: Option<String>,
) -> Result<usize, String> {
    ops::branch::commits_only_on(
        &state.executor,
        std::path::Path::new(&path),
        local.as_deref(),
        remote.as_deref(),
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn delete_remote_branch(
    state: State<'_, AppInner>,
    path: String,
    remote: String,
    name: String,
) -> Result<RemoteOpOutput, String> {
    let _turn = state.remote_turn(&path).await;
    ops::branch::delete_remote_branch(&state.executor, std::path::Path::new(&path), &remote, &name)
        .await
        .map(remote_out)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn checkout_branch(state: State<'_, AppInner>, path: String, target: String) -> Result<(), String> {
    ops::branch::checkout(&state.executor, std::path::Path::new(&path), &target)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Rename a branch (`git branch -m`), sidebar branch menu.
#[tauri::command]
async fn rename_branch(
    state: State<'_, AppInner>,
    path: String,
    old: String,
    new: String,
) -> Result<(), String> {
    ops::branch::rename_branch(&state.executor, std::path::Path::new(&path), &old, &new)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Point a branch at an upstream without pushing (`git branch
/// --set-upstream-to=`), sidebar branch menu.
#[tauri::command]
async fn set_upstream(
    state: State<'_, AppInner>,
    path: String,
    name: String,
    upstream: String,
) -> Result<(), String> {
    ops::branch::set_upstream(&state.executor, std::path::Path::new(&path), &name, &upstream)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn list_remotes(state: State<'_, AppInner>, path: String) -> Result<Vec<ops::RemoteInfo>, String> {
    ops::branch::remotes(&state.executor, std::path::Path::new(&path)).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn add_remote(
    state: State<'_, AppInner>,
    path: String,
    name: String,
    url: String,
) -> Result<(), String> {
    ops::branch::add_remote(&state.executor, std::path::Path::new(&path), &name, &url)
        .await
        .map(drop)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_remote_url(
    state: State<'_, AppInner>,
    path: String,
    name: String,
    url: String,
) -> Result<(), String> {
    ops::branch::set_remote_url(&state.executor, std::path::Path::new(&path), &name, &url)
        .await
        .map(drop)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn remove_remote(state: State<'_, AppInner>, path: String, name: String) -> Result<(), String> {
    ops::branch::remove_remote(&state.executor, std::path::Path::new(&path), &name)
        .await
        .map(drop)
        .map_err(|e| e.to_string())
}

/// fetch/pull/push return git's combined output so the UI can show it
/// (remote ops surface in the output pane).
#[derive(Serialize)]
struct RemoteOpOutput {
    /// `None` when the process was killed before exiting.
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn remote_out(run: gud_git::GitRun) -> RemoteOpOutput {
    RemoteOpOutput { code: run.code, stdout: run.stdout, stderr: run.stderr }
}

#[tauri::command]
async fn repo_diff(
    state: State<'_, AppInner>,
    path: String,
    // `unstaged` | `staged` | `commit:<oid>`
    target: String,
    file: Option<String>,
) -> Result<String, String> {
    let repo = std::path::Path::new(&path);
    let target = match target.strip_prefix("commit:") {
        Some(oid) => gud_git::DiffTarget::Commit(oid),
        None if target == "staged" => gud_git::DiffTarget::Staged,
        None if target == "unstaged" => gud_git::DiffTarget::Unstaged,
        _ => return Err(format!("bad diff target: {target}")),
    };
    gud_git::diff_text(&state.executor, repo, target, file.as_deref()).await.map_err(|e| e.to_string())
}

/// Structured diff for the Changes tab (Phase 6 part 6a):
/// hunks with per-hunk stage/unstage buttons. `unstaged` | `staged`
/// only — hunk staging is a worktree/index operation.
#[derive(Serialize)]
struct HunkView {
    header: String,
    lines: Vec<String>,
}

#[derive(Serialize)]
struct HunkDiffView {
    binary: bool,
    hunks: Vec<HunkView>,
}

#[tauri::command]
async fn repo_diff_hunks(
    state: State<'_, AppInner>,
    path: String,
    target: String,
    file: String,
) -> Result<HunkDiffView, String> {
    let repo = std::path::Path::new(&path);
    let text = match target.as_str() {
        "staged" => gud_git::diff_text(&state.executor, repo, gud_git::DiffTarget::Staged, Some(&file)).await,
        "unstaged" => {
            gud_git::diff_text(&state.executor, repo, gud_git::DiffTarget::Unstaged, Some(&file)).await
        }
        "untracked" => gud_git::ops::diff::untracked_diff_text(&state.executor, repo, &file).await,
        _ => return Err(format!("bad diff target for hunk view: {target}")),
    }
    .map_err(|e| e.to_string())?;
    let diff = gud_git::parse_file_diff(&text);
    Ok(HunkDiffView {
        binary: diff.binary,
        hunks: diff
            .hunks
            .iter()
            .map(|h| HunkView { header: h.header.clone(), lines: h.lines.clone() })
            .collect(),
    })
}

/// Whole texts of a changed file, which its diff is coloured from.
#[tauri::command]
async fn working_file_sides(
    state: State<'_, AppInner>,
    path: String,
    file: String,
    staged: bool,
) -> Result<gud_git::CommitFileSides, String> {
    gud_git::working_file_sides(&state.executor, std::path::Path::new(&path), staged, &file)
        .await
        .map_err(|e| e.to_string())
}

// Reject a stale hunk selection instead of applying a different hunk that
// inherited its index after a worktree/index change.
fn displayed_hunk_patch(
    diff: &gud_git::FileDiff,
    index: usize,
    expected_header: Option<&str>,
    expected_lines: Option<&[String]>,
) -> Result<String, String> {
    let hunk = diff.hunks.get(index).ok_or_else(|| "The diff changed; refresh and try again.".to_string())?;
    if expected_header.is_some_and(|header| header != hunk.header)
        || expected_lines.is_some_and(|lines| lines != hunk.lines)
    {
        return Err("The diff changed; refresh and try again.".into());
    }
    gud_git::patch_for_hunk(diff, index).ok_or_else(|| "The selected hunk is unavailable.".to_string())
}

#[tauri::command]
async fn stage_hunk(
    state: State<'_, AppInner>,
    path: String,
    file: String,
    hunk_index: usize,
    expected_header: Option<String>,
    expected_lines: Option<Vec<String>>,
) -> Result<(), String> {
    let repo = std::path::Path::new(&path);
    // Re-fetch so the index addresses the CURRENT diff (same
    // model as `git add -p` re-running after each answer).
    let text = gud_git::diff_text(&state.executor, repo, gud_git::DiffTarget::Unstaged, Some(&file))
        .await
        .map_err(|e| e.to_string())?;
    let diff = gud_git::parse_file_diff(&text);
    let patch =
        displayed_hunk_patch(&diff, hunk_index, expected_header.as_deref(), expected_lines.as_deref())?;
    ops::staging::stage_hunk(&state.executor, repo, &patch).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn unstage_hunk(
    state: State<'_, AppInner>,
    path: String,
    file: String,
    hunk_index: usize,
    expected_header: Option<String>,
    expected_lines: Option<Vec<String>>,
) -> Result<(), String> {
    let repo = std::path::Path::new(&path);
    let text = gud_git::diff_text(&state.executor, repo, gud_git::DiffTarget::Staged, Some(&file))
        .await
        .map_err(|e| e.to_string())?;
    let diff = gud_git::parse_file_diff(&text);
    let patch =
        displayed_hunk_patch(&diff, hunk_index, expected_header.as_deref(), expected_lines.as_deref())?;
    ops::staging::unstage_hunk(&state.executor, repo, &patch).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn fetch_remote(
    state: State<'_, AppInner>,
    path: String,
    remote: Option<String>,
) -> Result<RemoteOpOutput, String> {
    let _turn = state.remote_turn(&path).await;
    let run =
        ops::branch::fetch(&state.executor, std::path::Path::new(&path), remote.as_deref().unwrap_or(""))
            .await
            .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

/// How long a background fetch may take, and with it how long a command the
/// user gives meanwhile may have to wait for its turn.
const BACKGROUND_FETCH_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Fetches all remotes without ever asking for a password. Returns false when
/// another command is talking to them already.
#[tauri::command]
async fn fetch_in_background(state: State<'_, AppInner>, path: String) -> Result<bool, String> {
    let Ok(_turn) = state.remote_turns(&path).try_lock_owned() else {
        return Ok(false);
    };
    ops::branch::fetch_quietly(&state.executor, std::path::Path::new(&path), BACKGROUND_FETCH_LIMIT)
        .await
        .map_err(|e| e.to_string())?;
    Ok(true)
}

#[tauri::command]
async fn pull_repo(state: State<'_, AppInner>, path: String) -> Result<RemoteOpOutput, String> {
    let _turn = state.remote_turn(&path).await;
    let run =
        ops::branch::pull(&state.executor, std::path::Path::new(&path)).await.map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

#[tauri::command]
async fn push_repo(
    state: State<'_, AppInner>,
    path: String,
    remote: Option<String>,
    branch: Option<String>,
    set_upstream: Option<bool>,
) -> Result<RemoteOpOutput, String> {
    let _turn = state.remote_turn(&path).await;
    let run = ops::branch::push(
        &state.executor,
        std::path::Path::new(&path),
        remote.as_deref().unwrap_or(""),
        branch.as_deref().unwrap_or(""),
        set_upstream.unwrap_or(false),
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

// ---- Phase 2: credential prompts ----

/// Pending credential prompts (UI rehydration on startup).
#[tauri::command]
async fn prompt_pending(state: State<'_, AppInner>) -> Result<Vec<prompts::PromptInfo>, String> {
    Ok(state.hub.pending_list().await)
}

/// User answered a prompt. `remember` persists the credential to the OS
/// credential store (auto-answered on future prompts for the same target).
#[tauri::command]
async fn prompt_answer(
    state: State<'_, AppInner>,
    session_id: String,
    value: String,
    remember: Option<bool>,
) -> Result<(), String> {
    if let Some(stored) = state.hub.answer(&session_id, value, remember.unwrap_or(false)).await? {
        let _ = state.update_settings(&stored.profile, |s| s.note_remembered(stored.kind, &stored.target));
    }
    Ok(())
}

/// User cancelled a prompt (the git command fails cleanly).
#[tauri::command]
async fn prompt_cancel(state: State<'_, AppInner>, session_id: String) -> Result<(), String> {
    state.hub.cancel(&session_id).await
}

/// Escape hatch: delete a stored credential (kind: `u`/`pw`/`p`, target:
/// the URL or key path). Wrong/stale secrets otherwise auto-answer forever.
#[tauri::command]
fn forget_credential(state: State<'_, AppInner>, kind: String, target: String) -> Result<(), String> {
    state.vault()?.delete(&kind, &target).map_err(|e| e.to_string())
}

// ---- Phase 3: interactive rebase ----

/// `git rebase -i <base>`; the todo editor modal appears via the
/// `gud-seqeditor` helper. A conflict stop exits non-zero and stays in
/// progress — inspect with `repo_rebase_status`, then resolve + continue
/// or abort.
#[tauri::command]
async fn repo_rebase_start(
    state: State<'_, AppInner>,
    path: String,
    base: String,
) -> Result<RemoteOpOutput, String> {
    let run = ops::rebase::rebase_start(&state.executor, std::path::Path::new(&path), &base)
        .await
        .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

#[tauri::command]
async fn repo_rebase_status(
    state: State<'_, AppInner>,
    path: String,
) -> Result<ops::rebase::RebaseStatus, String> {
    ops::rebase::rebase_status(&state.executor, std::path::Path::new(&path)).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn repo_rebase_continue(state: State<'_, AppInner>, path: String) -> Result<RemoteOpOutput, String> {
    let run = ops::rebase::rebase_continue(&state.executor, std::path::Path::new(&path))
        .await
        .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

#[tauri::command]
async fn repo_rebase_abort(state: State<'_, AppInner>, path: String) -> Result<RemoteOpOutput, String> {
    let run = ops::rebase::rebase_abort(&state.executor, std::path::Path::new(&path))
        .await
        .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

/// Pending rebase todo edits (UI rehydration on startup).
#[tauri::command]
async fn rebase_todo_pending(state: State<'_, AppInner>) -> Result<Vec<rebase::TodoInfo>, String> {
    Ok(state.rebase_hub.pending_list().await)
}

// `order[i]` is the original todo line index for output position `i`
// (a permutation); `actions[i]` replaces the command word for editable
// lines ("" = keep). The hub writes the edited todo and answers the
// editor, so git proceeds.
#[tauri::command]
async fn rebase_todo_apply(
    state: State<'_, AppInner>,
    session_id: String,
    order: Vec<usize>,
    actions: Vec<String>,
) -> Result<(), String> {
    state.rebase_hub.apply(&session_id, order, actions).await
}

/// User cancelled a todo edit (the editor answers non-zero; git aborts
/// the todo edit cleanly — no rebase state, branch untouched).
#[tauri::command]
async fn rebase_todo_cancel(state: State<'_, AppInner>, session_id: String) -> Result<(), String> {
    state.rebase_hub.cancel(&session_id).await
}

// ---- Phase 3 part 2: commit-message editor ----

/// Pending commit-message edits (UI rehydration on startup).
#[tauri::command]
async fn editor_pending(state: State<'_, AppInner>) -> Result<Vec<editor::MessageInfo>, String> {
    Ok(state.editor_hub.pending_list().await)
}

/// User applied a message edit: `content` is written back to git's
/// message file verbatim and the editor answers 0, so git commits with
/// it (rebase --continue, reword/squash, plain commit).
#[tauri::command]
async fn editor_apply(state: State<'_, AppInner>, session_id: String, content: String) -> Result<(), String> {
    state.editor_hub.apply(&session_id, content).await
}

/// User cancelled a message edit (the editor answers non-zero; git fails
/// the operation cleanly — rebase state / index preserved).
#[tauri::command]
async fn editor_cancel(state: State<'_, AppInner>, session_id: String) -> Result<(), String> {
    state.editor_hub.cancel(&session_id).await
}

// ---- Phase 3 part 3: conflict resolver ----

/// Unmerged files with stage presence + worktree content (rebase, merge
/// and cherry-pick conflicts alike).
#[tauri::command]
async fn repo_conflicts(state: State<'_, AppInner>, path: String) -> Result<Vec<ops::ConflictFile>, String> {
    ops::conflict_files(&state.executor, std::path::Path::new(&path)).await.map_err(|e| e.to_string())
}

/// Apply a conflict resolution to one file and stage it, clearing the
/// unmerged state. `strategy`: ours | theirs | manual (with `content`) |
/// delete | accept (stage the worktree content as-is — the merge tool
/// already wrote the resolution there). A non-zero git exit (e.g. "no ours
/// side") is surfaced as Err.
#[tauri::command]
async fn repo_resolve_conflict(
    state: State<'_, AppInner>,
    path: String,
    file: String,
    strategy: String,
    content: Option<String>,
) -> Result<(), String> {
    let strategy = match strategy.as_str() {
        "ours" => ops::ResolveStrategy::Ours,
        "theirs" => ops::ResolveStrategy::Theirs,
        "manual" => ops::ResolveStrategy::Manual(content.ok_or("manual strategy needs content")?),
        "delete" => ops::ResolveStrategy::Delete,
        "accept" => ops::ResolveStrategy::Accept,
        other => return Err(format!("unknown resolve strategy: {other}")),
    };
    let run = ops::resolve_conflict(&state.executor, std::path::Path::new(&path), &file, strategy)
        .await
        .map_err(|e| e.to_string())?;
    if run.code != Some(0) {
        return Err(if run.stderr.trim().is_empty() {
            format!("git exited with {:?}", run.code)
        } else {
            run.stderr
        });
    }
    Ok(())
}

// ---- Phase 6 part 6c: external merge tool ----

/// Resolve a tool program token for spawning: a path (absolute
/// or containing a separator) is used as-is; a bare name is scanned
/// against PATH across executable extensions — CreateProcess only appends
/// `.exe`, so `.cmd`/`.bat` shims (the common shape for Windows git
/// tools) need the explicit scan.
fn resolve_tool_program(program: &str) -> Result<String, String> {
    let p = std::path::Path::new(program);
    if p.is_absolute() || program.contains('/') || program.contains('\\') {
        return if p.is_file() {
            Ok(program.to_string())
        } else {
            Err(format!("merge/diff tool not found: {program}"))
        };
    }
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path_var) {
        for ext in ["exe", "cmd", "bat", "com"] {
            let cand = dir.join(format!("{program}.{ext}"));
            if cand.is_file() {
                return Ok(cand.to_string_lossy().into_owned());
            }
        }
        // The token may already carry an extension (e.g. `code.cmd`).
        let bare = dir.join(program);
        if bare.is_file() {
            return Ok(bare.to_string_lossy().into_owned());
        }
    }
    Err(format!(
        "'{program}' was not found on PATH — install it, or set the full \
         program path in Settings → General → External tools"
    ))
}

/// Fire-and-forget spawn for a tool launch. CREATE_NO_WINDOW
/// applies to ALL tool spawns: it kills the console flash that
/// `cmd`-builtin templates (`cmd /C copy …`) would produce, and GUI tools
/// ignore the flag. std wraps `.cmd`/`.bat` natively — never wrap
/// manually (a manual `cmd /C` wrap breaks spaced program
/// paths via cmd's strip-first-and-last-quote rule). When the tool is cmd
/// itself, std would quote its arguments for any other program, so the plan
/// brings the command line along.
#[cfg(windows)]
fn spawn_tool(program: &str, plan: &ops::LaunchPlan) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = std::process::Command::new(program);
    match &plan.cmd {
        Some(own) => cmd.raw_arg(&own.line).envs(own.variables.iter().map(|(name, file)| (name, file))),
        None => cmd.args(&plan.args),
    };
    cmd.creation_flags(CREATE_NO_WINDOW).spawn().map(|_| ())
}

#[cfg(not(windows))]
fn spawn_tool(program: &str, plan: &ops::LaunchPlan) -> std::io::Result<()> {
    std::process::Command::new(program).args(&plan.args).spawn().map(|_| ())
}

fn launch_tool(plan: &ops::LaunchPlan) -> Result<(), String> {
    let program = resolve_tool_program(&plan.program)?;
    spawn_tool(&program, plan).map_err(|e| format!("failed to launch {program}: {e}"))
}

/// Launch the configured merge tool for one conflicted file.
/// Resolution order: settings override (Settings → General → External
/// tools) → `merge.guitool` → `merge.tool` → actionable Err. Fire-and-
/// forget (documented deviation from `git mergetool`: no exit-code trust,
/// no backups — the tool owns the worktree file); the conflicts panel
/// refreshes when the file changes (watcher + window focus). Returns the
/// tool label for the launch toast.
#[tauri::command]
async fn open_in_merge_tool(
    state: State<'_, AppInner>,
    path: String,
    file: String,
) -> Result<String, String> {
    let override_tool = {
        let s = state.settings.lock().map_err(|e| e.to_string())?;
        s.ui.tools.merge_tool.clone().filter(|t| !t.trim().is_empty())
    };
    let plan =
        ops::merge_tool_launch(&state.executor, std::path::Path::new(&path), override_tool.as_deref(), &file)
            .await
            .map_err(|e| e.to_string())?;
    launch_tool(&plan)?;
    Ok(plan.label)
}

// ---- Phase 6 part 6d: file-level actions ----

/// Open one file from a repo in the external editor. Same
/// resolution as the ⋯ menu's editor target (settings override → `code` on
/// PATH). Returns the editor label for the launch toast.
#[tauri::command(async)]
fn open_file_in_editor(state: State<'_, AppInner>, path: String, file: String) -> Result<String, String> {
    let editor_override = {
        let s = state.settings.lock().map_err(|e| e.to_string())?;
        s.ui.external_editor.clone()
    };
    let editor = editor_override
        .filter(|p| !p.trim().is_empty())
        .or_else(|| gud_terminal::on_path("code").then(|| "code".to_string()))
        .ok_or_else(|| {
            "No external editor found: set one in Settings → General \
             (or install VS Code)."
                .to_string()
        })?;
    let abs = PathBuf::from(&path).join(&file);
    if !abs.is_file() {
        return Err(format!("file not found: {file}"));
    }
    spawn_external_editor(&editor, &abs)?;
    Ok(editor)
}

/// Open one file's diff in the configured diff tool. `staged` picks the comparison shape: a
/// staged-only file compares HEAD vs index (`git difftool --cached` shape),
/// anything with worktree changes compares worktree vs index (plain
/// `git difftool` shape). Resolution + spawn mirror `open_in_merge_tool`.
#[tauri::command]
async fn open_in_diff_tool(
    state: State<'_, AppInner>,
    path: String,
    file: String,
    staged: bool,
) -> Result<String, String> {
    let override_tool = {
        let s = state.settings.lock().map_err(|e| e.to_string())?;
        s.ui.tools.diff_tool.clone().filter(|t| !t.trim().is_empty())
    };
    let mode = if staged { ops::DiffMode::HeadVsIndex } else { ops::DiffMode::WorktreeVsIndex };
    let plan = ops::diff_tool_launch(
        &state.executor,
        std::path::Path::new(&path),
        override_tool.as_deref(),
        &file,
        mode,
    )
    .await
    .map_err(|e| e.to_string())?;
    launch_tool(&plan)?;
    Ok(plan.label)
}

// ---- Phase 3 part 4: cherry-pick + stash ----

/// `git cherry-pick <oid>...`. A conflict stop exits non-zero and stays in
/// progress — inspect `repo_cherry_pick_status`, resolve with the conflict
/// resolver (operation-agnostic, serves cherry-pick), then continue/abort.
/// Merge commits need `-m N` (out of scope; git's error surfaces).
#[tauri::command]
async fn repo_cherry_pick(
    state: State<'_, AppInner>,
    path: String,
    oids: Vec<String>,
) -> Result<RemoteOpOutput, String> {
    let refs: Vec<&str> = oids.iter().map(String::as_str).collect();
    let run = ops::cherry::cherry_pick(&state.executor, std::path::Path::new(&path), &refs)
        .await
        .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

#[tauri::command]
async fn repo_cherry_pick_status(
    state: State<'_, AppInner>,
    path: String,
) -> Result<ops::cherry::CherryPickStatus, String> {
    ops::cherry::cherry_pick_status(&state.executor, std::path::Path::new(&path))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn repo_cherry_pick_continue(
    state: State<'_, AppInner>,
    path: String,
) -> Result<RemoteOpOutput, String> {
    let run = ops::cherry::cherry_pick_continue(&state.executor, std::path::Path::new(&path))
        .await
        .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

#[tauri::command]
async fn repo_cherry_pick_abort(state: State<'_, AppInner>, path: String) -> Result<RemoteOpOutput, String> {
    let run = ops::cherry::cherry_pick_abort(&state.executor, std::path::Path::new(&path))
        .await
        .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

// ---- Commit context menu: reset + revert. Reset moves
// HEAD in one of git's three modes; revert writes a
// reversing commit (`--no-edit`, so no editor blocks the menu action). A
// revert conflict stop behaves like the cherry-pick stop: non-zero exit,
// state kept, the operation-agnostic resolver serves it.

#[tauri::command]
async fn repo_reset(
    state: State<'_, AppInner>,
    path: String,
    oid: String,
    mode: String,
) -> Result<(), String> {
    ops::history::reset_to(&state.executor, std::path::Path::new(&path), &oid, &mode)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn repo_revert(
    state: State<'_, AppInner>,
    path: String,
    oid: String,
    mainline: Option<u32>,
) -> Result<RemoteOpOutput, String> {
    let run = ops::history::revert_commit(&state.executor, std::path::Path::new(&path), &oid, mainline)
        .await
        .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

#[tauri::command]
async fn repo_merge(
    state: State<'_, AppInner>,
    path: String,
    oid: String,
    ff_only: Option<bool>,
) -> Result<RemoteOpOutput, String> {
    let run = ops::history::merge_commit(
        &state.executor,
        std::path::Path::new(&path),
        &oid,
        ff_only.unwrap_or(false),
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

/// Plain `git rebase <base>` (the branch-drag menu's "Rebase X onto Y");
/// `repo_rebase_start` is the interactive twin. A conflict stop arrives as
/// Ok with a non-zero code, like the other stops.
#[tauri::command]
async fn repo_rebase_onto(
    state: State<'_, AppInner>,
    path: String,
    base: String,
) -> Result<RemoteOpOutput, String> {
    let run = ops::rebase::rebase_plain(&state.executor, std::path::Path::new(&path), &base)
        .await
        .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

/// `git push <remote> HEAD:refs/heads/<branch>` — push the checked-out
/// commit onto a remote branch of any name (branch-drag "Push X to
/// origin/Y").
#[tauri::command]
async fn repo_push_head_to(
    state: State<'_, AppInner>,
    path: String,
    remote: String,
    branch: String,
) -> Result<RemoteOpOutput, String> {
    let _turn = state.remote_turn(&path).await;
    let run = ops::branch::push_head_to(&state.executor, std::path::Path::new(&path), &remote, &branch)
        .await
        .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

/// Open a URL in the system browser (branch-drag "Push … and start a pull
/// request", links in answers and settings). http(s) only — this must never
/// become a general program launcher.
#[tauri::command(async)]
fn open_in_browser(url: String) -> Result<(), String> {
    gud_terminal::open_url(&url).map_err(|e| format!("cannot open the browser: {e}"))
}

#[tauri::command]
async fn repo_stash_list(
    state: State<'_, AppInner>,
    path: String,
) -> Result<Vec<ops::stash::StashEntry>, String> {
    ops::stash::stash_list(&state.executor, std::path::Path::new(&path)).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn repo_stash_push(
    state: State<'_, AppInner>,
    path: String,
    message: Option<String>,
    untracked: bool,
) -> Result<RemoteOpOutput, String> {
    let run =
        ops::stash::stash_push(&state.executor, std::path::Path::new(&path), message.as_deref(), untracked)
            .await
            .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

#[tauri::command]
async fn repo_stash_apply(
    state: State<'_, AppInner>,
    path: String,
    index: String,
) -> Result<RemoteOpOutput, String> {
    let run = ops::stash::stash_apply(&state.executor, std::path::Path::new(&path), &index)
        .await
        .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

#[tauri::command]
async fn repo_stash_pop(
    state: State<'_, AppInner>,
    path: String,
    index: String,
) -> Result<RemoteOpOutput, String> {
    let run = ops::stash::stash_pop(&state.executor, std::path::Path::new(&path), &index)
        .await
        .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

#[tauri::command]
async fn repo_stash_drop(
    state: State<'_, AppInner>,
    path: String,
    index: String,
) -> Result<RemoteOpOutput, String> {
    let run = ops::stash::stash_drop(&state.executor, std::path::Path::new(&path), &index)
        .await
        .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

// ---- AI subsystem (Phase 3 part 5) ----
//
// BYOK: config in settings.toml (gud-store), API keys in the OS credential
// store, prompts + HTTP in gud-ai. No account login, no telemetry.

#[derive(Serialize)]
struct AiProviderView {
    name: String,
    base_url: String,
    models: Vec<String>,
    default_model: Option<String>,
    /// The key itself is NEVER returned — only whether one is stored.
    has_key: bool,
}

#[derive(Serialize)]
struct AiConfigView {
    providers: Vec<AiProviderView>,
    active: Option<String>,
    user_instructions: String,
    commit_message_model: Option<String>,
    explain_model: Option<String>,
    prompt_version: u32,
}

fn ai_config_view(settings: &Settings) -> AiConfigView {
    AiConfigView {
        providers: settings
            .ai
            .providers
            .iter()
            .map(|p| AiProviderView {
                has_key: settings.vault().ai_key(&p.name).is_some(),
                name: p.name.clone(),
                base_url: p.base_url.clone(),
                models: p.models.clone(),
                default_model: p.default_model.clone(),
            })
            .collect(),
        active: settings.ai.active.clone(),
        user_instructions: settings.ai.user_instructions.clone(),
        commit_message_model: settings.ai.commit_message_model.clone(),
        explain_model: settings.ai.explain_model.clone(),
        prompt_version: gud_ai::PROMPT_VERSION,
    }
}

#[tauri::command]
fn ai_get_config(state: State<'_, AppInner>) -> Result<AiConfigView, String> {
    let s = state.settings.lock().map_err(|e| e.to_string())?;
    Ok(ai_config_view(&s))
}

#[tauri::command]
fn ai_save_provider(
    state: State<'_, AppInner>,
    name: String,
    base_url: String,
    models: Vec<String>,
    default_model: Option<String>,
    // `None` = leave the stored key untouched; `Some("")` = delete the key.
    api_key: Option<String>,
) -> Result<AiConfigView, String> {
    let name = name.trim().to_string();
    let base_url = base_url.trim().to_string();
    if name.is_empty() || !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
        return Err("provider needs a name and an http(s) base URL".into());
    }
    match api_key {
        Some(k) if k.is_empty() => {
            let _ = state.vault()?.delete_ai_key(&name); // best effort
        }
        Some(k) => state.vault()?.set_ai_key(&name, &k).map_err(|e| e.to_string())?,
        None => {}
    }
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    s.ai.upsert_provider(gud_store::ai::ProviderConfig { name, base_url, models, default_model });
    s.save().map_err(|e| e.to_string())?;
    Ok(ai_config_view(&s))
}

#[tauri::command]
fn ai_delete_provider(state: State<'_, AppInner>, name: String) -> Result<AiConfigView, String> {
    let _ = state.vault()?.delete_ai_key(&name); // best effort
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    s.ai.remove_provider(&name);
    s.save().map_err(|e| e.to_string())?;
    Ok(ai_config_view(&s))
}

#[tauri::command]
fn ai_set_active(state: State<'_, AppInner>, name: Option<String>) -> Result<AiConfigView, String> {
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    s.ai.active = name;
    s.save().map_err(|e| e.to_string())?;
    Ok(ai_config_view(&s))
}

#[tauri::command]
fn ai_set_instructions(state: State<'_, AppInner>, instructions: String) -> Result<AiConfigView, String> {
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    s.ai.user_instructions = instructions;
    s.save().map_err(|e| e.to_string())?;
    Ok(ai_config_view(&s))
}

#[tauri::command]
fn ai_set_task_model(
    state: State<'_, AppInner>,
    task: String,
    model: Option<String>,
) -> Result<AiConfigView, String> {
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    match task.as_str() {
        "commit" => s.ai.commit_message_model = model,
        "explain" => s.ai.explain_model = model,
        other => return Err(format!("unknown AI task: {other}")),
    }
    s.save().map_err(|e| e.to_string())?;
    Ok(ai_config_view(&s))
}

/// Everything `gud_ai::complete` needs, snapshotted OUT of the settings
/// lock (a std Mutex guard must not be held across an await).
struct ResolvedAi {
    base_url: String,
    api_key: Option<String>,
    model: String,
    user_instructions: String,
}

/// Active provider + per-task model override → provider default → first
/// configured model.
fn resolve_ai(settings: &Settings, task_model: Option<String>) -> Result<ResolvedAi, String> {
    let name =
        settings.ai.active.as_deref().ok_or("no active AI provider — configure one under AI settings")?;
    let provider =
        settings.ai.provider(name).ok_or_else(|| format!("active AI provider '{name}' is not configured"))?;
    let model = task_model
        .or_else(|| provider.default_model.clone())
        .or_else(|| provider.models.first().cloned())
        .ok_or_else(|| format!("provider '{name}' has no model configured"))?;
    Ok(ResolvedAi {
        base_url: provider.base_url.clone(),
        api_key: settings.vault().ai_key(name),
        model,
        user_instructions: settings.ai.user_instructions.clone(),
    })
}

/// Write a commit message for what the Commit button would commit. `scope` is
/// `staged`, `all` (nothing staged yet, so every change) or `amend`; `draft`
/// is what the user typed so far.
#[tauri::command]
async fn ai_generate_commit_message(
    state: State<'_, AppInner>,
    path: String,
    scope: String,
    draft: String,
) -> Result<String, String> {
    let repo = std::path::Path::new(&path);
    let ai = {
        let s = state.settings.lock().map_err(|e| e.to_string())?;
        resolve_ai(&s, s.ai.commit_message_model.clone())?
    };
    let target = match scope.as_str() {
        "staged" => gud_git::DiffTarget::Staged,
        "all" => gud_git::DiffTarget::Unstaged,
        "amend" => gud_git::DiffTarget::Amended,
        other => return Err(format!("bad commit scope: {other}")),
    };
    let (diff, status, recent) = tokio::join!(
        gud_git::diff_text(&state.executor, repo, target, None),
        ops::status::status(&state.executor, repo),
        ops::log::log(&state.executor, repo, Some(12)),
    );
    let diff = diff.map_err(|e| e.to_string())?;
    let status = status.map_err(|e| e.to_string())?;
    let new_files: Vec<String> = status
        .entries
        .into_iter()
        .filter_map(|entry| match entry {
            ops::status::StatusEntry::Untracked { path } if scope == "all" => Some(path),
            _ => None,
        })
        .collect();
    if diff.trim().is_empty() && new_files.is_empty() {
        return Err("there are no changes to describe".into());
    }
    // No history yet is fine: the examples are optional.
    let recent: Vec<String> = recent
        .unwrap_or_default()
        .into_iter()
        .filter(|commit| commit.parents.len() < 2)
        .map(|commit| commit.subject)
        .collect();
    let context = gud_ai::CommitContext {
        branch: status.branch.as_deref().unwrap_or("HEAD"),
        diff: &diff,
        new_files: &new_files,
        recent: &recent,
        draft: &draft,
    };
    let messages = gud_ai::commit_message_prompt(&context, &ai.user_instructions);
    gud_ai::complete(&ai.base_url, ai.api_key.as_deref(), &ai.model, &messages)
        .await
        .map(|reply| gud_ai::clean_commit_message(&reply))
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn ai_explain_changes(
    state: State<'_, AppInner>,
    path: String,
    // `staged` | `unstaged` | `commit:<oid>` (same targets as repo_diff)
    target: String,
) -> Result<String, String> {
    let repo = std::path::Path::new(&path);
    let ai = {
        let s = state.settings.lock().map_err(|e| e.to_string())?;
        resolve_ai(&s, s.ai.explain_model.clone())?
    };
    let dt = if let Some(oid) = target.strip_prefix("commit:") {
        gud_git::DiffTarget::Commit(oid)
    } else if let Some(range) = target.strip_prefix("range:") {
        // `range:{base}..{head}` — a branch's changes against its base: the
        // merge-base form, what a PR's Files-changed shows.
        let (base, head) = range.split_once("..").ok_or_else(|| format!("bad range target: {target}"))?;
        gud_git::DiffTarget::Range(base, head)
    } else if target == "staged" {
        gud_git::DiffTarget::Staged
    } else if target == "unstaged" {
        gud_git::DiffTarget::Unstaged
    } else {
        return Err(format!("bad diff target: {target}"));
    };
    let diff = gud_git::diff_text(&state.executor, repo, dt, None).await.map_err(|e| e.to_string())?;
    if diff.trim().is_empty() {
        return Err("no changes to explain".into());
    }
    let messages = gud_ai::explain_changes_prompt(&target, &diff, &ai.user_instructions);
    gud_ai::complete(&ai.base_url, ai.api_key.as_deref(), &ai.model, &messages)
        .await
        .map_err(|e| e.to_string())
}

/// Rewrite a commit's message with the AI (sidebar branch menu's
/// "Recompose commit with AI (Preview)"): the commit's current
/// message plus its diff go in, an improved message comes out; the
/// frontend offers it as an amend candidate.
#[tauri::command]
async fn ai_recompose_commit_message(
    state: State<'_, AppInner>,
    path: String,
    oid: String,
) -> Result<String, String> {
    let repo = std::path::Path::new(&path);
    let ai = {
        let s = state.settings.lock().map_err(|e| e.to_string())?;
        resolve_ai(&s, s.ai.commit_message_model.clone())?
    };
    let message = gud_git::commit_message(&state.executor, repo, &oid).await.map_err(|e| e.to_string())?;
    let diff = gud_git::diff_text(&state.executor, repo, gud_git::DiffTarget::Commit(&oid), None)
        .await
        .map_err(|e| e.to_string())?;
    if diff.trim().is_empty() {
        return Err("nothing to recompose — the commit carries no diff".into());
    }
    let messages = gud_ai::recompose_prompt(&message, &diff, &ai.user_instructions);
    gud_ai::complete(&ai.base_url, ai.api_key.as_deref(), &ai.model, &messages)
        .await
        .map(|reply| gud_ai::clean_commit_message(&reply))
        .map_err(|e| e.to_string())
}

// ---- hosting integrations (Phase 5 parts 5c + 5l + 5n) ----
//
// Thin commands over gud-integrations: origin remote → hosting
// resolution (cloud, or a configured self-hosted server root with its
// derived API base) → PAT from the credential store → adapter call. Error
// strings are `IntegrationsError` Display (already token-free +
// user-actionable) or hand-written "do this next" hints for the empty
// states. Part 5l: GitLab joins GitHub — every repo command dispatches on
// the origin's provider.

/// What the frontend needs to decide the PR tab's state. LOCAL ONLY (no
/// network) so it is safe to call on every tab switch.
#[derive(Serialize)]
struct IntegrationsStatus {
    /// `"github"` or `"gitlab"` when the origin resolves to that
    /// provider's repo (cloud or configured self-hosted server), else
    /// None.
    provider: Option<String>,
    repo: Option<gud_integrations::RepoRef>,
    /// Whether a PAT is stored for the detected provider (whoami is NOT
    /// called here).
    has_token: bool,
    /// Configured self-hosted server root when the origin resolved to
    /// one; None for cloud repos.
    server: Option<String>,
}

/// Keyring target for a provider (`integration_*` API is provider-generic).
fn provider_key(p: gud_integrations::Provider) -> &'static str {
    match p {
        gud_integrations::Provider::GitHub => "github",
        gud_integrations::Provider::GitLab => "gitlab",
        gud_integrations::Provider::Bitbucket => "bitbucket",
        gud_integrations::Provider::AzureDevOps => "azure-devops",
        gud_integrations::Provider::Codeberg => "codeberg",
    }
}

/// Display name for user-facing strings (English, per error-string policy).
fn provider_name(p: gud_integrations::Provider) -> &'static str {
    match p {
        gud_integrations::Provider::GitHub => "GitHub",
        gud_integrations::Provider::GitLab => "GitLab",
        gud_integrations::Provider::Bitbucket => "Bitbucket",
        gud_integrations::Provider::AzureDevOps => "Azure DevOps",
        gud_integrations::Provider::Codeberg => "Codeberg",
    }
}

/// origin remote → resolved hosting target (cloud provider, or a
/// configured self-hosted server with its derived API base);
/// None when the origin matches neither.
async fn hosting_origin_repo(
    state: &State<'_, AppInner>,
    path: &str,
) -> Result<Option<gud_integrations::ResolvedHosting>, String> {
    let remotes =
        ops::branch::remotes(&state.executor, std::path::Path::new(path)).await.map_err(|e| e.to_string())?;
    let origin = remotes.iter().find(|r| r.name == "origin").map(|r| r.url.as_str()).unwrap_or("");
    let s = state.settings.lock().map_err(|e| e.to_string())?;
    Ok(gud_integrations::resolve_hosting(
        origin,
        s.hosting.github_base_url.as_deref(),
        s.hosting.gitlab_base_url.as_deref(),
    ))
}

/// Origin + stored token → live adapter for the resolved provider.
/// Fresh per call (same pattern as the AI client); the reqwest pool lives
/// inside each Client. `Box<dyn HostingAdapter>` keeps the repo commands
/// provider-agnostic. Self-hosted matches use the derived API base.
async fn hosting_adapter_for(
    state: &State<'_, AppInner>,
    path: &str,
) -> Result<(Box<dyn HostingAdapter>, gud_integrations::RepoRef), String> {
    let resolved = hosting_origin_repo(state, path)
        .await?
        .ok_or_else(|| "This repo's origin is not on GitHub, GitLab, Bitbucket, Azure DevOps, Codeberg, or a configured self-hosted server — pull requests need one (Settings → Integrations).".to_string())?;
    let p = resolved.provider;
    let token = state.vault()?.token(provider_key(p)).ok_or_else(|| {
        format!(
            "{} is not connected — open Settings → Integrations and paste a personal access token.",
            provider_name(p)
        )
    })?;
    let adapter = build_hosting_adapter(p, resolved.api_base, token)?;
    Ok((adapter, resolved.repo))
}

/// Provider + optional self-hosted API base + token → live adapter.
/// Shared by `hosting_adapter_for`, `hosting_connect_adapter` and the
/// Focus fan-out so all three build identical clients.
fn build_hosting_adapter(
    p: gud_integrations::Provider,
    api_base: Option<String>,
    token: String,
) -> Result<Box<dyn HostingAdapter>, String> {
    let adapter: Box<dyn HostingAdapter> = match p {
        gud_integrations::Provider::GitHub => match api_base {
            Some(base) => Box::new(GitHubAdapter::with_base_url(base, token).map_err(|e| e.to_string())?),
            None => Box::new(GitHubAdapter::new(token).map_err(|e| e.to_string())?),
        },
        gud_integrations::Provider::GitLab => match api_base {
            Some(base) => Box::new(
                gud_integrations::GitLabAdapter::with_base_url(base, token).map_err(|e| e.to_string())?,
            ),
            None => Box::new(gud_integrations::GitLabAdapter::new(token).map_err(|e| e.to_string())?),
        },
        // Bitbucket is cloud-only: `resolve_hosting` never
        // sets an API base for it; the base is ignored defensively.
        gud_integrations::Provider::Bitbucket => {
            Box::new(gud_integrations::BitbucketAdapter::new(token).map_err(|e| e.to_string())?)
        }
        // Azure DevOps is cloud-only: same
        // defensive ignore of the API base.
        gud_integrations::Provider::AzureDevOps => {
            Box::new(gud_integrations::AzureDevOpsAdapter::new(token).map_err(|e| e.to_string())?)
        }
        gud_integrations::Provider::Codeberg => {
            Box::new(gud_integrations::CodebergAdapter::new(token).map_err(|e| e.to_string())?)
        }
    };
    Ok(adapter)
}

/// `open` | `merged` | `closed` → [`PrState`]; shared by `repo_pulls`
/// and the Focus fan-out. Unknown values fall back to open
/// (the same default the Pulls tab has always used).
fn pr_state_filter(s: &str) -> PrState {
    match s {
        "merged" => PrState::Merged,
        "closed" => PrState::Closed,
        _ => PrState::Open,
    }
}

#[tauri::command]
async fn integrations_status(state: State<'_, AppInner>, path: String) -> Result<IntegrationsStatus, String> {
    let found = hosting_origin_repo(&state, &path).await?;
    let provider = found.as_ref().map(|r| provider_key(r.provider).to_string());
    let has_token = found
        .as_ref()
        .map(|r| state.vault().is_ok_and(|vault| vault.token(provider_key(r.provider)).is_some()))
        .unwrap_or(false);
    // The matched root is the stored one (one per provider), read back
    // for display when the origin resolved to a self-hosted server.
    let server = match found.as_ref().filter(|r| r.api_base.is_some()).map(|r| r.provider) {
        Some(gud_integrations::Provider::GitHub) => {
            let s = state.settings.lock().map_err(|e| e.to_string())?;
            s.hosting.github_base_url.clone()
        }
        Some(gud_integrations::Provider::GitLab) => {
            let s = state.settings.lock().map_err(|e| e.to_string())?;
            s.hosting.gitlab_base_url.clone()
        }
        // Bitbucket is cloud-only: `resolve_hosting` never
        // sets an API base for it, so this arm is defensive-only.
        Some(gud_integrations::Provider::Bitbucket) => None,
        // Azure DevOps is cloud-only: defensive-only.
        Some(gud_integrations::Provider::AzureDevOps) => None,
        Some(gud_integrations::Provider::Codeberg) => None,
        None => None,
    };
    let repo = found.map(|r| r.repo);
    Ok(IntegrationsStatus { provider, repo, has_token, server })
}

/// PAT-validation adapter: uses the configured self-hosted
/// server root when set (API base derived via `api_base`), the cloud
/// default otherwise. Shared by both connect commands so validation
/// always hits the same API the repo commands will.
fn hosting_connect_adapter(
    state: &State<'_, AppInner>,
    p: gud_integrations::Provider,
    token: &str,
) -> Result<Box<dyn HostingAdapter>, String> {
    let root = {
        let s = state.settings.lock().map_err(|e| e.to_string())?;
        match p {
            gud_integrations::Provider::GitHub => s.hosting.github_base_url.clone(),
            gud_integrations::Provider::GitLab => s.hosting.gitlab_base_url.clone(),
            // Cloud-only provider — no server-root setting exists, so
            // validation always hits bitbucket.org.
            gud_integrations::Provider::Bitbucket => None,
            // Cloud-only provider — validation
            // always hits dev.azure.com.
            gud_integrations::Provider::AzureDevOps => None,
            gud_integrations::Provider::Codeberg => None,
        }
    };
    let api_base = match root.as_deref() {
        Some(root) => Some(gud_integrations::api_base(p, root).map_err(|e| e.to_string())?),
        None => None,
    };
    build_hosting_adapter(p, api_base, token.to_string())
}

/// Validate a PAT against the real API BEFORE storing it (whoami), so
/// the UI never keeps a dead token. Returns the account login. With a
/// self-hosted server configured, validation hits that server.
#[tauri::command]
async fn github_connect(state: State<'_, AppInner>, token: String) -> Result<String, String> {
    let token = token.trim().to_string();
    let adapter = hosting_connect_adapter(&state, gud_integrations::Provider::GitHub, &token)?;
    let vault = state.vault()?;
    let user = adapter.whoami().await.map_err(|e| e.to_string())?;
    state.store_token(&vault, "github", &token)?;
    Ok(user.login)
}

#[tauri::command]
fn github_disconnect(state: State<'_, AppInner>) -> Result<(), String> {
    state.vault()?.delete_token("github").map_err(|e| e.to_string())
}

/// Local-only: whether a GitHub token is stored (Settings → Integrations
/// status line; no repo path needed, no network).
#[tauri::command]
fn github_token_status(state: State<'_, AppInner>) -> bool {
    state.vault().is_ok_and(|vault| vault.token("github").is_some())
}

/// GitLab mirror of `github_connect`: same validate-then-store
/// contract, `whoami()` is GitLab's `GET /user`; self-hosted servers validate
/// against the configured root.
#[tauri::command]
async fn gitlab_connect(state: State<'_, AppInner>, token: String) -> Result<String, String> {
    let token = token.trim().to_string();
    let adapter = hosting_connect_adapter(&state, gud_integrations::Provider::GitLab, &token)?;
    let vault = state.vault()?;
    let user = adapter.whoami().await.map_err(|e| e.to_string())?;
    state.store_token(&vault, "gitlab", &token)?;
    Ok(user.login)
}

#[tauri::command]
fn gitlab_disconnect(state: State<'_, AppInner>) -> Result<(), String> {
    state.vault()?.delete_token("gitlab").map_err(|e| e.to_string())
}

/// Local-only: whether a GitLab token is stored.
#[tauri::command]
fn gitlab_token_status(state: State<'_, AppInner>) -> bool {
    state.vault().is_ok_and(|vault| vault.token("gitlab").is_some())
}

/// Bitbucket mirror of `github_connect`: same
/// validate-then-store contract; the token is an API token.
#[tauri::command]
async fn bitbucket_connect(state: State<'_, AppInner>, token: String) -> Result<String, String> {
    let token = token.trim().to_string();
    let adapter = hosting_connect_adapter(&state, gud_integrations::Provider::Bitbucket, &token)?;
    let vault = state.vault()?;
    let user = adapter.whoami().await.map_err(|e| e.to_string())?;
    state.store_token(&vault, "bitbucket", &token)?;
    Ok(user.login)
}

#[tauri::command]
fn bitbucket_disconnect(state: State<'_, AppInner>) -> Result<(), String> {
    state.vault()?.delete_token("bitbucket").map_err(|e| e.to_string())
}

/// Local-only: whether a Bitbucket token is stored.
#[tauri::command]
fn bitbucket_token_status(state: State<'_, AppInner>) -> bool {
    state.vault().is_ok_and(|vault| vault.token("bitbucket").is_some())
}

/// Azure DevOps mirror of `github_connect`: same
/// validate-then-store contract; the token is a personal access token
/// (HTTP Basic with the EMPTY username, inside the adapter), checked in the
/// organization it was made for.
#[tauri::command]
async fn azure_connect(
    state: State<'_, AppInner>,
    organization: String,
    token: String,
) -> Result<String, String> {
    let token = token.trim().to_string();
    let adapter = gud_integrations::AzureDevOpsAdapter::new(&token)
        .and_then(|adapter| adapter.for_organization(&organization))
        .map_err(|e| e.to_string())?;
    let vault = state.vault()?;
    let user = adapter.whoami().await.map_err(|e| e.to_string())?;
    state.store_token(&vault, "azure-devops", &token)?;
    remember_azure_organization(&state, &vault, &adapter)?;
    Ok(user.login)
}

fn remember_azure_organization(
    state: &AppInner,
    vault: &gud_store::Vault,
    adapter: &gud_integrations::AzureDevOpsAdapter,
) -> Result<(), String> {
    let organization = adapter.organization().map(String::from);
    state.update_settings(vault.profile(), |s| s.hosting.azure_organization = organization)
}

/// The organization the stored token belongs to. Unknown when it was
/// connected before GitGud 0.1.3.
#[tauri::command]
fn azure_organization(state: State<'_, AppInner>) -> Result<Option<String>, String> {
    Ok(state.settings.lock().map_err(|e| e.to_string())?.hosting.azure_organization.clone())
}

/// Names the organization of a token that is stored already.
#[tauri::command]
async fn azure_set_organization(state: State<'_, AppInner>, organization: String) -> Result<(), String> {
    let vault = state.vault()?;
    let token = vault.token("azure-devops").ok_or("Azure DevOps is not connected")?;
    let adapter = gud_integrations::AzureDevOpsAdapter::new(&token)
        .and_then(|adapter| adapter.for_organization(&organization))
        .map_err(|e| e.to_string())?;
    adapter.whoami().await.map_err(|e| e.to_string())?;
    remember_azure_organization(&state, &vault, &adapter)
}

#[tauri::command]
fn azure_disconnect(state: State<'_, AppInner>) -> Result<(), String> {
    state.vault()?.delete_token("azure-devops").map_err(|e| e.to_string())
}

/// Local-only: whether an Azure DevOps PAT is stored.
#[tauri::command]
fn azure_token_status(state: State<'_, AppInner>) -> bool {
    state.vault().is_ok_and(|vault| vault.token("azure-devops").is_some())
}

/// Codeberg mirror of `github_connect`; the token is an access token from
/// the account's application settings.
#[tauri::command]
async fn codeberg_connect(state: State<'_, AppInner>, token: String) -> Result<String, String> {
    let token = token.trim().to_string();
    let adapter = hosting_connect_adapter(&state, gud_integrations::Provider::Codeberg, &token)?;
    let vault = state.vault()?;
    let user = adapter.whoami().await.map_err(|e| e.to_string())?;
    state.store_token(&vault, "codeberg", &token)?;
    Ok(user.login)
}

#[tauri::command]
fn codeberg_disconnect(state: State<'_, AppInner>) -> Result<(), String> {
    state.vault()?.delete_token("codeberg").map_err(|e| e.to_string())
}

/// Local-only: whether a Codeberg token is stored.
#[tauri::command]
fn codeberg_token_status(state: State<'_, AppInner>) -> bool {
    state.vault().is_ok_and(|vault| vault.token("codeberg").is_some())
}

// ---- Jira issue tracking (Phase 6 part 6j) ----
//
// Jira is the first issue-tracker integration: it is NOT a
// `HostingAdapter` (no git hosting, string issue keys) — it implements
// `IssueTrackerAdapter`. Site URL + account email are non-secret
// config (`Settings.jira`, settings.toml); the API token / PAT is the
// keyring secret (target `"jira"`, kind `int` like the hosting PATs).

/// Jira connection state for the Settings panel. LOCAL ONLY (no
/// network) — safe to call whenever the panel opens.
#[derive(Serialize)]
struct JiraStatus {
    connected: bool,
    site_url: Option<String>,
    email: Option<String>,
}

/// Normalize a site URL for storage: trim, strip trailing slashes.
/// Scheme/host validation happens in `JiraAdapter::new` (its error
/// text is the actionable one).
fn normalize_jira_site(site: &str) -> String {
    site.trim().trim_end_matches('/').to_string()
}

/// Build the adapter from stored settings + token. `Err` when Jira is
/// not connected (missing token or site URL) — every data command
/// starts here.
fn jira_adapter(state: &State<'_, AppInner>) -> Result<gud_integrations::JiraAdapter, String> {
    let (site, email) = {
        let s = state.settings.lock().map_err(|e| e.to_string())?;
        (s.jira.site_url.clone(), s.jira.email.clone())
    };
    let token = state
        .vault()?
        .token("jira")
        .ok_or("Jira is not connected — add your site URL and API token in Settings → Integrations")?;
    let site = site.ok_or("Jira is not connected — no site URL stored")?;
    gud_integrations::JiraAdapter::new(site, email, token).map_err(|e| e.to_string())
}

/// `"open"` | `"closed"` → [`IssueState`]; anything else (including
/// `None` = "all") → `None` (no status clause in the JQL).
fn jira_state_filter(s: Option<&str>) -> Option<IssueState> {
    match s {
        Some("open") => Some(IssueState::Open),
        Some("closed") => Some(IssueState::Closed),
        _ => None,
    }
}

#[tauri::command]
fn jira_status(state: State<'_, AppInner>) -> JiraStatus {
    let s = state.settings.lock().expect("settings mutex poisoned");
    JiraStatus {
        connected: s.vault().token("jira").is_some(),
        site_url: s.jira.site_url.clone(),
        email: s.jira.email.clone(),
    }
}

/// Validate against the real API BEFORE storing (whoami), so the UI
/// never keeps a dead token — the connect contract every provider
/// follows. Cloud sites need the account email (Basic-auth username);
/// Server/DC sites ignore it.
#[tauri::command]
async fn jira_connect(
    state: State<'_, AppInner>,
    site_url: String,
    email: String,
    token: String,
) -> Result<String, String> {
    let site = normalize_jira_site(&site_url);
    let email = email.trim().to_string();
    let email = if email.is_empty() { None } else { Some(email) };
    let token = token.trim().to_string();
    let adapter = gud_integrations::JiraAdapter::new(site.clone(), email.clone(), token.clone())
        .map_err(|e| e.to_string())?;
    let vault = state.vault()?;
    let user = adapter.whoami().await.map_err(|e| e.to_string())?;
    state.store_token(&vault, "jira", &token)?;
    state.update_settings(vault.profile(), |s| {
        s.jira.site_url = Some(site);
        s.jira.email = email;
    })?;
    Ok(user.login)
}

#[tauri::command]
fn jira_disconnect(state: State<'_, AppInner>) -> Result<(), String> {
    // Best-effort keyring removal: a missing entry is not a failure —
    // disconnect must always clear the stored config (unlike the
    // hosting disconnects, Jira also owns non-secret settings).
    let _ = state.vault()?.delete_token("jira");
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    s.jira.site_url = None;
    s.jira.email = None;
    s.save().map_err(|e| e.to_string())
}

/// Local-only: whether a Jira token is stored.
#[tauri::command]
fn jira_token_status(state: State<'_, AppInner>) -> bool {
    state.vault().is_ok_and(|vault| vault.token("jira").is_some())
}

/// Issue list for the Jira tab. `state` None/"all" = every state;
/// `limit` clamps to the provider's page cap inside the adapter.
#[tauri::command]
async fn jira_list(
    state: State<'_, AppInner>,
    mine: bool,
    state_filter: Option<String>,
    project: Option<String>,
    text: Option<String>,
    limit: Option<u64>,
) -> Result<Vec<gud_integrations::TrackerIssue>, String> {
    let adapter = jira_adapter(&state)?;
    let query = gud_integrations::IssueQuery {
        mine,
        state: jira_state_filter(state_filter.as_deref()),
        project: project.map(|p| p.trim().to_string()).filter(|p| !p.is_empty()),
        text: text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()),
    };
    let issues =
        adapter.list_issues(&query, limit.unwrap_or(50) as usize).await.map_err(|e| e.to_string())?;
    Ok(issues)
}

/// One issue with transitions expanded (the detail pane reads them off
/// this value).
#[tauri::command]
async fn jira_issue(
    state: State<'_, AppInner>,
    key: String,
) -> Result<gud_integrations::TrackerIssue, String> {
    let adapter = jira_adapter(&state)?;
    adapter.get_issue(&key).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn jira_transitions(
    state: State<'_, AppInner>,
    key: String,
) -> Result<Vec<gud_integrations::StatusTransition>, String> {
    let adapter = jira_adapter(&state)?;
    adapter.list_transitions(&key).await.map_err(|e| e.to_string())
}

/// Move an issue to a transition's target state; Ok(()) = the workflow
/// accepted it (fire-and-confirm, the Azure merge precedent).
#[tauri::command]
async fn jira_transition(
    state: State<'_, AppInner>,
    key: String,
    transition_id: String,
) -> Result<(), String> {
    let adapter = jira_adapter(&state)?;
    adapter.transition_issue(&key, &transition_id).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn jira_list_comments(
    state: State<'_, AppInner>,
    key: String,
) -> Result<Vec<gud_integrations::Comment>, String> {
    let adapter = jira_adapter(&state)?;
    adapter.list_comments(&key).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn jira_add_comment(
    state: State<'_, AppInner>,
    key: String,
    body: String,
) -> Result<gud_integrations::Comment, String> {
    let adapter = jira_adapter(&state)?;
    adapter.add_comment(&key, &body).await.map_err(|e| e.to_string())
}

// ---- Trello issue tracking (Phase 6 part 6k) ----
//
// Second `IssueTrackerAdapter`: boards are the scope, a card's list
// is its status. The API key is public-by-Trello's-own-docs
// (`Settings.trello`, settings.toml — like the OAuth client IDs);
// the user token is the keyring secret (target `"trello"`, kind `int`).

/// Trello connection state for the Settings panel. LOCAL ONLY (no
/// network) — safe to call whenever the panel opens.
#[derive(Serialize)]
struct TrelloStatus {
    connected: bool,
    api_key: Option<String>,
}

/// Build the adapter from stored settings + token. `Err` when Trello
/// is not connected (missing token or API key) — every data command
/// starts here.
fn trello_adapter(state: &State<'_, AppInner>) -> Result<gud_integrations::TrelloAdapter, String> {
    let api_key = {
        let s = state.settings.lock().map_err(|e| e.to_string())?;
        s.trello.api_key.clone()
    };
    let token = state
        .vault()?
        .token("trello")
        .ok_or("Trello is not connected — add your API key and token in Settings → Integrations")?;
    let api_key = api_key.ok_or("Trello is not connected — no API key stored")?;
    gud_integrations::TrelloAdapter::new(api_key, token).map_err(|e| e.to_string())
}

#[tauri::command]
fn trello_status(state: State<'_, AppInner>) -> TrelloStatus {
    let s = state.settings.lock().expect("settings mutex poisoned");
    TrelloStatus { connected: s.vault().token("trello").is_some(), api_key: s.trello.api_key.clone() }
}

/// Validate against the real API BEFORE storing (whoami, `GET
/// /members/me`), so the UI never keeps a dead token — the connect
/// contract every provider follows.
#[tauri::command]
async fn trello_connect(
    state: State<'_, AppInner>,
    api_key: String,
    token: String,
) -> Result<String, String> {
    let api_key = api_key.trim().to_string();
    let token = token.trim().to_string();
    let adapter =
        gud_integrations::TrelloAdapter::new(api_key.clone(), token.clone()).map_err(|e| e.to_string())?;
    let vault = state.vault()?;
    let user = adapter.whoami().await.map_err(|e| e.to_string())?;
    state.store_token(&vault, "trello", &token)?;
    state.update_settings(vault.profile(), |s| {
        s.trello.api_key = Some(api_key);
    })?;
    Ok(user.login)
}

#[tauri::command]
fn trello_disconnect(state: State<'_, AppInner>) -> Result<(), String> {
    // Best-effort keyring removal: a missing entry is not a failure —
    // disconnect must always clear the stored config (Trello also
    // owns the non-secret API key).
    let _ = state.vault()?.delete_token("trello");
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    s.trello.api_key = None;
    s.save().map_err(|e| e.to_string())
}

/// Local-only: whether a Trello token is stored.
#[tauri::command]
fn trello_token_status(state: State<'_, AppInner>) -> bool {
    state.vault().is_ok_and(|vault| vault.token("trello").is_some())
}

/// The member's open boards — the Trello tab's scope picker.
#[tauri::command]
async fn trello_boards(state: State<'_, AppInner>) -> Result<Vec<gud_integrations::TrelloBoard>, String> {
    let adapter = trello_adapter(&state)?;
    adapter.boards().await.map_err(|e| e.to_string())
}

/// Card list for the Trello tab. `board` is the scope (required —
/// the adapter errors with an actionable hint when missing);
/// `state_filter` None/"all" = open + closed merged.
#[tauri::command]
async fn trello_list(
    state: State<'_, AppInner>,
    board: Option<String>,
    state_filter: Option<String>,
    text: Option<String>,
    limit: Option<u64>,
) -> Result<Vec<gud_integrations::TrackerIssue>, String> {
    let adapter = trello_adapter(&state)?;
    let query = gud_integrations::IssueQuery {
        mine: false, // cards have members, not assignees
        state: match state_filter.as_deref() {
            Some("open") => Some(IssueState::Open),
            Some("closed") => Some(IssueState::Closed),
            _ => None,
        },
        project: board.map(|b| b.trim().to_string()).filter(|b| !b.is_empty()),
        text: text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()),
    };
    let issues =
        adapter.list_issues(&query, limit.unwrap_or(50) as usize).await.map_err(|e| e.to_string())?;
    Ok(issues)
}

/// One card with transitions expanded (the detail pane's move-to
/// dropdown reads them off this value).
#[tauri::command]
async fn trello_issue(
    state: State<'_, AppInner>,
    key: String,
) -> Result<gud_integrations::TrackerIssue, String> {
    let adapter = trello_adapter(&state)?;
    adapter.get_issue(&key).await.map_err(|e| e.to_string())
}

/// The board's open lists minus the card's current one (a move to
/// the same list is a no-op).
#[tauri::command]
async fn trello_lists(
    state: State<'_, AppInner>,
    key: String,
) -> Result<Vec<gud_integrations::StatusTransition>, String> {
    let adapter = trello_adapter(&state)?;
    adapter.list_transitions(&key).await.map_err(|e| e.to_string())
}

/// Move a card to another list; Ok(()) = Trello confirmed the move
/// (fire-and-confirm, the Azure/Jira precedent).
#[tauri::command]
async fn trello_move(state: State<'_, AppInner>, key: String, list_id: String) -> Result<(), String> {
    let adapter = trello_adapter(&state)?;
    adapter.transition_issue(&key, &list_id).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn trello_list_comments(
    state: State<'_, AppInner>,
    key: String,
) -> Result<Vec<gud_integrations::Comment>, String> {
    let adapter = trello_adapter(&state)?;
    adapter.list_comments(&key).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn trello_add_comment(
    state: State<'_, AppInner>,
    key: String,
    body: String,
) -> Result<gud_integrations::Comment, String> {
    let adapter = trello_adapter(&state)?;
    adapter.add_comment(&key, &body).await.map_err(|e| e.to_string())
}

// ---- OAuth browser sign-in ----
//
// Client IDs are public config → settings.json (`Settings.oauth`);
// access tokens go to the OS credential store like PATs. The flow
// itself lives in `gud_integrations::oauth` — this is glue only:
// client-ID check → approval in the browser → token → whoami validation →
// keyring.

/// OAuth client IDs for the Integrations panel.
#[derive(Serialize)]
struct OAuthClientIds {
    github: Option<String>,
    gitlab: Option<String>,
}

#[tauri::command]
fn oauth_client_ids(state: State<'_, AppInner>) -> OAuthClientIds {
    let s = state.settings.lock().expect("settings mutex poisoned");
    OAuthClientIds { github: s.oauth.github_client_id.clone(), gitlab: s.oauth.gitlab_client_id.clone() }
}

/// Store (or clear, with an empty string) a provider's OAuth client ID.
#[tauri::command]
fn oauth_set_client_id(state: State<'_, AppInner>, provider: String, id: String) -> Result<(), String> {
    let id = id.trim().to_string();
    let cleaned = if id.is_empty() { None } else { Some(id) };
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    match provider.as_str() {
        "github" => s.oauth.github_client_id = cleaned,
        "gitlab" => s.oauth.gitlab_client_id = cleaned,
        other => return Err(format!("unknown provider: {other} (expected github or gitlab)")),
    }
    s.save().map_err(|e| e.to_string())
}

/// Full browser sign-in: returns the account login, or nothing when it was
/// cancelled. What the user has to do meanwhile arrives as a `gud://sign-in`
/// event: the page to open and, for GitHub, the code to type there.
#[tauri::command]
async fn oauth_login(state: State<'_, AppInner>, provider: String) -> Result<Option<String>, String> {
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    *state.sign_in.lock().map_err(|e| e.to_string())? = Some(stop);
    tokio::select! {
        result = sign_in(&state, &provider) => result.map(Some),
        _ = stopped => Ok(None),
    }
}

#[tauri::command]
fn oauth_cancel(state: State<'_, AppInner>) -> Result<(), String> {
    state.sign_in.lock().map_err(|e| e.to_string())?.take();
    Ok(())
}

async fn sign_in(state: &AppInner, provider: &str) -> Result<String, String> {
    use gud_integrations::{oauth, Provider};
    let (p, client_id) = {
        let s = state.settings.lock().map_err(|e| e.to_string())?;
        match provider {
            "github" => (Provider::GitHub, s.oauth.github_client_id.clone()),
            "gitlab" => (Provider::GitLab, s.oauth.gitlab_client_id.clone()),
            other => return Err(format!("unknown provider: {other} (expected github or gitlab)")),
        }
    };
    let client_id = client_id
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| format!("no OAuth client ID configured for {}", provider_name(p)))?;
    // The browser round trip takes minutes; the token belongs to the profile
    // that asked for it.
    let vault = state.vault()?;
    let tell = |url: &str, code: Option<&str>| {
        let code = code.map(Into::into);
        state.events.send(Event::SignIn { provider: provider.into(), url: url.into(), code });
    };
    let (token, adapter): (_, Box<dyn HostingAdapter>) = if provider == "github" {
        let device = oauth::request_device_code(&client_id).await.map_err(|e| e.to_string())?;
        // The page asks for the code, so the user opens it after seeing it.
        tell(&device.verification_uri, Some(&device.user_code));
        let token =
            oauth::wait_for_device(&client_id, &device).await.map_err(|e| e.to_string())?.access_token;
        let adapter = GitHubAdapter::new(&token).map_err(|e| e.to_string())?;
        (token, Box::new(adapter))
    } else {
        let pkce = oauth::Pkce::generate();
        let url = oauth::authorize_url(p, &client_id, &pkce).map_err(|e| e.to_string())?;
        tell(&url, None);
        open_in_browser(url)?;
        let code =
            oauth::wait_for_redirect(oauth::OAUTH_CALLBACK_PORT, &pkce.state, Duration::from_secs(600))
                .await
                .map_err(|e| e.to_string())?;
        let token = oauth::exchange_token(p, &client_id, &code, &pkce.verifier)
            .await
            .map_err(|e| e.to_string())?
            .access_token;
        let adapter = gud_integrations::GitLabAdapter::new(&token).map_err(|e| e.to_string())?;
        (token, Box::new(adapter))
    };
    // Validate, then store, like the pasted tokens.
    let account = adapter.whoami().await.map_err(|e| e.to_string())?;
    state.store_token(&vault, provider_key(p), &token)?;
    Ok(account.login)
}

// ---- Self-hosted servers (Phase 5 part 5n) ----
//
// Server root URLs are public config → settings (`Settings.hosting`);
// origins on those hosts resolve to the provider with a derived API
// base (`gud_integrations::resolve_hosting`). Tokens stay in the OS
// credential store. OAuth sign-in targets the cloud providers only
// (custom-server OAuth is out of scope).

/// Configured self-hosted server roots for the Integrations panel.
#[derive(Serialize)]
struct HostingServers {
    github: Option<String>,
    gitlab: Option<String>,
}

#[tauri::command]
fn hosting_servers(state: State<'_, AppInner>) -> HostingServers {
    let s = state.settings.lock().expect("settings mutex poisoned");
    HostingServers { github: s.hosting.github_base_url.clone(), gitlab: s.hosting.gitlab_base_url.clone() }
}

/// Store (or clear, with an empty string) a provider's self-hosted
/// server root URL. Normalized via `gud_integrations::normalize_server_root`
/// (scheme required, trailing `/` stripped); the URL is config, not a
/// credential, so tokens are untouched.
#[tauri::command]
fn hosting_set_server(state: State<'_, AppInner>, provider: String, url: String) -> Result<(), String> {
    let normalized = gud_integrations::normalize_server_root(&url).map_err(|e| e.to_string())?;
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    match provider.as_str() {
        "github" => s.hosting.github_base_url = normalized,
        "gitlab" => s.hosting.gitlab_base_url = normalized,
        other => return Err(format!("unknown provider: {other} (expected github or gitlab)")),
    }
    s.save().map_err(|e| e.to_string())
}

/// Repositories of a connected account, to pick one to clone. Self-hosted
/// servers are used when configured.
#[tauri::command]
async fn list_account_repos(
    state: State<'_, AppInner>,
    provider: String,
) -> Result<Vec<gud_integrations::AccountRepo>, String> {
    let p = match provider.as_str() {
        "github" => gud_integrations::Provider::GitHub,
        "gitlab" => gud_integrations::Provider::GitLab,
        "bitbucket" => gud_integrations::Provider::Bitbucket,
        "azure" => gud_integrations::Provider::AzureDevOps,
        "codeberg" => gud_integrations::Provider::Codeberg,
        other => return Err(format!("unknown provider: {other}")),
    };
    let token = state
        .vault()?
        .token(provider_key(p))
        .ok_or_else(|| format!("{} is not connected", provider_name(p)))?;
    let adapter: Box<dyn HostingAdapter> = if p == gud_integrations::Provider::AzureDevOps {
        let organization = azure_organization(state.clone())?.unwrap_or_default();
        let adapter = gud_integrations::AzureDevOpsAdapter::new(&token)
            .and_then(|adapter| adapter.for_organization(&organization));
        Box::new(adapter.map_err(|e| e.to_string())?)
    } else {
        hosting_connect_adapter(&state, p, &token)?
    };
    adapter.list_account_repos(300).await.map_err(|e| format!("{}: {e}", provider_name(p)))
}

#[tauri::command]
async fn repo_pulls(
    state: State<'_, AppInner>,
    path: String,
    // `open` | `merged` | `closed`
    state_filter: String,
    limit: Option<u32>,
) -> Result<Vec<gud_integrations::PullRequest>, String> {
    let (adapter, repo) = hosting_adapter_for(&state, &path).await?;
    adapter
        .list_prs(&repo, pr_state_filter(&state_filter), limit.unwrap_or(50) as usize)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn repo_pr_merge(
    state: State<'_, AppInner>,
    path: String,
    number: u64,
    // `merge` | `squash` | `rebase`
    method: String,
) -> Result<(), String> {
    let (adapter, repo) = hosting_adapter_for(&state, &path).await?;
    let m = match method.as_str() {
        "squash" => MergeMethod::Squash,
        "rebase" => MergeMethod::Rebase,
        _ => MergeMethod::Merge,
    };
    adapter.merge_pr(&repo, number, m).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn repo_pr_comments(
    state: State<'_, AppInner>,
    path: String,
    number: u64,
) -> Result<Vec<gud_integrations::Comment>, String> {
    let (adapter, repo) = hosting_adapter_for(&state, &path).await?;
    adapter.list_comments(&repo, number).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn repo_pr_comment(
    state: State<'_, AppInner>,
    path: String,
    number: u64,
    body: String,
) -> Result<gud_integrations::Comment, String> {
    if body.trim().is_empty() {
        return Err("comment is empty".into());
    }
    let (adapter, repo) = hosting_adapter_for(&state, &path).await?;
    adapter.add_comment(&repo, number, &body).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn repo_pr_reviews(
    state: State<'_, AppInner>,
    path: String,
    number: u64,
) -> Result<Vec<gud_integrations::Review>, String> {
    let (adapter, repo) = hosting_adapter_for(&state, &path).await?;
    adapter.list_reviews(&repo, number).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn repo_pr_review(
    state: State<'_, AppInner>,
    path: String,
    number: u64,
    // `approve` | `request_changes` | `comment`
    review_state: String,
    body: String,
) -> Result<gud_integrations::Review, String> {
    let st = match review_state.as_str() {
        "approve" => gud_integrations::ReviewState::Approved,
        "request_changes" => gud_integrations::ReviewState::ChangesRequested,
        _ => gud_integrations::ReviewState::Commented,
    };
    // GitHub rejects a changes-request with no body (422); catch it here
    // with the same shape as the empty-comment guard above.
    if st == gud_integrations::ReviewState::ChangesRequested && body.trim().is_empty() {
        return Err("a request for changes needs a body".into());
    }
    let (adapter, repo) = hosting_adapter_for(&state, &path).await?;
    adapter.submit_review(&repo, number, st, &body).await.map_err(|e| e.to_string())
}

/// Stack membership for a PR: parent + children derived from
/// branch topology. Read-only, no guards.
#[tauri::command]
async fn repo_pr_stack(
    state: State<'_, AppInner>,
    path: String,
    number: u64,
) -> Result<gud_integrations::PrStack, String> {
    let (adapter, repo) = hosting_adapter_for(&state, &path).await?;
    adapter.pr_stack(&repo, number).await.map_err(|e| e.to_string())
}

// ---- Focus View (part 6g) ----
//
// One feed of pull requests across every open repo tab. GitGud has no
// account of its own to scope it by, so the open tabs are the scope.
// Per-repo failures become notes, never fatal.

/// Per-repo page size for the Focus scan (the Pulls tab uses 50;
/// Focus is a scan, not a deep list).
const FOCUS_PER_REPO: u32 = 25;

/// Cap on the merged feed (newest first).
const FOCUS_MAX_TOTAL: usize = 200;

/// One PR in the cross-repo feed, tagged with the repo tab it came from.
#[derive(Serialize)]
struct FocusPr {
    repo_path: String,
    repo_name: String,
    pr: gud_integrations::PullRequest,
}

/// Merged Focus feed: items newest-first + per-repo skip notes.
#[derive(Serialize)]
struct FocusFeed {
    items: Vec<FocusPr>,
    notes: Vec<String>,
}

/// One repo's slice of the feed, or the note explaining why it was
/// skipped (bad origin, not connected, API failure).
struct FocusPart {
    repo_path: String,
    repo_name: String,
    prs: Vec<gud_integrations::PullRequest>,
}

/// Display name for a repo path (last component; fallback: the full
/// path). Same semantics as the frontend's repoName().
fn focus_repo_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

/// Pure merge of the per-repo fan-out results: items sorted
/// by updated_at descending (RFC3339 — both providers emit UTC `Z`, so
/// lexicographic ≈ chronological), tie-break repo_path asc then number
/// desc (deterministic); truncated to FOCUS_MAX_TOTAL; notes sorted
/// (JoinSet completion order is nondeterministic).
fn merge_focus(parts: Vec<Result<FocusPart, String>>) -> FocusFeed {
    let mut items: Vec<FocusPr> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for part in parts {
        match part {
            Ok(p) => {
                let FocusPart { repo_path, repo_name, prs } = p;
                items.extend(prs.into_iter().map(|pr| FocusPr {
                    repo_path: repo_path.clone(),
                    repo_name: repo_name.clone(),
                    pr,
                }));
            }
            Err(note) => notes.push(note),
        }
    }
    items.sort_by(|a, b| {
        b.pr.updated_at
            .cmp(&a.pr.updated_at)
            .then_with(|| a.repo_path.cmp(&b.repo_path))
            .then_with(|| b.pr.number.cmp(&a.pr.number))
    });
    items.truncate(FOCUS_MAX_TOTAL);
    notes.sort();
    FocusFeed { items, notes }
}

/// Focus feed across the given repo paths. Parallel fan-out
/// via JoinSet — `#[async_trait]` makes the adapter futures Send, and
/// the tasks own everything they touch (State borrows can't be
/// spawned). Per-repo failures become notes. Read-only.
#[tauri::command]
async fn focus_prs(
    state: State<'_, AppInner>,
    paths: Vec<String>,
    // `open` | `merged` | `closed`
    state_filter: String,
    limit: Option<u32>,
) -> Result<FocusFeed, String> {
    let st = pr_state_filter(&state_filter);
    let per_repo = limit.unwrap_or(FOCUS_PER_REPO);
    // Snapshot what the tasks need — State borrows, tasks must own.
    let (gh_base, gl_base, vault, executor) = {
        let s = state.settings.lock().map_err(|e| e.to_string())?;
        (
            s.hosting.github_base_url.clone(),
            s.hosting.gitlab_base_url.clone(),
            s.vault(),
            state.executor.clone(),
        )
    };
    let mut set = tokio::task::JoinSet::new();
    for path in paths {
        let (executor, vault) = (executor.clone(), vault.clone());
        let (gh_base, gl_base) = (gh_base.clone(), gl_base.clone());
        set.spawn(async move {
            let name = focus_repo_name(&path);
            let remotes = ops::branch::remotes(&executor, std::path::Path::new(&path))
                .await
                .map_err(|e| format!("{name}: {e}"))?;
            let origin = remotes.iter().find(|r| r.name == "origin").map(|r| r.url.as_str()).unwrap_or("");
            let resolved = gud_integrations::resolve_hosting(origin, gh_base.as_deref(), gl_base.as_deref())
                .ok_or_else(|| {
                    format!("{name}: origin is not on a supported host or a configured self-hosted server")
                })?;
            let token = vault.token(provider_key(resolved.provider)).ok_or_else(|| {
                format!(
                    "{name}: {} is not connected — Settings → Integrations",
                    provider_name(resolved.provider)
                )
            })?;
            let adapter = build_hosting_adapter(resolved.provider, resolved.api_base, token)?;
            let prs = adapter
                .list_prs(&resolved.repo, st, per_repo as usize)
                .await
                .map_err(|e| format!("{name}: {e}"))?;
            Ok(FocusPart { repo_path: path, repo_name: name, prs })
        });
    }
    let mut parts = Vec::new();
    while let Some(joined) = set.join_next().await {
        match joined {
            Ok(part) => parts.push(part),
            Err(e) => parts.push(Err(format!("focus task failed: {e}"))),
        }
    }
    Ok(merge_focus(parts))
}

#[tauri::command]
async fn repo_issues(
    state: State<'_, AppInner>,
    path: String,
    // `open` | `closed`
    state_filter: String,
    limit: Option<u32>,
) -> Result<Vec<gud_integrations::Issue>, String> {
    let (adapter, repo) = hosting_adapter_for(&state, &path).await?;
    let st = if state_filter == "closed" { IssueState::Closed } else { IssueState::Open };
    adapter.list_issues(&repo, st, limit.unwrap_or(50) as usize).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn repo_issue_comments(
    state: State<'_, AppInner>,
    path: String,
    number: u64,
) -> Result<Vec<gud_integrations::Comment>, String> {
    let (adapter, repo) = hosting_adapter_for(&state, &path).await?;
    adapter.list_issue_comments(&repo, number).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn repo_issue_comment(
    state: State<'_, AppInner>,
    path: String,
    number: u64,
    body: String,
) -> Result<gud_integrations::Comment, String> {
    let (adapter, repo) = hosting_adapter_for(&state, &path).await?;
    adapter.add_issue_comment(&repo, number, &body).await.map_err(|e| e.to_string())
}

// ---- worktrees (Phase 3 part 6) ----

#[tauri::command]
async fn repo_worktree_list(
    state: State<'_, AppInner>,
    path: String,
) -> Result<Vec<ops::worktree::WorktreeInfo>, String> {
    ops::worktree::worktree_list(&state.executor, std::path::Path::new(&path))
        .await
        .map_err(|e| e.to_string())
}

/// Normalize a Windows path for comparison (git reports forward slashes;
/// the frontend may send backslashes; case differs by drive letter etc.).
fn norm_path(p: &str) -> String {
    p.replace('\\', "/").to_lowercase()
}

#[tauri::command]
async fn repo_worktree_add(
    state: State<'_, AppInner>,
    path: String,
    dir: String,
    branch: Option<String>,
    base: Option<String>,
    detach: bool,
) -> Result<RemoteOpOutput, String> {
    let dir = dir.trim().to_string();
    if dir.is_empty() {
        return Err("worktree needs a target directory".into());
    }
    // Cheap guard before git's own (clearer message than git's).
    if norm_path(&dir) == norm_path(&path) {
        return Err("that is the repository itself — pick a different directory".into());
    }
    let run = ops::worktree::worktree_add(
        &state.executor,
        std::path::Path::new(&path),
        &dir,
        branch.as_deref(),
        base.as_deref(),
        detach,
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

#[tauri::command]
async fn repo_worktree_remove(
    state: State<'_, AppInner>,
    path: String,
    dir: String,
    force: bool,
) -> Result<RemoteOpOutput, String> {
    if norm_path(dir.trim()) == norm_path(&path) {
        return Err("cannot remove the repository's own worktree".into());
    }
    let run = ops::worktree::worktree_remove(&state.executor, std::path::Path::new(&path), dir.trim(), force)
        .await
        .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

#[tauri::command]
async fn repo_worktree_prune(state: State<'_, AppInner>, path: String) -> Result<RemoteOpOutput, String> {
    let run = ops::worktree::worktree_prune(&state.executor, std::path::Path::new(&path))
        .await
        .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

// ---- tags (Phase 3 part 7) ----

#[tauri::command]
async fn repo_tags(state: State<'_, AppInner>, path: String) -> Result<Vec<ops::tag::TagInfo>, String> {
    ops::tag::tags(&state.executor, std::path::Path::new(&path)).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn repo_tag_create(
    state: State<'_, AppInner>,
    path: String,
    name: String,
    target: Option<String>,
    message: Option<String>,
    force: bool,
) -> Result<RemoteOpOutput, String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("tag needs a name".into());
    }
    let run = ops::tag::create_tag(
        &state.executor,
        std::path::Path::new(&path),
        &name,
        target.as_deref(),
        message.as_deref(),
        force,
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

#[tauri::command]
async fn repo_tag_delete(
    state: State<'_, AppInner>,
    path: String,
    name: String,
) -> Result<RemoteOpOutput, String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("tag needs a name".into());
    }
    let run = ops::tag::delete_tag(&state.executor, std::path::Path::new(&path), &name)
        .await
        .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

#[tauri::command]
async fn repo_push_tags(
    state: State<'_, AppInner>,
    path: String,
    remote: Option<String>,
) -> Result<RemoteOpOutput, String> {
    let _turn = state.remote_turn(&path).await;
    let run =
        ops::tag::push_tags(&state.executor, std::path::Path::new(&path), remote.as_deref().unwrap_or(""))
            .await
            .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

// ---- reflog (Phase 3 part 8) ----

#[tauri::command]
async fn repo_reflog(
    state: State<'_, AppInner>,
    path: String,
    target: Option<String>,
) -> Result<Vec<ops::reflog::ReflogEntry>, String> {
    ops::reflog::reflog(&state.executor, std::path::Path::new(&path), target.as_deref())
        .await
        .map_err(|e| e.to_string())
}

// ---- submodules (Phase 3 part 9) ----

#[tauri::command]
async fn repo_submodules(
    state: State<'_, AppInner>,
    path: String,
) -> Result<Vec<ops::submodule::SubmoduleInfo>, String> {
    ops::submodule::submodules(&state.executor, std::path::Path::new(&path)).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn repo_submodule_update(
    state: State<'_, AppInner>,
    path: String,
    submodule: Option<String>,
    init: bool,
    remote: bool,
    force: bool,
) -> Result<RemoteOpOutput, String> {
    let run = ops::submodule::submodule_update(
        &state.executor,
        std::path::Path::new(&path),
        submodule.as_deref(),
        init,
        remote,
        force,
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(remote_out(run))
}

// ---------------------------------------------------------------------------
// Embedded terminal (Phase 4 part 2).
//
// Sessions live in `AppInner::terms`, keyed by an app-assigned id. Each open
// also spawns an emitter thread that pumps PTY output to the frontend until
// the shell exits.
// ---------------------------------------------------------------------------

static NEXT_TERM_ID: AtomicU64 = AtomicU64::new(1);

fn lookup_term(state: &State<'_, AppInner>, id: &str) -> Result<Arc<PtySession>, String> {
    let terms = state.terms.lock().map_err(|e| e.to_string())?;
    terms.get(id).map(|(_, session)| Arc::clone(session)).ok_or_else(|| format!("unknown terminal: {id}"))
}

/// Pump one session's output to the frontend until the shell exits, then
/// emit `gud://terminal-exit` and drop the session from the map. Runs on a
/// plain std thread (blocking `recv`); a sink can be used from any thread.
fn spawn_terminal_emitter(app: AppHandle, events: Arc<dyn EventSink>, id: String, session: Arc<PtySession>) {
    thread::spawn(move || {
        loop {
            match session.recv(Duration::from_millis(100)) {
                Some(Output::Data(data)) => events.send(Event::TerminalOutput { id: id.clone(), data }),
                Some(Output::Eof) => break,
                None => {} // timeout; keep polling until EOF
            }
        }
        events.send(Event::TerminalExit { id: id.clone() });
        if let Some(state) = app.try_state::<AppInner>() {
            if let Ok(mut terms) = state.terms.lock() {
                terms.remove(&id);
            }
        }
    });
}

#[tauri::command]
fn terminal_open(
    state: State<'_, AppInner>,
    app: AppHandle,
    path: Option<String>,
    repo: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<String, String> {
    // Missing/absent path (or one that no longer exists) → the shell
    // inherits the app's cwd; a stale repo path must not brick the terminal.
    let cwd = path.map(PathBuf::from).filter(|p| p.is_dir());
    // The repo a session belongs to (part 3): explicit `repo`, else
    // the cwd, else a sentinel for "no repo" so close_repo never matches.
    let repo_path = repo.map(PathBuf::from).or_else(|| cwd.clone());
    // User's shell choice from the settings UI (part 4); `None` =
    // gud-terminal auto-detect (WT default profile → installed → ComSpec).
    let shell = {
        let s = state.settings.lock().map_err(|e| e.to_string())?;
        s.ui.terminal_shell.clone()
    };
    let session = PtySession::spawn(SpawnOpts {
        cols: cols.max(2),
        rows: rows.max(2),
        cwd,
        shell,
        ..Default::default()
    })
    .map_err(|e| e.to_string())?;
    let session = Arc::new(session);
    eprintln!("GitGud: terminal session spawned (pid={:?})", session.pid());
    let id = {
        let mut terms = state.terms.lock().map_err(|e| e.to_string())?;
        let id = format!("term-{}", NEXT_TERM_ID.fetch_add(1, Ordering::Relaxed));
        terms.insert(id.clone(), (repo_path.unwrap_or_default(), Arc::clone(&session)));
        id
    };
    spawn_terminal_emitter(app, state.events.clone(), id.clone(), session);
    Ok(id)
}

#[tauri::command]
fn terminal_write(state: State<'_, AppInner>, id: String, data: String) -> Result<(), String> {
    // Lock dropped before the (potentially blocking) pipe write.
    let session = lookup_term(&state, &id)?;
    session.send(data.as_bytes()).map_err(|e| e.to_string())
}

#[tauri::command]
fn terminal_resize(state: State<'_, AppInner>, id: String, cols: u16, rows: u16) -> Result<(), String> {
    let session = lookup_term(&state, &id)?;
    session.resize(cols.max(2), rows.max(2)).map_err(|e| e.to_string())
}

#[tauri::command]
fn terminal_close(state: State<'_, AppInner>, id: String) -> Result<(), String> {
    let session = {
        let mut terms = state.terms.lock().map_err(|e| e.to_string())?;
        terms.remove(&id).map(|(_, session)| session)
    };
    // Idempotent: unknown/already-gone ids are a no-op. A live session is
    // killed here; its emitter thread then sees EOF, emits
    // `gud://terminal-exit` and re-removes (no-op) from the map on its own.
    if let Some(session) = session {
        session.kill().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Register the `gitgud://` protocol handler for the current user. Mirrors
/// Electron's `setAsDefaultProtocolClient`: per-user
/// HKCU keys, no admin needed. Idempotent — rewritten on every launch so
/// the handler survives moving/upgrading the executable. Failure is
/// logged, never fatal (the app works fine without the protocol).
#[cfg(windows)]
fn register_protocol() {
    // winreg 0.56 API: `HKCU` predef key, `create_subkey` returns
    // (key, disposition), `set_value` takes any `ToRegValue` (`&str` ok).
    use winreg::HKCU;

    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("GitGud: protocol registration skipped (no exe path): {e}");
            return;
        }
    };
    let command = format!("\"{}\" \"%1\"", exe.display());
    let result = (|| -> std::io::Result<()> {
        let (root, _) = HKCU.create_subkey(r"Software\Classes\gitgud")?;
        root.set_value("", &"URL:GitGud")?;
        // The empty `URL Protocol` value is what makes Explorer/browser
        // treat the scheme as a URL protocol.
        root.set_value("URL Protocol", &"")?;
        let (open, _) = root.create_subkey(r"shell\open\command")?;
        open.set_value("", &command)?;
        Ok(())
    })();
    if let Err(e) = result {
        eprintln!("GitGud: gitgud:// protocol registration failed: {e}");
    }
}

#[cfg(not(windows))]
fn register_protocol() {}

fn main() {
    problems::note_panics();
    let hub = Arc::new(PromptHub::new());
    let rebase_hub = Arc::new(RebaseHub::new());
    let editor_hub = Arc::new(EditorHub::new());
    let executor = match resolve_askpass_bin() {
        Some(bin) => {
            // Port resolved lazily by the helper via the port file (the app
            // writes it in setup, before any git command can run).
            gud_git::GitExecutor::system().with_askpass(gud_git::AskpassConfig { bin, socket_port: None })
        }
        None => {
            eprintln!("GitGud: gud-askpass not found next to the executable; credential prompts disabled");
            gud_git::GitExecutor::system()
        }
    };
    let executor = match resolve_seqeditor_bin() {
        Some(bin) => executor.with_sequence_editor(gud_git::SequenceEditorConfig { bin, socket_port: None }),
        None => {
            eprintln!("GitGud: gud-seqeditor not found next to the executable; interactive rebase todo editing disabled");
            executor
        }
    };
    let executor = match resolve_editor_bin() {
        Some(bin) => executor.with_editor(gud_git::EditorConfig { bin, socket_port: None }),
        None => {
            eprintln!("GitGud: gud-editor not found next to the executable; commit-message editing disabled");
            executor
        }
    };
    // Startup diagnostics: which git binary the resolution chain picked - the
    // only "which git" surface until a diagnostics UI exists.
    eprintln!("GitGud: using git: {}", executor.bin().display());

    let profiles = Profiles::load();
    executor.set_scope(profile_commands::scope(&profiles));

    let sink = Arc::new(TauriSink::default());
    let events: Arc<dyn EventSink> = sink.clone();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updating::Ready::default())
        .plugin(tauri_plugin_single_instance::init(move |app, argv, _cwd| {
            // Second instance: forward its arguments to the running app.
            // argv[0] is the executable path — skip it. The
            // frontend is loaded by now, so events reach its listeners
            // (unlike the first-launch path, which uses `pending_open`).
            for arg in argv.iter().skip(1) {
                match uri::resolve_open_target(arg) {
                    Ok(path) => events.send(Event::OpenRepo { path }),
                    Err(reason) => eprintln!("GitGud: ignoring launch argument: {reason}"),
                }
            }
            // Bring the running window to the front: a second
            // launch focuses the existing instance.
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.unminimize();
                let _ = win.set_focus();
            }
        }))
        .manage(AppInner {
            events: sink.clone(),
            settings: Mutex::new(Settings::load_profile(&profiles.active)),
            profiles: Mutex::new(profiles),
            clones: Mutex::new(HashMap::new()),
            sign_in: Mutex::new(None),
            remote_turns: Mutex::default(),
            executor,
            ipc: Mutex::new(None),
            hub: hub.clone(),
            rebase_hub: rebase_hub.clone(),
            editor_hub: editor_hub.clone(),
            watcher: Mutex::new(HashMap::new()),
            terms: Mutex::new(HashMap::new()),
            pending_open: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            profile_commands::list_profiles,
            profile_commands::create_profile,
            profile_commands::update_profile,
            profile_commands::delete_profile,
            profile_commands::switch_profile,
            profile_commands::set_session,
            repo_commands::list_repos,
            repo_commands::clone_dir,
            repo_commands::clone_repo,
            repo_commands::cancel_clone,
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
            set_ui_settings,
            list_shells,
            check_for_updates,
            download_update,
            install_update,
            about,
            note_problem,
            recent_problems,
            open_problem_log,
            pick_folder,
            open_repo,
            close_repo,
            repo_status,
            repo_graph,
            gravatar_url,
            repo_diff,
            repo_diff_hunks,
            working_file_sides,
            commit_commands::commit_files,
            commit_commands::commit_file_sides,
            commit_commands::commit_message,
            commit_commands::commit_file_statuses,
            commit_commands::repo_blame,
            stage_hunk,
            unstage_hunk,
            stage_files,
            unstage_files,
            apply_patch,
            pick_file,
            commit,
            list_branches,
            list_remote_branches,
            create_branch,
            delete_branch,
            checkout_branch,
            rename_branch,
            set_upstream,
            list_remotes,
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
            repo_rebase_status,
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
            repo_cherry_pick,
            repo_cherry_pick_status,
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
            repo_pr_merge,
            pull_commands::pull_targets,
            pull_commands::pull_commits,
            pull_commands::create_pull,
            pull_commands::ai_generate_pull_request,
            repo_pr_comments,
            repo_pr_comment,
            repo_pr_reviews,
            repo_pr_review,
            repo_pr_stack,
            focus_prs,
            repo_issues,
            repo_issue_comments,
            repo_issue_comment,
            repo_worktree_list,
            repo_worktree_add,
            repo_worktree_remove,
            repo_worktree_prune,
            repo_tags,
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
            if let Some(window) = app.get_webview_window("main") {
                window_state::restore(&window);
                webview::watch(&window);
            }

            // `gitgud://` protocol handler for the current user:
            // idempotent, runs on every launch so the keys self-heal after
            // moves/upgrades. Failures are logged, never fatal.
            register_protocol();

            // First launch with a `gitgud://…` URI or plain repo path: the
            // single-instance plugin only forwards
            // *second*-instance argv, so resolve our own here and let the
            // frontend pull it once at boot (no event-timing race).
            let pending = std::env::args()
                .skip(1)
                .filter_map(|arg| match uri::resolve_open_target(&arg) {
                    Ok(path) => Some(path),
                    Err(reason) => {
                        eprintln!("GitGud: ignoring launch argument: {reason}");
                        None
                    }
                })
                .next();
            if let Some(path) = &pending {
                eprintln!("GitGud: launch argument opens repo {path}");
            }
            {
                let state = app.state::<AppInner>();
                *state.pending_open.lock().map_err(|e| e.to_string())? = pending;
            }

            // Helper socket service: announce the ephemeral port
            // so the `gud` CLI and askpass/seqeditor/editor helpers can find
            // a running instance.
            let svc = tauri::async_runtime::block_on(SocketService::start(AppHandler {
                cli: CliHandler { events: sink.clone() },
                askpass: prompts::AskPassHandler::new(sink.clone(), hub),
                seqeditor: rebase::SeqEditorHandler::new(sink.clone(), rebase_hub),
                editor: editor::EditorHandler::new(sink, editor_hub),
            }))
            .map_err(|e| e.to_string())?;
            let port = svc.port();
            gud_ipc::portfile::write(port).map_err(|e| e.to_string())?;
            let state = app.state::<AppInner>();
            let mut ipc = state.ipc.lock().map_err(|e| e.to_string())?;
            *ipc = Some(svc);
            eprintln!("GitGud socket service listening on 127.0.0.1:{port}");
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building GitGud");

    // Port-file cleanup on every exit path. `RunEvent::Exit` fires when the
    // event loop ends (window close / app exit); empirically the code after
    // `run` did NOT execute on window close, so the callback is primary and
    // the trailing clear is belt-and-braces (removing a missing file is a
    // no-op).
    app.run(|handle, event| {
        if let tauri::RunEvent::Exit = event {
            eprintln!("GitGud: event loop exiting; clearing port file");
            gud_ipc::portfile::clear();
            // Kill live terminals so no shell process outlives the app.
            if let Some(state) = handle.try_state::<AppInner>() {
                if let Ok(mut terms) = state.terms.lock() {
                    for (_, session) in terms.values() {
                        let _ = session.kill();
                    }
                    terms.clear();
                }
            }
        }
    });
    gud_ipc::portfile::clear();
}

#[cfg(test)]
mod hunk_selection_tests {
    use super::*;

    #[test]
    fn rejects_changed_or_renumbered_hunks() {
        let diff = gud_git::parse_file_diff("diff --git a/a b/a\n@@ -1 +1 @@\n-old\n+new\n");
        let hunk = &diff.hunks[0];
        assert!(displayed_hunk_patch(&diff, 0, Some(&hunk.header), Some(&hunk.lines)).is_ok());
        assert!(displayed_hunk_patch(&diff, 0, Some("@@ -2 +2 @@"), Some(&hunk.lines)).is_err());
        assert!(displayed_hunk_patch(&diff, 0, Some(&hunk.header), Some(&["+other".into()])).is_err());
        assert!(displayed_hunk_patch(&diff, 1, Some(&hunk.header), Some(&hunk.lines)).is_err());
    }
}

// Focus View pure helpers. The fan-out itself needs git
// + credentials, so it is covered by the CDP smoke, not hermetically.
#[cfg(test)]
mod focus_tests {
    use super::*;

    fn part(path: &str, prs: Vec<(u64, &str)>) -> Result<FocusPart, String> {
        Ok(FocusPart {
            repo_path: path.into(),
            repo_name: focus_repo_name(path),
            prs: prs
                .into_iter()
                .map(|(number, updated)| gud_integrations::PullRequest {
                    number,
                    title: format!("PR #{number}"),
                    state: PrState::Open,
                    author: gud_integrations::UserRef { login: "u".into(), avatar_url: None },
                    source_branch: "a".into(),
                    target_branch: "b".into(),
                    draft: false,
                    created_at: String::new(),
                    updated_at: updated.into(),
                    url: String::new(),
                    labels: vec![],
                    body: String::new(),
                })
                .collect(),
        })
    }

    #[test]
    fn focus_repo_name_variants() {
        assert_eq!(focus_repo_name("C:\\dev\\gitshot"), "gitshot");
        assert_eq!(focus_repo_name("C:\\dev\\gitshot\\"), "gitshot");
        assert_eq!(focus_repo_name("/home/u/repos/api"), "api");
        // Fallback: no file name (empty path) → the input itself.
        assert_eq!(focus_repo_name(""), "");
    }

    #[test]
    fn merge_focus_sorts_ties_and_collects_notes() {
        let parts = vec![
            part("/r/b", vec![(2, "2026-01-02T00:00:00Z"), (1, "2026-01-01T00:00:00Z")]),
            Err("b: nope".to_string()),
            part("/r/a", vec![(3, "2026-01-03T00:00:00Z"), (4, "2026-01-03T00:00:00Z")]),
            Err("a: also nope".to_string()),
        ];
        let feed = merge_focus(parts);
        // Newest first; the equal-timestamp pair tie-breaks repo_path
        // asc then number desc (#4 before #3); oldest last.
        let order: Vec<u64> = feed.items.iter().map(|i| i.pr.number).collect();
        assert_eq!(order, vec![4, 3, 2, 1]);
        // Notes sorted (JoinSet order is nondeterministic).
        assert_eq!(feed.notes, vec!["a: also nope", "b: nope"]);
    }

    #[test]
    fn merge_focus_truncates_to_cap() {
        let total = FOCUS_MAX_TOTAL as u64 + 5;
        let prs: Vec<(u64, &str)> = (0..total).map(|i| (i, "2026-01-01T00:00:00Z")).collect();
        let feed = merge_focus(vec![part("/r/x", prs)]);
        assert_eq!(feed.items.len(), FOCUS_MAX_TOTAL);
        // Equal timestamps + one repo → number desc; the cap keeps the
        // highest numbers (total-1 down to total-FOCUS_MAX_TOTAL).
        assert_eq!(feed.items[0].pr.number, total - 1);
        assert_eq!(feed.items[FOCUS_MAX_TOTAL - 1].pr.number, total - FOCUS_MAX_TOTAL as u64);
    }
}

#[cfg(test)]
mod graph_avatar_tests {
    use super::*;

    /// Known MD5 vector: md5("test") is the canonical Gravatar
    /// test hash.
    #[test]
    fn gravatar_url_known_vector() {
        assert_eq!(
            gravatar_url("test".to_string()),
            "https://www.gravatar.com/avatar/098f6bcd4621d373cade4e832627b4f6?d=404&s=40"
        );
    }

    #[test]
    fn gravatar_url_normalizes_and_rejects_empty() {
        // Gravatar spec: hash the trimmed, lowercased email — so case and
        // surrounding whitespace never split one identity into two URLs.
        assert_eq!(
            gravatar_url("  Test@Example.COM  ".to_string()),
            gravatar_url("test@example.com".to_string())
        );
        assert_eq!(gravatar_url("".to_string()), "");
        assert_eq!(gravatar_url("   ".to_string()), "");
    }
}

#[cfg(all(test, windows))]
mod tool_tests {
    use std::path::Path;
    use std::time::{Duration, Instant};

    use super::*;

    /// Let the template write what is staged over the file, and return the
    /// files that are there afterwards.
    async fn restore(template: &str, name: &str) -> Result<Vec<String>, String> {
        let dir = tempfile::tempdir().unwrap();
        let (repo, file) = (dir.path(), dir.path().join(name));
        let git = gud_git::GitExecutor::system();
        git.run_ok(repo, &["init", "-q"]).await.unwrap();
        git.run_ok(repo, &["config", "core.autocrlf", "false"]).await.unwrap();
        git.run_ok(repo, &["config", "difftool.restore.cmd", template]).await.unwrap();
        std::fs::write(&file, "staged").unwrap();
        git.run_ok(repo, &["add", "."]).await.unwrap();
        std::fs::write(&file, "changed").unwrap();
        let mode = ops::DiffMode::WorktreeVsIndex;
        let plan = ops::diff_tool_launch(&git, repo, Some("restore"), name, mode).await.unwrap();
        launch_tool(&plan)?;
        let start = Instant::now();
        while std::fs::read(&file).unwrap() != b"staged" {
            if start.elapsed() > Duration::from_secs(3) {
                return Err(format!("not restored, but there is {:?}", files(repo)));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        Ok(files(repo))
    }

    fn files(folder: &Path) -> Vec<String> {
        let entries = std::fs::read_dir(folder).unwrap();
        entries.map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|n| n != ".git").collect()
    }

    #[tokio::test]
    async fn a_file_name_is_never_a_command_for_cmd() {
        let mut wrong = Vec::new();
        for template in [
            r#"cmd /C copy /y "$REMOTE" "$LOCAL""#,
            r#"cmd /C copy /y $REMOTE $LOCAL"#,
            r#"cmd.exe /d /c "copy /y $REMOTE $LOCAL""#,
            r#"cmd /c 'copy /y "$REMOTE" "$LOCAL"'"#,
            r#"cmd /c type $REMOTE >$LOCAL && echo done"#,
        ] {
            // Never try %CMDCMDLINE% here: when this fails, cmd starts itself
            // again without end.
            for name in ["plain.txt", "with blank.txt", "a&b.txt", "a b&c.txt", "%OS%^(1)&b.txt"] {
                let result = restore(template, name).await;
                if result != Ok(vec![name.to_string()]) {
                    wrong.push(format!("{template} with {name}: {result:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
