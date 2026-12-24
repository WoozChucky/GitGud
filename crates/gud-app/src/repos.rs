//! Finding, opening, cloning and closing repositories; status and graph.

use std::path::{Path, PathBuf};

use gud_git::ops;
use gud_repos::RepoInfo;
use serde::Serialize;

use crate::run::RunningKind;
use crate::{Core, Event};

#[derive(Serialize)]
pub struct RepoSummary {
    pub path: String,
    pub report: ops::StatusReport,
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// The folder a typed or passed path means: `~` expanded, separators and
/// trailing slashes normalised, so one repository has one spelling.
fn normalize(path: &str) -> PathBuf {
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
async fn repo_root(core: &Core, path: &Path) -> Result<PathBuf, String> {
    if !path.is_dir() {
        return Err(format!("folder not found: {}", path.display()));
    }
    if path.join(".git").exists() {
        return Ok(path.to_path_buf());
    }
    let run =
        core.executor().run(path, &["rev-parse", "--show-toplevel"]).await.map_err(|e| e.to_string())?;
    let top = run.stdout.trim();
    if run.code == Some(0) && !top.is_empty() {
        return Ok(normalize(top));
    }
    if run.stderr.contains("not a git repository") || run.stderr.contains("must be run in a work tree") {
        return Err(format!("not a git repository: {}", path.display()));
    }
    Err(run.stderr.trim().to_string())
}

impl Core {
    /// Take the repo path from a first-launch argument: a
    /// `gitgud://repo/…` URI or a plain directory, resolved in `setup`. The
    /// frontend pulls this once at boot; taking leaves `None` behind so it is
    /// a one-shot.
    pub fn take_pending_open(&self) -> Option<String> {
        self.pending_open().lock().ok().and_then(|mut pending| pending.take())
    }

    /// Recently opened repos, most recent first (repo management view, part 3).
    pub fn list_recent(&self) -> Result<Vec<String>, String> {
        let s = self.settings().lock().map_err(|e| e.to_string())?;
        Ok(s.recent_repos.iter().map(|p| p.display().to_string()).collect())
    }

    /// Drop one repo from the recent list (repo management view, part 3).
    pub fn remove_recent(&self, path: String) -> Result<(), String> {
        let p = PathBuf::from(&path);
        let mut s = self.settings().lock().map_err(|e| e.to_string())?;
        s.change(|s| s.recent_repos.retain(|x| *x != p)).map_err(|e| e.to_string())
    }

    /// Starred repos, most recently favorited first.
    pub fn list_favorites(&self) -> Result<Vec<String>, String> {
        let s = self.settings().lock().map_err(|e| e.to_string())?;
        Ok(s.favorite_repos.iter().map(|p| p.display().to_string()).collect())
    }

    /// Star a repo (dedup, moves to front).
    pub fn add_favorite(&self, path: String) -> Result<(), String> {
        let mut s = self.settings().lock().map_err(|e| e.to_string())?;
        s.change(|s| s.add_favorite(PathBuf::from(path))).map_err(|e| e.to_string())
    }

    /// Unstar a repo (no-op when not favorited).
    pub fn remove_favorite(&self, path: String) -> Result<(), String> {
        let p = PathBuf::from(&path);
        let mut s = self.settings().lock().map_err(|e| e.to_string())?;
        s.change(|s| s.remove_favorite(&p)).map_err(|e| e.to_string())
    }

    /// Replace the favorites order wholesale (drag-reorder): the
    /// frontend sends the full new order; the command is the single persistence
    /// path (same replace-wholesale shape as `set_ui_settings`).
    pub fn reorder_favorites(&self, order: Vec<String>) -> Result<(), String> {
        let mut s = self.settings().lock().map_err(|e| e.to_string())?;
        s.change(|s| s.favorite_repos = order.iter().map(PathBuf::from).collect()).map_err(|e| e.to_string())
    }

    pub async fn open_repo(
        &self,
        path: String,
        // `false` when restoring tabs: that must not reorder the recent list.
        remember: Option<bool>,
    ) -> Result<RepoSummary, String> {
        let p = repo_root(self, &normalize(&path)).await?;
        let path = p.display().to_string();
        let report = ops::status::status(self.executor(), &p).await.map_err(|e| e.to_string())?;
        if remember.unwrap_or(true) {
            let mut s = self.settings().lock().map_err(|e| e.to_string())?;
            if s.change(|s| s.add_recent(p.clone())).is_err() {
                s.add_recent(p.clone()); // at least until GitGud ends
            }
        }
        // Phase 4 part 1: live status. Watch the working tree; once
        // quiet, emit gud://fs-changed so the frontend refreshes. Best-effort:
        // a watch failure only disables live refresh, never fails opening.
        // Part 3: one watcher per open repo, keyed by path.
        {
            let mut w = self.watcher().lock().map_err(|e| e.to_string())?;
            if !w.contains_key(&p) {
                let (events, emit_path) = (self.events().clone(), path.clone());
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
    pub fn close_repo(&self, path: String) -> Result<(), String> {
        let p = PathBuf::from(&path);
        {
            let mut w = self.watcher().lock().map_err(|e| e.to_string())?;
            w.remove(&p); // dropping the entry stops the watcher
        }
        {
            let mut terms = self.terms().lock().map_err(|e| e.to_string())?;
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

    /// Repositories on disk: the folders around the ones this profile knows,
    /// plus the roots configured in older versions.
    pub async fn list_repos(&self) -> Result<Vec<RepoInfo>, String> {
        let (roots, depth, known) = {
            let s = self.settings().lock().map_err(|e| e.to_string())?;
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
        self.runtime()
            .spawn_blocking(move || gud_repos::discover_near(&roots, depth, &known, home().as_deref()))
            .await
            .map_err(|e| e.to_string())
    }

    /// Where a clone goes unless told otherwise: the last destination, or the
    /// folder that holds the most recent repository.
    pub fn clone_dir(&self) -> Result<String, String> {
        let s = self.settings().lock().map_err(|e| e.to_string())?;
        let recent = s.recent_repos.iter().find_map(|repo| repo.parent());
        let dir =
            s.clone_dir.as_deref().or(recent).filter(|dir| dir.is_dir()).map(Path::to_path_buf).or_else(home);
        Ok(dir.unwrap_or_default().display().to_string())
    }

    /// Clones and returns the new folder. Progress arrives as
    /// `gud://clone-progress` events carrying `id`.
    pub async fn clone_repo(
        &self,
        id: String,
        url: String,
        parent: String,
        name: String,
    ) -> Result<String, String> {
        let parent = normalize(&parent);
        let profile = self.vault()?.profile().to_string();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        self.clones().lock().map_err(|e| e.to_string())?.insert(id.clone(), stop);
        let core = self.clone();
        let running = self.runs(RunningKind::Clone, &parent.join(name.trim()).display().to_string());
        self.to_the_end(async move {
            let _running = running;
            let progress = |p: ops::CloneProgress| {
                core.events().send(Event::CloneProgress { id: id.clone(), line: p.line, percent: p.percent });
            };
            let cancel = async {
                if stopped.await.is_err() {
                    std::future::pending::<()>().await; // nobody can cancel any more
                }
            };
            let result = ops::clone::clone(core.executor(), &url, &parent, &name, progress, cancel).await;
            if let Ok(mut clones) = core.clones().lock() {
                clones.remove(&id);
            }
            let path = result.map_err(|e| e.to_string())?.ok_or("clone cancelled")?;
            let _ = core.update_settings(&profile, |s| s.clone_dir = Some(parent)); // a convenience only
            Ok(path.display().to_string())
        })
        .await
    }

    pub fn cancel_clone(&self, id: String) -> Result<(), String> {
        if let Some(stop) = self.clones().lock().map_err(|e| e.to_string())?.remove(&id) {
            let _ = stop.send(()); // finished in the meantime
        }
        Ok(())
    }

    pub async fn repo_status(&self, path: String) -> Result<ops::StatusReport, String> {
        ops::status::status(self.executor(), std::path::Path::new(&path)).await.map_err(|e| e.to_string())
    }

    pub async fn repo_graph(
        &self,
        path: String,
        limit: Option<u32>,
        exclude: Option<Vec<String>>,
    ) -> Result<ops::GraphFeed, String> {
        ops::graph::graph(
            self.executor(),
            std::path::Path::new(&path),
            limit.map(|l| l as usize),
            &exclude.unwrap_or_default(),
        )
        .await
        .map_err(|e| e.to_string())
    }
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
