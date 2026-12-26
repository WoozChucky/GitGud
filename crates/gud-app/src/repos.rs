//! Finding, opening, cloning and closing repositories; status and graph.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gud_git::ops;
use gud_git::ops::graph::{HistoryState, Streamed};
use gud_graph::GraphModel;
use gud_repos::RepoInfo;
use gud_watch::{Change, FsWatcher, Places};
use serde::Serialize;
use tokio::sync::watch;

use crate::run::RunningKind;
use crate::{Core, Event};

#[derive(Serialize)]
pub struct RepoSummary {
    pub path: String,
    pub report: ops::StatusReport,
}

/// A history as far as it is read, and what it stands for: the same state means
/// the same history.
#[derive(Clone)]
pub struct History {
    pub state: HistoryState,
    pub model: Arc<GraphModel>,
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

/// What to watch of a repository. Git is only asked where its folder is when it
/// is not the usual one. Git looks through links.
async fn places(core: &Core, root: &Path) -> Places {
    let usual = root.join(".git");
    if usual.symlink_metadata().is_ok_and(|about| about.is_dir()) {
        return Places::new(root.to_path_buf());
    }
    let ask = ["rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir"];
    match core.executor().run_ok(root, &ask).await {
        Ok(run) => Places::with_git(root.to_path_buf(), run.stdout.lines().map(normalize).collect()),
        Err(e) => {
            eprintln!("GitGud: the Git folder of {} is not watched: {e}", root.display());
            Places::new(root.to_path_buf())
        }
    }
}

/// The watchers of open repositories. Dropping one stops it.
#[derive(Default)]
pub(crate) struct Watchers {
    running: HashMap<PathBuf, FsWatcher>,
    /// How many repositories are being opened right now.
    opening: usize,
    /// What was closed since the first of them began. `None` is everything.
    closed: Vec<Option<PathBuf>>,
}

/// A repository on its way to become a tab. Nobody would stop a watcher that
/// starts after the tab was closed.
struct Opening<'a> {
    core: &'a Core,
    /// The folder as it was asked for.
    asked: PathBuf,
    /// How much had been closed before.
    closed: usize,
}

impl<'a> Opening<'a> {
    fn begin(core: &'a Core, asked: PathBuf) -> Self {
        let mut watchers = core.watchers();
        watchers.opening += 1;
        Self { core, asked, closed: watchers.closed.len() }
    }

    /// Phase 4 part 1: live status. Watch the working tree; once
    /// quiet, emit gud://fs-changed so the frontend refreshes. Best-effort:
    /// a watch failure only disables live refresh, never fails opening.
    /// Part 3: one watcher per open repo, keyed by path.
    fn watch(&self, root: &Path, places: Places) {
        let mut watchers = self.core.watchers();
        let gone = |closed: &Option<PathBuf>| match closed {
            Some(path) => path == root || *path == self.asked,
            None => true,
        };
        if watchers.closed[self.closed..].iter().any(gone) || watchers.running.contains_key(root) {
            return;
        }
        let (events, path) = (self.core.events().clone(), root.display().to_string());
        let watcher = gud_watch::spawn(places, gud_watch::DEFAULT_QUIET, move |change| {
            let Change { only_files, last } = change;
            events.send(Event::FsChanged { path: path.clone(), only_files, last });
        });
        match watcher {
            Ok(watcher) => {
                watchers.running.insert(root.to_path_buf(), watcher);
            }
            Err(e) => {
                eprintln!("GitGud: FS watch failed for {}; live refresh disabled: {e}", root.display())
            }
        }
    }
}

impl Drop for Opening<'_> {
    fn drop(&mut self) {
        let mut watchers = self.core.watchers();
        watchers.opening -= 1;
        if watchers.opening == 0 {
            watchers.closed.clear();
        }
    }
}

impl Core {
    /// Stops watching one repository, or all of them. Those still opening are
    /// not watched either.
    pub(crate) fn stop_watching(&self, path: Option<&Path>) {
        let mut watchers = self.watchers();
        match path {
            Some(path) => drop(watchers.running.remove(path)),
            None => watchers.running.clear(),
        }
        if watchers.opening > 0 {
            watchers.closed.push(path.map(Path::to_path_buf));
        }
    }

    /// Recently opened repos, most recent first (repo management view, part 3).
    pub fn list_recent(&self) -> Result<Vec<String>, String> {
        let s = self.settings().lock().map_err(|e| e.to_string())?;
        Ok(s.recent_repos.iter().map(|p| p.display().to_string()).collect())
    }

    /// Drop one repo from the recent list (repo management view, part 3).
    pub fn remove_recent(&self, path: String) -> Result<(), String> {
        let p = PathBuf::from(&path);
        let mut s = self.own_settings()?;
        self.change_settings(&mut s, |s| s.recent_repos.retain(|x| *x != p))
    }

