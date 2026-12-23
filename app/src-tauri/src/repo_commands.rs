//! Finding and cloning repositories.

use std::path::{Path, PathBuf};

use gud_git::ops;
use gud_repos::RepoInfo;
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::AppInner;

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// The folder a typed or passed path means: `~` expanded, separators and
/// trailing slashes normalised, so one repository has one spelling.
pub fn normalize(path: &str) -> PathBuf {
    let path = path.trim();
    let expanded = match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            home().map(|h| h.join(rest.trim_start_matches(['/', '\\'])))
        }
        _ => None,
    };
    expanded.unwrap_or_else(|| PathBuf::from(path)).components().collect()
}

/// The repository a folder belongs to. Opening a subfolder opens the
/// repository around it.
pub async fn repo_root(state: &AppInner, path: &Path) -> Result<PathBuf, String> {
    if !path.is_dir() {
        return Err(format!("folder not found: {}", path.display()));
    }
    if path.join(".git").exists() {
        return Ok(path.to_path_buf());
    }
    let run = state.executor.run(path, &["rev-parse", "--show-toplevel"]).await.map_err(|e| e.to_string())?;
    let top = run.stdout.trim();
    if run.code == Some(0) && !top.is_empty() {
        return Ok(normalize(top));
    }
    if run.stderr.contains("not a git repository") || run.stderr.contains("must be run in a work tree") {
        return Err(format!("not a git repository: {}", path.display()));
    }
    Err(run.stderr.trim().to_string())
}

/// Repositories on disk: the folders around the ones this profile knows,
/// plus the roots configured in older versions.
#[tauri::command]
pub async fn list_repos(state: State<'_, AppInner>) -> Result<Vec<RepoInfo>, String> {
    let (roots, depth, known) = {
        let s = state.settings.lock().map_err(|e| e.to_string())?;
        let mut known: Vec<PathBuf> = s.recent_repos.iter().chain(&s.favorite_repos).cloned().collect();
        known.extend(
            s.session
                .iter()
                .flat_map(|session| &session.tabs)
                .filter(|tab| tab.parent.is_none())
                .map(|tab| PathBuf::from(&tab.path)),
        );
        known.extend(s.clone_dir.iter().map(|dir| dir.join("_")));
        (s.repo_roots.clone(), s.discover_depth, known)
    };
    tauri::async_runtime::spawn_blocking(move || {
        gud_repos::discover_near(&roots, depth, &known, home().as_deref())
    })
    .await
    .map_err(|e| e.to_string())
}

/// Where a clone goes unless told otherwise: the last destination, or the
/// folder that holds the most recent repository.
#[tauri::command]
pub fn clone_dir(state: State<'_, AppInner>) -> Result<String, String> {
    let s = state.settings.lock().map_err(|e| e.to_string())?;
    let recent = s.recent_repos.iter().find_map(|repo| repo.parent());
    let dir =
        s.clone_dir.as_deref().or(recent).filter(|dir| dir.is_dir()).map(Path::to_path_buf).or_else(home);
    Ok(dir.unwrap_or_default().display().to_string())
}

/// Clones and returns the new folder. Progress arrives as
/// `gud://clone-progress` events carrying `id`.
#[tauri::command]
pub async fn clone_repo(
    state: State<'_, AppInner>,
    app: AppHandle,
    id: String,
    url: String,
    parent: String,
    name: String,
) -> Result<String, String> {
    let parent = normalize(&parent);
    let profile = state.vault()?.profile().to_string();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    state.clones.lock().map_err(|e| e.to_string())?.insert(id.clone(), stop);
    let progress = |p: ops::CloneProgress| {
        let _ = app.emit("gud://clone-progress", json!({ "id": id, "line": p.line, "percent": p.percent }));
    };
    let cancel = async {
        if stopped.await.is_err() {
            std::future::pending::<()>().await; // nobody can cancel any more
        }
    };
    let result = ops::clone::clone(&state.executor, &url, &parent, &name, progress, cancel).await;
    if let Ok(mut clones) = state.clones.lock() {
        clones.remove(&id);
    }
    let path = result.map_err(|e| e.to_string())?.ok_or("clone cancelled")?;
    let _ = state.update_settings(&profile, |s| s.clone_dir = Some(parent)); // a convenience only
    Ok(path.display().to_string())
}

#[tauri::command]
pub fn cancel_clone(state: State<'_, AppInner>, id: String) -> Result<(), String> {
    if let Some(stop) = state.clones.lock().map_err(|e| e.to_string())?.remove(&id) {
        let _ = stop.send(()); // finished in the meantime
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_spelling_per_folder() {
        assert_eq!(normalize(" /src/app/ "), normalize("/src/app"));
        #[cfg(windows)]
        assert_eq!(normalize("C:/dev/app/").to_string_lossy(), r"C:\dev\app");
        assert_eq!(normalize("~/x"), home().unwrap().join("x").components().collect::<PathBuf>());
        assert_eq!(normalize("~x"), PathBuf::from("~x"));
    }
}
