//! Debounced filesystem watching for a single repository: its working tree,
//! and the folders of Git that belong to it, wherever they are.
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

/// How often to look for a folder that is gone.
const LOOK_AGAIN: Duration = Duration::from_secs(2);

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

/// What belongs to one repository.
#[derive(Clone, Debug)]
pub struct Places {
    root: PathBuf,
    /// Its own Git folder, and the one it shares with other worktrees.
    git: Vec<PathBuf>,
}

impl Places {
    /// An ordinary repository, with its Git folder in it.
    pub fn new(root: PathBuf) -> Self {
        let git = vec![root.join(".git")];
        Self { root, git }
    }

    /// A linked worktree, a submodule, or whatever else has a file in place of
    /// the Git folder. `git` is where Git says that it is.
    pub fn with_git(root: PathBuf, git: Vec<PathBuf>) -> Self {
        Self { root, git }
    }

    /// The Git folder says nothing about the files of a worktree that lies in it.
    fn is_worktree_in(&self, git: &Path) -> bool {
        self.root != git && self.root.starts_with(git)
    }

    /// The folders to watch with all they contain, so none that is in another.
    fn folders(&self) -> Vec<PathBuf> {
        let mut folders = Vec::new();
        if !self.git.iter().any(|git| self.is_worktree_in(git)) {
            folders.push(self.root.clone());
        }
        for (at, git) in self.git.iter().enumerate() {
            let is_twice = self.git[..at].contains(git);
            let is_inner = self.git.iter().any(|other| other != git && git.starts_with(other));
            if !is_twice && !is_inner && !git.starts_with(&self.root) {
                folders.push(git.clone());
            }
        }
        folders
    }
}

/// Start watching a repository; invoke `on_change` once per quiet period (see
/// module docs). Returns `Err` if the watch of its folder or the debounce
/// thread cannot be set up — the caller decides whether that is fatal
/// (the app treats it as "no live refresh").
pub fn spawn(
    places: Places,
    quiet: Duration,
    on_change: impl Fn() + Send + 'static,
) -> Result<FsWatcher, notify::Error> {
    let (messages, rx) = mpsc::channel();
    let events = messages.clone();
    let mut watcher = notify::recommended_watcher(move |event| {
        let _ = events.send(Message::Event(event)); // nobody listens any more
    })?;
    let folders = places.folders();
    watcher.watch(&folders[0], RecursiveMode::Recursive)?;
    // Without a Git folder, changes of files still show.
    let gone = folders[1..].iter().filter(|folder| watcher.watch(folder, RecursiveMode::Recursive).is_err());
    let gone = gone.cloned().collect();

    let look_at = Instant::now() + LOOK_AGAIN;
    let debounce = Debounce { rx, watcher, places, folders, gone, look_at, quiet, on_change };
    let handle = std::thread::Builder::new()
        .name("gud-watch".to_string())
        .spawn(move || debounce.run())
        .map_err(|e| notify::Error::generic(&format!("spawn gud-watch thread: {e}")))?;

    Ok(FsWatcher { messages, handle: Some(handle) })
}

struct Debounce<F> {
    rx: mpsc::Receiver<Message>,
    watcher: notify::RecommendedWatcher, // kept alive: dropping it ends the watch
    places: Places,
    folders: Vec<PathBuf>,
    /// Those that were deleted. The watch ends with them.
    gone: Vec<PathBuf>,
    /// When to look for them again.
    look_at: Instant,
    quiet: Duration,
    on_change: F,
}

/// The watcher was stopped.
struct Stopped;

