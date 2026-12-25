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
//! `notify::{Event, EventKind, EventKindMask}`; on Windows the recommended watcher
//! (`ReadDirectoryChangesWatcher`) spawns its own thread — no tokio
//! runtime required. The notify watcher value must be kept alive for the
//! watch to persist, so it is moved into the debounce thread.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use notify::event::ModifyKind;
use notify::{Event, EventKind, EventKindMask, RecursiveMode, Watcher};

/// Default debounce quiet period: fire once the tree has been quiet this
/// long after the last relevant event.
pub const DEFAULT_QUIET: Duration = Duration::from_millis(500);

/// What the debounce thread waits for. It sleeps until something comes: a
/// program that nobody uses should not be woken to ask whether it may stop.
enum Message {
    Event(notify::Result<Event>),
    Stop,
}

/// Handle to a running watcher. Dropping (or [`FsWatcher::stop`]) signals
/// the debounce thread to exit; [`FsWatcher::stop`] additionally joins it.
pub struct FsWatcher {
    messages: mpsc::Sender<Message>,
    handle: Option<JoinHandle<()>>,
}

impl FsWatcher {
    /// Stop watching and join the debounce thread (idempotent).
    pub fn stop(mut self) {
        let _ = self.messages.send(Message::Stop); // it may have ended
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for FsWatcher {
    fn drop(&mut self) {
        // Signal exit without joining: the thread returns at once, or after
        // the callback it is in, dropping the notify watcher with it.
        // Joining here would risk blocking app shutdown on that callback;
        // `stop()` is the deterministic path.
        let _ = self.messages.send(Message::Stop);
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
    let (messages, rx) = mpsc::channel();
    let events = messages.clone();
    let mut watcher = notify::recommended_watcher(move |event| {
        let _ = events.send(Message::Event(event)); // nobody listens any more
    })?;
    watcher.watch(&path, RecursiveMode::Recursive)?;

    let handle = std::thread::Builder::new()
        .name("gud-watch".to_string())
        .spawn(move || debounce_loop(watcher, rx, quiet, path, on_change))
        .map_err(|e| notify::Error::generic(&format!("spawn gud-watch thread: {e}")))?;

    Ok(FsWatcher { messages, handle: Some(handle) })
}

/// Consume events from `rx`, invoking `fire` once the tree has been quiet
/// for `quiet` (relevant events extend the deadline; irrelevant ones are
/// consumed without extending it). Returns early on stop/disconnect.
fn debounce_loop(
    _watcher: notify::RecommendedWatcher, // kept alive: dropping it ends the watch
    rx: mpsc::Receiver<Message>,
    quiet: Duration,
    root: PathBuf,
    on_change: impl Fn(),
) {
    while let Ok(Message::Event(event)) = rx.recv() {
        // An error is ignored like an irrelevant event. An overflow is none, but
        // an event that says to look at everything again.
        let is_change = event.is_ok_and(|event| is_relevant(&root, &event));
        if is_change && !drain_until_quiet(&rx, quiet, &root, &on_change) {
            return;
        }
    }
}

/// Drain phase: hold a deadline of `now + quiet`; each relevant event
/// pushes it out. Fires `on_change` when the deadline passes. False when the
/// watcher was stopped before.
fn drain_until_quiet(
    rx: &mpsc::Receiver<Message>,
    quiet: Duration,
    root: &Path,
    on_change: &dyn Fn(),
) -> bool {
    let mut deadline = Instant::now() + quiet;
    loop {
        let now = Instant::now();
        if now >= deadline {
            on_change();
            return true;
        }
        match rx.recv_timeout(deadline - now) {
            Ok(Message::Event(Ok(event))) if is_relevant(root, &event) => {
                deadline = Instant::now() + quiet;
            }
            Ok(Message::Event(_)) => {} // irrelevant / error: consumed, deadline unchanged
            Err(RecvTimeoutError::Timeout) => {} // loop re-checks the deadline
            Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => return false,
        }
    }
}

/// Whether an event should trigger a refresh: core kinds (create/remove/
/// modify — never access-only), or a rescan flag (possible missed events).
/// In the `.git` of the repository only the files that say what is checked out, staged,
/// configured and where refs point count (see [`is_state`]), so commits
/// made in a terminal show up. Reading must not touch those, or a refresh
/// would trigger the next one: the git executor sets `GIT_OPTIONAL_LOCKS=0`,
/// which keeps `git status` from rewriting the index.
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
    // A folder of Git that was "modified" got or lost something, which has an
    // event of its own. For a lock file that is all there is: `git fetch` makes
    // and removes one beside the remote's HEAD each time, with news or without.
    let git = root.join(".git");
    let is_content = matches!(event.kind, EventKind::Modify(kind) if !matches!(kind, ModifyKind::Name(_)));
    event.paths.iter().any(|path| {
        // Lexical comparison: event paths share the representation passed to
        // `watch()` (notify 9).
        match path.strip_prefix(&git) {
            Ok(rest) => is_state(rest) && !(is_content && path.is_dir()),
            Err(_) => true, // a file, or the Git folder of a repository in this one
        }
    })
}

/// Whether this file in a folder of Git says something that is shown. The
/// folder of another worktree is in there too, of which only its place and what
/// it has checked out are. Of a submodule, which is a repository of its own, this
/// is what it has checked out.
fn is_state(rest: &Path) -> bool {
    if rest.extension().is_some_and(|e| e == "lock") {
        return false; // the file it replaces reports the change
    }
    let rest: Vec<_> = rest.components().map(|c| c.as_os_str().to_string_lossy()).collect();
    let rest: Vec<&str> = rest.iter().map(|part| &**part).collect();
    matches!(
        rest[..],
        [
            "HEAD"
                | "config"
                | "config.worktree"
                | "index"
                | "packed-refs"
                | "refs"
                | "shallow"
                | "MERGE_HEAD"
                | "CHERRY_PICK_HEAD"
                | "rebase-merge"
                | "rebase-apply",
            ..
        ] | ["info", "exclude" | "grafts" | "sparse-checkout"]
            // Dropping an older stash changes only this.
            | ["logs", "refs", "stash"]
            | ["worktrees", _]
            | ["worktrees", _, "HEAD" | "gitdir"]
            | ["modules", .., "logs", "HEAD"]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, AccessMode, CreateKind, DataChange, RemoveKind, RenameMode};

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
            "worktrees/other/logs/HEAD",
            "info/refs",
            "modules/sub/config",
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
            "config.worktree",
            "shallow",
            "info/exclude",
            "info/grafts",
            "info/sparse-checkout",
            "worktrees/other",
            "worktrees/other/HEAD",
            "worktrees/other/gitdir",
            "modules/sub/logs/HEAD",
            "modules/sub/modules/inner/logs/HEAD",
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
        // Of a repository in this one, which is no submodule, nothing is known.
        assert!(is_relevant(root, &create("/repo/sub/.git/modules")));
        // The repo root itself (dir mtime etc.) is relevant.
        assert!(is_relevant(root, &create("/repo")));
    }

    #[test]
    fn a_folder_in_git_counts_when_its_name_changes_and_not_when_its_content_does() {
        let repo = std::env::temp_dir().join(format!("gud-watch-folder-{}", std::process::id()));
        let heads = repo.join(".git").join("refs").join("heads");
        std::fs::create_dir_all(&heads).unwrap();
        let root = &repo;
        let is_relevant =
            |kind| is_relevant(root, &Event::new(EventKind::Modify(kind)).add_path(heads.clone()));
        assert!(is_relevant(ModifyKind::Name(RenameMode::To)));
        assert!(!is_relevant(ModifyKind::Any));
        std::fs::remove_dir_all(&repo).unwrap();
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
