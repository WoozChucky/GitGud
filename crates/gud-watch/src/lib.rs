//! Debounced filesystem watching for a single repo working tree.
//!
//! `spawn()` starts a recursive notify watch on `path` and invokes
//! `on_change` at most once per *quiet period*: the callback fires after
//! `quiet` has elapsed with no further relevant events. Irrelevant events
//! (access-only kinds, git's own bookkeeping under the top-level `.git`,
//! notify errors) never trigger it and never extend the window.
//!
//! Why not `notify-debouncer-mini` (what notify 9's docs suggest)? Those
//! pull in async runtimes; a ~40-line std-thread debounce keeps this crate
//! dependency-light (only `notify`), deterministic, and unit-testable.
//!
//! Verified against notify 9.0.1 / notify-types 2.3.1 registry source: event
//! types live in `notify-types` and are re-exported as
//! `notify::{Event, EventKind, EventKindMask}`; `std::sync::mpsc::Sender`
//! implements `EventHandler` directly; on Windows the recommended watcher
//! (`ReadDirectoryChangesWatcher`) spawns its own thread — no tokio
//! runtime required. The notify watcher value must be kept alive for the
//! watch to persist, so it is moved into the debounce thread.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use notify::event::ModifyKind;
use notify::{Event, EventKind, EventKindMask, RecursiveMode, Watcher};

/// Default debounce quiet period: fire once the tree has been quiet this
/// long after the last relevant event.
pub const DEFAULT_QUIET: Duration = Duration::from_millis(500);

/// Idle poll interval of the debounce thread (also the worst-case latency
/// for `stop()` to be noticed while no events are flowing).
const IDLE_POLL: Duration = Duration::from_millis(100);