impl<F: Fn()> Debounce<F> {
    /// Returns on stop.
    fn run(mut self) {
        let mut longest = LONGEST_WAIT;
        while let Ok(is_change) = self.next(None) {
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

    /// Waits until something comes, or not longer than `until`. True for a
    /// relevant event, and for a folder that is back.
    fn next(&mut self, until: Option<Instant>) -> Result<bool, Stopped> {
        let look_at = (!self.gone.is_empty()).then_some(self.look_at);
        let message = match until.into_iter().chain(look_at).min() {
            None => self.rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(end) => self.rx.recv_timeout(end.saturating_duration_since(Instant::now())),
        };
        let is_change = match message {
            Ok(message) => self.hear(message)?,
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => return Err(Stopped),
        };
        Ok(self.is_one_back() || is_change)
    }

    /// Looks for the folders that are gone when it is time to, however much goes
    /// on in the others.
    fn is_one_back(&mut self) -> bool {
        if self.gone.is_empty() || Instant::now() < self.look_at {
            return false;
        }
        let before = self.gone.len();
        let watcher = &mut self.watcher;
        self.gone
            .retain(|folder| !folder.is_dir() || watcher.watch(folder, RecursiveMode::Recursive).is_err());
        self.look_at = Instant::now() + LOOK_AGAIN;
        self.gone.len() < before
    }

    /// Holds a deadline of `now + quiet`; each relevant event pushes it out,
    /// but not further than `longest`. False when that has cut it short.
    fn settle(&mut self, longest: Duration) -> Result<bool, Stopped> {
        let start = Instant::now();
        let (mut deadline, last) = (start + self.quiet, start + longest.max(self.quiet));
        loop {
            let now = Instant::now();
            if now >= deadline.min(last) {
                return Ok(deadline <= last);
            }
            if self.next(Some(deadline.min(last)))? {
                deadline = Instant::now() + self.quiet;
            }
        }
    }

    /// Whether this is a relevant event.
    fn hear(&mut self, message: Message) -> Result<bool, Stopped> {
        let (is_change, paths, may_be_gone) = match message {
            Message::Stop => return Err(Stopped),
            Message::Event(Ok(event)) => {
                let may_be_gone = event.kind.is_remove();
                (is_relevant(&self.places, &event), event.paths, may_be_gone)
            }
            // The watch of a folder has ended. (An overflow is no error, but an
            // event that says to look at everything again.)
            Message::Event(Err(error)) => (false, error.paths, true),
        };
        if may_be_gone {
            let lost = |folder: &&PathBuf| paths.contains(folder) && !self.gone.contains(folder);
            if self.gone.is_empty() {
                self.look_at = Instant::now() + LOOK_AGAIN;
            }
            let lost: Vec<_> = self.folders.iter().filter(lost).cloned().collect();
            self.gone.extend(lost);
        }
        Ok(is_change)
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
/// In a folder of Git only the files that say what is checked out, staged,
/// configured and where refs point count (see [`is_state`]), so commits
/// made in a terminal show up. Reading must not touch those, or a refresh
/// would trigger the next one: the git executor sets `GIT_OPTIONAL_LOCKS=0`,
/// which keeps `git status` from rewriting the index.
fn is_relevant(places: &Places, event: &Event) -> bool {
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
    let is_content = matches!(event.kind, EventKind::Modify(kind) if !matches!(kind, ModifyKind::Name(_)));
    event.paths.iter().any(|path| {
        // Lexical comparison: event paths share the representation passed to
        // `watch()` (notify 9).
        let is_file = |git: &Path| path.starts_with(&places.root) && places.is_worktree_in(git);
        let git = places.git.iter().filter(|git| !is_file(git));
        let mut inside = git.filter_map(|git| path.strip_prefix(git).ok()).peekable();
        if inside.peek().is_none() {
            return true; // a file, or the Git folder of a repository in this one
        }
        inside.any(is_state) && !(is_content && path.is_dir())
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
            // Instead of `refs`, `packed-refs` and the content of HEAD.
            | ["reftable", "tables.list"]
            | ["worktrees", _]
            | ["worktrees", _, "HEAD" | "gitdir"]
            | ["worktrees", _, "reftable", "tables.list"]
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
        let root = &Places::new("/repo".into());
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
        let root = &Places::new("/repo".into());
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
        let root = &Places::new("/repo".into());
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
            "reftable/0x000000000001-0x000000000002-abcdef12.ref",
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
            "reftable/tables.list",
            "worktrees/other",
            "worktrees/other/HEAD",
            "worktrees/other/gitdir",
            "worktrees/other/reftable/tables.list",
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
        let root = &Places::new(repo.clone());
        let is_relevant =
            |kind| is_relevant(root, &Event::new(EventKind::Modify(kind)).add_path(heads.clone()));
        assert!(is_relevant(ModifyKind::Name(RenameMode::To)));
        assert!(!is_relevant(ModifyKind::Any));
        std::fs::remove_dir_all(&repo).unwrap();
    }

    #[test]
    fn rescan_flag_always_relevant_and_empty_paths_are_conservative() {
        let root = &Places::new("/repo".into());
        let mut rescan = ev(notify::EventKind::Any, &[]);
        rescan.attrs.set_flag(notify::event::Flag::Rescan);
        assert!(is_relevant(root, &rescan));
        // CORE kind with no paths → refresh conservatively.
        assert!(is_relevant(root, &create_no_path()));
    }

    #[test]
    fn a_linked_worktree_has_two_git_folders() {
        let git = vec!["/repo/.git/worktrees/linked".into(), "/repo/.git".into()];
        let places = &Places::with_git("/linked".into(), git);
        assert_eq!(places.folders(), [Path::new("/linked"), Path::new("/repo/.git")]);
        for state in ["worktrees/linked/index", "worktrees/linked/HEAD", "refs/heads/main", "config"] {
            assert!(is_relevant(places, &create(&format!("/repo/.git/{state}"))), "{state}");
        }
        for noise in ["worktrees/other/index", "worktrees/linked/index.lock", "objects/ab"] {
            assert!(!is_relevant(places, &create(&format!("/repo/.git/{noise}"))), "{noise}");
        }
        // Of an ordinary repository, both are the folder that is in it.
        let same = Places::with_git("/repo".into(), vec!["/repo/.git".into(), "/repo/.git".into()]);
        assert_eq!(same.folders(), [Path::new("/repo")]);
        let inside =
            Places::with_git("/p.git/wt".into(), vec!["/p.git/worktrees/wt".into(), "/p.git".into()]);
        assert_eq!(inside.folders(), [Path::new("/p.git")]);
        assert!(is_relevant(&inside, &create("/p.git/wt/src/a.txt")));
        assert!(is_relevant(&inside, &create("/p.git/worktrees/wt/index")));
        assert!(!is_relevant(&inside, &create("/p.git/other/src/a.txt")));
        let apart = Places::with_git("/repo".into(), vec!["/a.git".into(), "/a.git".into()]);
        assert_eq!(apart.folders(), [Path::new("/repo"), Path::new("/a.git")]);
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
            watcher: notify::recommended_watcher(|_| {}).unwrap(),
            places: Places::new("/repo".into()),
            folders: vec!["/repo".into()],
            gone: Vec::new(),
            look_at: Instant::now(),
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

    /// One that watches `folder`, what it hears and what it tells.
    fn watching(
        folder: &Path,
        gone: Vec<PathBuf>,
    ) -> (Debounce<impl Fn()>, mpsc::Sender<Message>, mpsc::Receiver<()>) {
        let (messages, rx) = mpsc::channel();
        let (told, hears) = mpsc::channel();
        let events = messages.clone();
        let watcher = notify::recommended_watcher(move |event| {
            let _ = events.send(Message::Event(event));
        });
        let debounce = Debounce {
            rx,
            watcher: watcher.unwrap(),
            places: Places::new(folder.to_owned()),
            folders: vec![folder.to_owned()],
            gone,
            look_at: Instant::now() + LOOK_AGAIN,
            quiet: Duration::from_millis(50),
            on_change: move || {
                let _ = told.send(());
            },
        };
        (debounce, messages, hears)
    }

    #[test]
    fn a_watch_that_ended_with_an_error_starts_again() {
        let folder = std::env::temp_dir().join(format!("gud-watch-error-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (debounce, messages, hears) = watching(&folder, Vec::new());
        let thread = std::thread::spawn(move || debounce.run());
        let error = notify::Error::generic("no longer").add_path(folder.clone());
        messages.send(Message::Event(Err(error))).unwrap();
        hears.recv_timeout(LOOK_AGAIN * 3).expect("something may have changed meanwhile");
        std::fs::write(folder.join("a.txt"), "a").unwrap();
        hears.recv_timeout(Duration::from_secs(5)).expect("it is watched again");
        messages.send(Message::Stop).unwrap();
        thread.join().unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_folder_is_looked_for_while_files_keep_changing() {
        let folder = std::env::temp_dir().join(format!("gud-watch-back-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (mut debounce, messages, _) = watching(&folder, vec![folder.clone()]);
        let writer = std::thread::spawn(move || {
            // Until the other side has ended.
            while messages.send(Message::Event(Ok(create("/elsewhere/a.txt")))).is_ok() {
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let start = Instant::now();
        while !debounce.gone.is_empty() && start.elapsed() < LOOK_AGAIN * 3 {
            assert!(debounce.next(None).is_ok());
        }
        assert!(debounce.gone.is_empty(), "nobody has looked");
        assert!(start.elapsed() >= LOOK_AGAIN, "nor all the time");
        drop(debounce);
        writer.join().unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
    }

    fn create_no_path() -> Event {
        Event::new(notify::EventKind::Create(CreateKind::Any))
    }
}
