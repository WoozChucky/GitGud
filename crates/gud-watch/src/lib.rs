//! Debounced filesystem watching for a single repository's working tree.
//!
//! `spawn()` invokes `on_change` once `quiet` has elapsed with no further
//! relevant events, or after [`LONGEST_WAIT`] when they do not end. Irrelevant
//! events (access-only kinds, git's own bookkeeping, notify errors) never
//! trigger it and never extend the window.
//!
//! Why not `notify-debouncer-mini` (what notify 9's docs suggest)? Those
//! pull in async runtimes; a small std-thread debounce keeps this crate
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

/// A build or a download may write for minutes without a quiet moment. What
/// happens meanwhile is shown after this long, and then after twice as long
/// each time up to [`MOST_PATIENT`]: a refresh reads a large repository for
/// a second or more, and somebody is waiting for that build.
pub const LONGEST_WAIT: Duration = Duration::from_secs(2);
const MOST_PATIENT: Duration = Duration::from_secs(16);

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
    let debounce = Debounce { rx, _watcher: watcher, root: path, quiet, on_change };
    let handle = std::thread::Builder::new()
        .name("gud-watch".to_string())
        .spawn(move || debounce.run())
        .map_err(|e| notify::Error::generic(&format!("spawn gud-watch thread: {e}")))?;

    Ok(FsWatcher { messages, handle: Some(handle) })
}

struct Debounce<F> {
    rx: mpsc::Receiver<Message>,
    _watcher: notify::RecommendedWatcher, // kept alive: dropping it ends the watch
    root: PathBuf,
    quiet: Duration,
    on_change: F,
}

/// The watcher was stopped.
struct Stopped;

impl<F: Fn()> Debounce<F> {
    /// Returns on stop.
    fn run(self) {
        let mut longest = LONGEST_WAIT;
        while let Ok(is_change) = self.hear(self.rx.recv().unwrap_or(Message::Stop)) {
            if !is_change {
                continue;
            }
            match self.settle(longest) {
                Ok(is_quiet) => longest = patience(longest, is_quiet),
                Err(Stopped) => return,
            }
            (self.on_change)();
        }
    }

    /// Holds a deadline of `now + quiet`; each relevant event pushes it out,
    /// but not further than `longest`. False when that has cut it short.
    fn settle(&self, longest: Duration) -> Result<bool, Stopped> {
        let start = Instant::now();
        let (mut deadline, last) = (start + self.quiet, start + longest.max(self.quiet));
        loop {
            let now = Instant::now();
            if now >= deadline.min(last) {
                return Ok(deadline <= last);
            }
            match self.rx.recv_timeout(deadline.min(last) - now) {
                Ok(message) => {
                    if self.hear(message)? {
                        deadline = Instant::now() + self.quiet;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {} // loop re-checks the deadline
                Err(RecvTimeoutError::Disconnected) => return Err(Stopped),
            }
        }
    }

    /// Whether this is a relevant event. An error is none: the watch of a folder
    /// has ended. (An overflow is no error, but an event that says to look at
    /// everything again.)
    fn hear(&self, message: Message) -> Result<bool, Stopped> {
        match message {
            Message::Stop => Err(Stopped),
            Message::Event(event) => Ok(event.is_ok_and(|event| is_relevant(&self.root, &event))),
        }
    }
}

/// How long to wait the next time, after a wait that ended quietly or was cut
/// short.
fn patience(last: Duration, is_quiet: bool) -> Duration {
    match is_quiet {
        true => LONGEST_WAIT,
        false => (last * 2).min(MOST_PATIENT),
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

    #[test]
    fn patience_grows_to_an_end_and_starts_again() {
        let mut last = LONGEST_WAIT;
        let mut next = |is_quiet| {
            last = patience(last, is_quiet);
            last.as_secs()
        };
        assert_eq!([next(false), next(false), next(false), next(false), next(true)], [4, 8, 16, 16, 2]);
    }

    #[test]
    fn an_error_does_not_end_the_thread() {
        let (messages, rx) = mpsc::channel();
        let (told, hears) = mpsc::channel();
        let debounce = Debounce {
            rx,
            _watcher: notify::recommended_watcher(|_| {}).unwrap(),
            root: "/repo".into(),
            quiet: Duration::from_millis(50),
            on_change: move || told.send(()).unwrap(),
        };
        let thread = std::thread::spawn(move || debounce.run());
        messages.send(Message::Event(Err(notify::Error::generic("no longer")))).unwrap();
        messages.send(Message::Event(Ok(create("/repo/a.txt")))).unwrap();
        messages.send(Message::Event(Err(notify::Error::generic("again")))).unwrap();
        hears.recv_timeout(Duration::from_secs(5)).expect("the change after the error is told");
        assert!(hears.recv_timeout(Duration::from_millis(200)).is_err(), "an error is no change");
        messages.send(Message::Stop).unwrap();
        thread.join().unwrap();
    }

    fn create_no_path() -> Event {
        Event::new(notify::EventKind::Create(CreateKind::Any))
    }
}