    /// Starred repos, most recently favorited first.
    pub fn list_favorites(&self) -> Result<Vec<String>, String> {
        let s = self.settings().lock().map_err(|e| e.to_string())?;
        Ok(s.favorite_repos.iter().map(|p| p.display().to_string()).collect())
    }

    /// Star a repo (dedup, moves to front).
    pub fn add_favorite(&self, path: String) -> Result<(), String> {
        let mut s = self.own_settings()?;
        self.change_settings(&mut s, |s| s.add_favorite(PathBuf::from(path)))
    }

    /// Unstar a repo (no-op when not favorited).
    pub fn remove_favorite(&self, path: String) -> Result<(), String> {
        let p = PathBuf::from(&path);
        let mut s = self.own_settings()?;
        self.change_settings(&mut s, |s| s.remove_favorite(&p))
    }

    /// Replace the favorites order wholesale (drag-reorder): the
    /// frontend sends the full new order; the command is the single persistence
    /// path (same replace-wholesale shape as `set_ui_settings`).
    pub fn reorder_favorites(&self, order: Vec<String>) -> Result<(), String> {
        let mut s = self.own_settings()?;
        self.change_settings(&mut s, |s| s.favorite_repos = order.iter().map(PathBuf::from).collect())
    }

    pub async fn open_repo(
        &self,
        path: String,
        // `false` when restoring tabs: that must not reorder the recent list.
        remember: Option<bool>,
    ) -> Result<RepoSummary, String> {
        let asked = normalize(&path);
        // Git may take its time, and the profile be switched meanwhile. Both at
        // once, so that a switch comes either before or after them.
        let (opening, profile) = {
            let settings = self.own_settings()?;
            (Opening::begin(self, asked.clone()), settings.profile.clone())
        };
        let root = repo_root(self, &asked).await?;
        let report = ops::status::status(self.executor(), &root).await.map_err(|e| e.to_string())?;
        if remember.unwrap_or(true) {
            // A convenience only.
            let (about, root) = (format!("recent {}", root.display()), root.clone());
            let _ = self.note_in_settings(&profile, about, move |s| s.add_recent(root.clone()));
        }
        opening.watch(&root, places(self, &root).await);
        Ok(RepoSummary { path: root.display().to_string(), report })
    }

    /// Close a repo tab (Phase 4 part 3): stop its FS watcher and kill
    /// any terminal sessions opened for it. Idempotent — closing an unwatched /
    /// terminal-less path is a no-op.
    pub fn close_repo(&self, path: String) -> Result<(), String> {
        let p = normalize(&path);
        self.stop_watching(Some(&p));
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
        let git = self.executor().as_now();
        let profile = git.scope().unwrap_or_default().profile;
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        self.clones().lock().map_err(|e| e.to_string())?.insert(id.clone(), stop);
        let core = self.clone();
        let running = self.begin(RunningKind::Clone, &parent.join(name.trim()).display().to_string())?;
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
            let result = ops::clone::clone(&git, &url, &parent, &name, progress, cancel).await;
            if let Ok(mut clones) = core.clones().lock() {
                clones.remove(&id);
            }
            let path = result.map_err(|e| e.to_string())?.ok_or("clone cancelled")?;
            // Both a convenience only. The interface opens it, but not in
            // another profile.
            let shown = path.display().to_string();
            let _ = core.note_in_settings(&profile, format!("clone {shown}"), move |s| {
                s.clone_dir = Some(parent.clone());
                s.add_recent(path.clone());
            });
            Ok(shown)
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

    // What a refresh asks: these, and the history. Each reads everything that
    // belongs to it at once, because Git's answers to one part have others in
    // them.

    /// All that a change of files or of the index can change.
    pub async fn repo_files(&self, path: String) -> Result<ops::RepoFiles, String> {
        ops::files(self.executor(), std::path::Path::new(&path)).await.map_err(|e| e.to_string())
    }

    /// Status, branches, conflicts, and what waits for them.
    pub async fn repo_overview(&self, path: String) -> Result<ops::Overview, String> {
        ops::overview(self.executor(), std::path::Path::new(&path)).await.map_err(|e| e.to_string())
    }

    /// Remotes, tags, stashes and worktrees. What cannot be read counts as not
    /// there.
    pub async fn repo_lists(&self, path: String) -> Result<ops::RepoLists, String> {
        Ok(ops::lists(self.executor(), std::path::Path::new(&path)).await)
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

    /// Reads up to `limit` commits and puts the history into `to` whenever there
    /// is more of it, unless it is still the `known` one. Git stops when nobody
    /// has the other end any more.
    pub async fn read_history(
        &self,
        path: String,
        hidden: Vec<String>,
        limit: usize,
        known: Option<HistoryState>,
        to: watch::Sender<Option<History>>,
    ) -> Result<Streamed, String> {
        let (repo, limit) = (std::path::Path::new(&path), Some(limit));
        let on_model = |state, model| drop(to.send_replace(Some(History { state, model })));
        ops::graph::stream_if_changed(self.executor(), repo, &hidden, limit, known, to.closed(), on_model)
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
