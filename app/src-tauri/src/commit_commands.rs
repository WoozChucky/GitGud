//! Tauri commands for the commit-detail and blame views.
//!
//! Git operations live in `gud-git`; this module only adapts the app state
//! and serialized command results to the frontend.

use crate::AppInner;
use tauri::State;

/// Files a commit touched, using first-parent semantics for merges.
#[tauri::command]
pub(crate) async fn commit_files(
    state: State<'_, AppInner>,
    path: String,
    oid: String,
) -> Result<Vec<String>, String> {
    let repo = std::path::Path::new(&path);
    gud_git::commit_file_list(&state.executor, repo, &oid).await.map_err(|e| e.to_string())
}

/// Both sides of a commit's change to one file, for the Monaco diff view.
#[tauri::command]
pub(crate) async fn commit_file_sides(
    state: State<'_, AppInner>,
    path: String,
    oid: String,
    file: String,
) -> Result<gud_git::CommitFileSides, String> {
    let repo = std::path::Path::new(&path);
    gud_git::commit_file_sides(&state.executor, repo, &oid, &file).await.map_err(|e| e.to_string())
}

/// Full raw commit message (subject, body and trailers).
#[tauri::command]
pub(crate) async fn commit_message(
    state: State<'_, AppInner>,
    path: String,
    oid: String,
) -> Result<String, String> {
    let repo = std::path::Path::new(&path);
    gud_git::commit_message(&state.executor, repo, &oid).await.map_err(|e| e.to_string())
}

/// Per-file statuses for the commit-detail summary.
#[tauri::command]
pub(crate) async fn commit_file_statuses(
    state: State<'_, AppInner>,
    path: String,
    oid: String,
) -> Result<Vec<gud_git::CommitFileStatus>, String> {
    let repo = std::path::Path::new(&path);
    gud_git::commit_file_statuses(&state.executor, repo, &oid).await.map_err(|e| e.to_string())
}

/// Per-line blame for one file at one revision (lossy-decoded).
#[tauri::command]
pub(crate) async fn repo_blame(
    state: State<'_, AppInner>,
    path: String,
    oid: String,
    file: String,
) -> Result<Vec<gud_git::BlameLine>, String> {
    let repo = std::path::Path::new(&path);
    gud_git::blame_file(&state.executor, repo, &oid, &file).await.map_err(|e| e.to_string())
}