/// Handle to a running watcher. Dropping (or [`FsWatcher::stop`]) signals
/// the debounce thread to exit; [`FsWatcher::stop`] additionally joins it.
pub struct FsWatcher {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl FsWatcher {
    /// Stop watching and join the debounce thread (idempotent).
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for FsWatcher {
    fn drop(&mut self) {
        // Signal exit without joining: the thread notices within IDLE_POLL
        // (or mid-drain) and returns, dropping the notify watcher with it.
        // Joining here would risk blocking app shutdown on a quiet-period
        // drain; `stop()` is the deterministic path.
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Start watching `path` recursively; invoke `on_change` once per quiet
/// period (see module docs). Returns `Err` if the watch or the debounce
/// thread cannot be set up — the caller decides whether that is fatal
/// (the app treats it as "no live refresh").
pub fn spawn(
    path: PathBuf,
    quiet: Duration,
    on_change: impl Fn() + Send + 'static,
) -> Result<FsWatcher, notify::Error> {
    let (tx, rx) = mpsc::channel::<notify::Result<Event>>();
    let mut watcher = notify::recommended_watcher(tx)?;
    watcher.watch(&path, RecursiveMode::Recursive)?;

    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    let handle = std::thread::Builder::new()
        .name("gud-watch".to_string())
        .spawn(move || debounce_loop(watcher, rx, thread_stop, quiet, path, on_change))
        .map_err(|e| notify::Error::generic(&format!("spawn gud-watch thread: {e}")))?;

    Ok(FsWatcher { stop, handle: Some(handle) })
}

/// Consume events from `rx`, invoking `fire` once the tree has been quiet
/// for `quiet` (relevant events extend the deadline; irrelevant ones are
/// consumed without extending it). Returns early on stop/disconnect.
fn debounce_loop(
    _watcher: notify::RecommendedWatcher, // kept alive: dropping it ends the watch
    rx: mpsc::Receiver<notify::Result<Event>>,
    stop: Arc<AtomicBool>,
    quiet: Duration,
    root: PathBuf,
    on_change: impl Fn(),
) {
    loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        match rx.recv_timeout(IDLE_POLL) {
            Ok(Ok(event)) if is_relevant(&root, &event) => {
                drain_until_quiet(&rx, &stop, quiet, &root, &on_change);
            }
            Ok(Ok(_)) => {}                      // irrelevant event: ignored entirely
            Ok(Err(_e)) => {}                    // notify error (e.g. overflow): ignored
            Err(RecvTimeoutError::Timeout) => {} // idle; stop checked next round
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Drain phase: hold a deadline of `now + quiet`; each relevant event
/// pushes it out. Fires `on_change` when the deadline passes.
fn drain_until_quiet(
    rx: &mpsc::Receiver<notify::Result<Event>>,
    stop: &Arc<AtomicBool>,
    quiet: Duration,
    root: &Path,
    on_change: &dyn Fn(),
) {
    let mut deadline = Instant::now() + quiet;
    loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let now = Instant::now();
        if now >= deadline {
            on_change();
            return;
        }
        match rx.recv_timeout(deadline - now) {
            Ok(Ok(event)) if is_relevant(root, &event) => {
                deadline = Instant::now() + quiet;
            }
            Ok(_) => {}                          // irrelevant / error: consumed, deadline unchanged
            Err(RecvTimeoutError::Timeout) => {} // loop re-checks the deadline
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Whether an event should trigger a refresh: core kinds (create/remove/
/// modify — never access-only), or a rescan flag (possible missed events).
/// Under the top-level `<root>/.git` only the files that say what is checked
/// out, staged, configured and where refs point count (see [`is_git_noise`]), so commits
/// made in a terminal show up. Reading must not touch those, or a refresh
/// would trigger the next one: the git executor sets `GIT_OPTIONAL_LOCKS=0`,
/// which keeps `git status` from rewriting the index. A submodule's own
/// `.git` is not under the parent's top-level `.git`, so submodule internals
/// still count as relevant.
fn is_relevant(root: &Path, event: &Event) -> bool {
    if event.need_rescan() {
        return true;
    }
    if !EventKindMask::CORE.matches(&event.kind) {
        return false;
    }
    if event.paths.is_empty() {
        return true; // unknown scope → refresh conservatively
    }
    // A folder in `.git` that was "modified" got or lost something, which has an
    // event of its own. For a lock file that is all there is: `git fetch` makes
    // and removes one beside the remote's HEAD each time, with news or without.
    let is_content = matches!(event.kind, EventKind::Modify(kind) if !matches!(kind, ModifyKind::Name(_)));
    let is_only_folder = |p: &Path| is_content && is_in_git(root, p) && p.is_dir();
    event.paths.iter().any(|p| !is_git_noise(root, p) && !is_only_folder(p))
}

fn is_in_git(root: &Path, p: &Path) -> bool {
    p.strip_prefix(root).is_ok_and(|rest| rest.starts_with(".git"))
}

/// Everything in the top-level `.git` except HEAD, the index, refs, the
/// markers of a merge, rebase or cherry-pick in progress, the configuration
/// with the remotes, the list of stashes (dropping an older one changes only
/// that) and which worktrees there are, but not what goes on in them. Lexical
/// comparison: event paths share the root representation passed to `watch()`
/// (notify 9).
fn is_git_noise(root: &Path, p: &Path) -> bool {
    let Ok(rest) = p.strip_prefix(root) else {
        return false; // not under the watched root → cannot be our .git
    };
    let mut parts = rest.components().map(|c| c.as_os_str().to_string_lossy());
    if parts.next().as_deref() != Some(".git") {
        return false;
    }
    if p.extension().is_some_and(|e| e == "lock") {
        return true; // the file it replaces reports the change
    }
    let rest: Vec<_> = parts.collect();
    let rest: Vec<&str> = rest.iter().map(|part| &**part).collect();
    !matches!(
        rest[..],
        [
            "HEAD"
                | "config"
                | "index"
                | "packed-refs"
                | "refs"
                | "MERGE_HEAD"
                | "CHERRY_PICK_HEAD"
                | "rebase-merge"
                | "rebase-apply",
            ..
        ] | ["logs", "refs", "stash"]
            | ["worktrees", _]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, AccessMode, CreateKind, DataChange, RemoveKind, RenameMode};
    use std::path::Path;

    fn ev(kind: notify::EventKind, paths: &[&str]) -> Event {
        let mut e = Event::new(kind);
        for p in paths {
            e = e.add_path(PathBuf::from(p));
        }
        e
    }

    fn create(p: &str) -> Event {
        ev(notify::EventKind::Create(CreateKind::File), &[p])
    }

    #[test]
    fn core_kinds_outside_git_are_relevant() {
        let root = Path::new("/repo");
        assert!(is_relevant(root, &create("/repo/src/main.rs")));
        assert!(is_relevant(
            root,
            &ev(notify::EventKind::Modify(ModifyKind::Data(DataChange::Content)), &["/repo/src/main.rs"])
        ));
        assert!(is_relevant(root, &ev(notify::EventKind::Remove(RemoveKind::File), &["/repo/old.txt"])));
        assert!(is_relevant(
            root,
            &ev(
                notify::EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
                &["/repo/a.txt", "/repo/b.txt"]
            )
        ));
    }

    #[test]
    fn access_events_are_not_relevant() {
        let root = Path::new("/repo");
        assert!(!is_relevant(
            root,
            &ev(notify::EventKind::Access(AccessKind::Open(AccessMode::Read)), &["/repo/src/main.rs"])
        ));
        assert!(!is_relevant(
            root,
            &ev(notify::EventKind::Access(AccessKind::Close(AccessMode::Write)), &["/repo/src/main.rs"])
        ));
    }

    #[test]
    fn only_state_files_of_the_top_level_git_count() {
        let root = Path::new("/repo");
        for noise in [
            "objects/ab/cdef",
            "logs/HEAD",
            "index.lock",
            "refs/heads/main.lock",
            "FETCH_HEAD",
            "COMMIT_EDITMSG",
            "config.lock",
            "logs/refs/heads/main",
            "worktrees/other/index",
            "worktrees/other/HEAD",
        ] {
            assert!(!is_relevant(root, &create(&format!("/repo/.git/{noise}"))), "{noise}");
        }
        assert!(!is_relevant(root, &create("/repo/.git")));
        for state in [
            "HEAD",
            "index",
            "packed-refs",
            "refs/heads/main",
            "refs/stash",
            "logs/refs/stash",
            "rebase-merge/done",
            "config",
            "worktrees/other",
        ] {
            assert!(is_relevant(root, &create(&format!("/repo/.git/{state}"))), "{state}");
        }
        // Mixed event with one relevant path → relevant.
        assert!(is_relevant(
            root,
            &ev(
                notify::EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
                &["/repo/.git/config", "/repo/src/main.rs"]
            )
        ));
        // A submodule's own .git is NOT under the parent's top-level .git.
        assert!(is_relevant(root, &create("/repo/sub/.git/modules")));
        // The repo root itself (dir mtime etc.) is relevant.
        assert!(is_relevant(root, &create("/repo")));
    }

    #[test]
    fn rescan_flag_always_relevant_and_empty_paths_are_conservative() {
        let root = Path::new("/repo");
        let mut rescan = ev(notify::EventKind::Any, &[]);
        rescan.attrs.set_flag(notify::event::Flag::Rescan);
        assert!(is_relevant(root, &rescan));
        // CORE kind with no paths → refresh conservatively.
        assert!(is_relevant(root, &create_no_path()));
    }

    fn create_no_path() -> Event {
        Event::new(notify::EventKind::Create(CreateKind::Any))
    }
}
