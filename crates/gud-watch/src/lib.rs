//! Debounced filesystem watching for a single repository: its working tree,
//! and the folders of Git that belong to it, wherever they are.
//!
//! `spawn()` invokes `on_change` once `quiet` has elapsed with no further
//! relevant events, or after [`LONGEST_WAIT`] when they do not end. Irrelevant
//! events (access-only kinds, git's own bookkeeping, notify errors) never
//! trigger it and never extend the window. It is given a [`Change`].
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

/// What has happened by the time somebody is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    /// Only what `git status` tells can be another now: files in the folder, or
    /// the index. When in doubt this is false.
    pub only_files: bool,
    /// When the last of it was heard of, and so by when all of it had happened.
    /// Who has begun to read after this has seen it.
    pub last: Instant,
}

/// The same while it is still gathered. What the disk has to be asked for is
/// only asked at the end: that is once, however many files a build writes.
#[derive(Debug, Clone, Copy)]
struct Heard {
    is_more: bool,
    /// Something became staged, or not staged any more.
    is_index: bool,
    /// Something came, went or has another name.
    is_moved: bool,
    last: Instant,
}

impl Heard {
    fn new(last: Instant, is_more: bool) -> Self {
        Self { is_more, is_index: false, is_moved: false, last }
    }

    fn and(self, other: Self) -> Self {
        Self {
            is_more: self.is_more || other.is_more,
            is_index: self.is_index || other.is_index,
            is_moved: self.is_moved || other.is_moved,
            last: self.last.max(other.last),
        }
    }

    /// Looks at the disk for what else could be another: submodules, for which
    /// the index says what belongs to them, and other worktrees. Either can go
    /// with a folder that is moved or deleted, which has no event for what is in
    /// it. One that came or went itself has been heard of.
    fn change(self, places: &Places) -> Change {
        let has_submodules = || places.root.join(".gitmodules").exists();
        let has_worktrees = || places.git.iter().any(|git| git.join("worktrees").exists());
        let is_more = self.is_more
            || ((self.is_index || self.is_moved) && has_submodules())
            || (self.is_moved && has_worktrees());
        Change { only_files: !is_more, last: self.last }
    }
}

/// What the debounce thread waits for. It sleeps until something comes: a
/// program that nobody uses should not be woken to ask whether it may stop.
enum Message {
    /// With the moment it came.
    Event(Instant, notify::Result<Event>),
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

    /// Where in the folders of Git this is. Nothing for a file of the repository,
    /// and for the Git folder of a repository in this one.
    fn inside<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = &'a Path> {
        // Lexical comparison: event paths share the representation passed to
        // `watch()` (notify 9).
        let is_file = move |git: &Path| path.starts_with(&self.root) && self.is_worktree_in(git);
        let git = self.git.iter().filter(move |git| !is_file(git));
        git.filter_map(move |git| path.strip_prefix(git).ok())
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
    on_change: impl Fn(Change) + Send + 'static,
) -> Result<FsWatcher, notify::Error> {
    let (messages, rx) = mpsc::channel();
    let events = messages.clone();
    let mut watcher = notify::recommended_watcher(move |event| {
        let _ = events.send(Message::Event(Instant::now(), event)); // nobody listens any more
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

impl<F: Fn(Change)> Debounce<F> {
    /// Returns on stop.
    fn run(mut self) {
        let mut longest = LONGEST_WAIT;
        while let Ok(change) = self.next(None) {
            let Some(change) = change else { continue };
            let Ok((change, is_quiet)) = self.settle(longest, change) else { return };
            longest = patience(longest, is_quiet);
            (self.on_change)(change.change(&self.places));
        }
    }

    /// Waits until something comes, or not longer than `until`. Answers with a
    /// relevant event, and with a folder that is back.
    fn next(&mut self, until: Option<Instant>) -> Result<Option<Heard>, Stopped> {
        let look_at = (!self.gone.is_empty()).then_some(self.look_at);
        let message = match until.into_iter().chain(look_at).min() {
            None => self.rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(end) => self.rx.recv_timeout(end.saturating_duration_since(Instant::now())),
        };
        let change = match message {
            Ok(message) => self.hear(message)?,
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Err(Stopped),
        };
        // Anything may have happened while it was gone.
        let back = self.is_one_back().then(|| Heard::new(Instant::now(), true));
        Ok(back.into_iter().chain(change).reduce(Heard::and))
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
    /// but not further than `longest`. False when that has cut it short. Also
    /// answers with all that happened, `change` included.
    fn settle(&mut self, longest: Duration, mut change: Heard) -> Result<(Heard, bool), Stopped> {
        let start = Instant::now();
        let (mut deadline, last) = (start + self.quiet, start + longest.max(self.quiet));
        loop {
            let now = Instant::now();
            if now >= deadline.min(last) {
                return Ok((change, deadline <= last));
            }
            if let Some(more) = self.next(Some(deadline.min(last)))? {
                change = change.and(more);
                deadline = Instant::now() + self.quiet;
            }
        }
    }

    /// What a relevant event has changed.
    fn hear(&mut self, message: Message) -> Result<Option<Heard>, Stopped> {
        let (change, paths, may_be_gone) = match message {
            Message::Stop => return Err(Stopped),
            Message::Event(at, Ok(event)) => {
                let may_be_gone = event.kind.is_remove();
                let change = is_relevant(&self.places, &event).then(|| heard(&self.places, &event, at));
                (change, event.paths, may_be_gone)
            }
            // The watch of a folder has ended. (An overflow is no error, but an
            // event that says to look at everything again.)
            Message::Event(_, Err(error)) => (None, error.paths, true),
        };
        if may_be_gone {
            let lost = |folder: &&PathBuf| paths.contains(folder) && !self.gone.contains(folder);
            if self.gone.is_empty() {
                self.look_at = Instant::now() + LOOK_AGAIN;
            }
            let lost: Vec<_> = self.folders.iter().filter(lost).cloned().collect();
            self.gone.extend(lost);
        }
        Ok(change)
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
        let mut inside = places.inside(path).peekable();
        if inside.peek().is_none() {
            return true;
        }
        inside.any(is_state) && !(is_content && path.is_dir())
    })
}

/// What a relevant event can have changed.
fn heard(places: &Places, event: &Event, at: Instant) -> Heard {
    if event.need_rescan() || event.paths.is_empty() {
        return Heard::new(at, true);
    }
    let is_content = matches!(event.kind, EventKind::Modify(kind) if !matches!(kind, ModifyKind::Name(_)));
    // Also `.gitmodules`, and `.gitconfig`, which the settings may include.
    let is_of_git = |part: &std::ffi::OsStr| {
        part.as_encoded_bytes().get(..4).is_some_and(|start| start.eq_ignore_ascii_case(b".git"))
    };
    let one = |path: &PathBuf| {
        let mut inside = places.inside(path).peekable();
        if inside.peek().is_some() {
            let (index, other): (Vec<_>, Vec<_>) =
                inside.filter(|rest| is_state(rest)).partition(|rest| *rest == Path::new("index"));
            return Heard { is_index: !index.is_empty(), ..Heard::new(at, !other.is_empty()) };
        }
        let is_file = path.strip_prefix(&places.root).is_ok_and(|rest| {
            rest != Path::new("") && !rest.components().any(|part| is_of_git(part.as_os_str()))
        });
        Heard { is_moved: !is_content, ..Heard::new(at, !is_file) }
    };
    event.paths.iter().map(one).fold(Heard::new(at, false), Heard::and)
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
                | "REVERT_HEAD"
                | "MERGE_MSG"
                | "sequencer"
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
            "MERGE_MSG.lock",
            "AUTO_MERGE",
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
            "MERGE_HEAD",
            "MERGE_MSG",
            "REVERT_HEAD",
            "CHERRY_PICK_HEAD",
            "sequencer/todo",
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
            on_change: move |_| told.send(()).unwrap(),
        };
        let thread = std::thread::spawn(move || debounce.run());
        let send = |event| messages.send(Message::Event(Instant::now(), event)).unwrap();
        send(Err(notify::Error::generic("no longer")));
        send(Ok(create("/repo/a.txt")));
        send(Err(notify::Error::generic("again")));
        hears.recv_timeout(Duration::from_secs(5)).expect("the change after the error is told");
        assert!(hears.recv_timeout(Duration::from_millis(200)).is_err(), "an error is no change");
        messages.send(Message::Stop).unwrap();
        thread.join().unwrap();
    }

    /// One that watches `folder`, what it hears and what it tells.
    fn watching(
        folder: &Path,
        gone: Vec<PathBuf>,
    ) -> (Debounce<impl Fn(Change)>, mpsc::Sender<Message>, mpsc::Receiver<Change>) {
        let (messages, rx) = mpsc::channel();
        let (told, hears) = mpsc::channel();
        let events = messages.clone();
        let watcher = notify::recommended_watcher(move |event| {
            let _ = events.send(Message::Event(Instant::now(), event));
        });
        let debounce = Debounce {
            rx,
            watcher: watcher.unwrap(),
            places: Places::new(folder.to_owned()),
            folders: vec![folder.to_owned()],
            gone,
            look_at: Instant::now() + LOOK_AGAIN,
            quiet: Duration::from_millis(50),
            on_change: move |change| {
                let _ = told.send(change);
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
        messages.send(Message::Event(Instant::now(), Err(error))).unwrap();
        let change = hears.recv_timeout(LOOK_AGAIN * 3).expect("something may have changed meanwhile");
        assert!(!change.only_files, "nobody knows what");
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
            while messages.send(Message::Event(Instant::now(), Ok(create("/elsewhere/a.txt")))).is_ok() {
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

    fn is_only_files(places: &Places, event: &Event) -> bool {
        heard(places, event, Instant::now()).change(places).only_files
    }

    #[test]
    fn a_change_is_only_of_files_when_nothing_else_can_be_another() {
        let repo = std::env::temp_dir().join(format!("gud-watch-only-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        let git = repo.join(".git");
        std::fs::create_dir_all(&git).unwrap();
        let places = &Places::new(repo.clone());
        let content = EventKind::Modify(ModifyKind::Any);
        let renamed = EventKind::Modify(ModifyKind::Name(RenameMode::Any));
        let removed = EventKind::Remove(RemoveKind::Any);
        let is_only = |kind: EventKind, path: &str| {
            let event = Event::new(kind).add_path(repo.join(path));
            assert!(is_relevant(places, &event), "{path}");
            is_only_files(places, &event)
        };
        let created = EventKind::Create(CreateKind::Any);
        for kind in [content, created, renamed, removed] {
            assert!(is_only(kind, "src/a.txt") && is_only(kind, ".git/index") && is_only(kind, "gitlike"));
            for other in [
                ".git/HEAD",
                ".git/refs/heads/main",
                ".git/config",
                ".git/rebase-merge/done",
                ".git/worktrees/other",
                "sub/.git/index",
                "sub/.git",
                ".gitmodules",
                ".GitConfig",
                "",
            ] {
                assert!(!is_only(kind, other), "{other}");
            }
        }
        // One of another worktree says nothing here, but comes along.
        let staged = Event::new(renamed).add_path(git.join("index.lock")).add_path(git.join("index"));
        assert!(is_only_files(places, &staged));
        let both = Event::new(renamed).add_path(repo.join("a")).add_path(git.join("config"));
        assert!(!is_only_files(places, &both));
        assert!(!is_only_files(places, &create_no_path()));
        let mut rescan = Event::new(content).add_path(repo.join("a"));
        rescan.attrs.set_flag(notify::event::Flag::Rescan);
        assert!(!is_only_files(places, &rescan));

        // The folder of a worktree could be the one that went.
        std::fs::create_dir(git.join("worktrees")).unwrap();
        assert!(is_only(content, "src/a.txt") && is_only(renamed, ".git/index"));
        assert!(!is_only(renamed, "src") && !is_only(removed, "src") && !is_only(created, "src"));
        std::fs::remove_dir(git.join("worktrees")).unwrap();
        assert!(is_only(removed, "src"));
        std::fs::write(repo.join(".gitmodules"), "").unwrap();
        assert!(is_only(content, "src/a.txt") && !is_only(removed, "src"));
        assert!(!is_only(renamed, ".git/index"), "what a submodule should have is in it");
        std::fs::remove_dir_all(&repo).unwrap();
    }

    #[test]
    fn what_comes_together_is_told_together() {
        let folder = std::env::temp_dir().join(format!("gud-watch-both-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (debounce, messages, hears) = watching(&folder, Vec::new());
        let thread = std::thread::spawn(move || debounce.run());
        let at = Instant::now() + Duration::from_secs(60);
        let send = |at, path: &str| {
            let event = create(&folder.join(path).to_string_lossy());
            messages.send(Message::Event(at, Ok(event))).unwrap();
        };
        send(at, "a.txt");
        send(at - Duration::from_secs(1), ".git/HEAD");
        let hear = || hears.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(hear(), Change { only_files: false, last: at });
        send(at, "b.txt");
        assert_eq!(hear(), Change { only_files: true, last: at });
        messages.send(Message::Stop).unwrap();
        thread.join().unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// A plain save before or after it takes nothing away from what else came.
    #[test]
    fn a_save_hides_nothing_that_comes_with_it() {
        let folder = std::env::temp_dir().join(format!("gud-watch-hides-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join(".git").join("worktrees")).unwrap();
        std::fs::write(folder.join(".gitmodules"), "").unwrap();
        let (mut debounce, messages, _hears) = watching(&folder, Vec::new());
        let content = EventKind::Modify(ModifyKind::Any);
        let renamed = EventKind::Modify(ModifyKind::Name(RenameMode::Any));
        let save = (content, "a.txt");
        for (what, only_files) in [
            (save, true),
            ((renamed, "sub"), false),
            ((EventKind::Remove(RemoveKind::Any), "sub"), false),
            ((content, ".git/index"), false),
            ((content, ".git/HEAD"), false),
        ] {
            for burst in [[what, save, save], [save, what, save], [save, save, what]] {
                for (kind, path) in burst {
                    let event = Event::new(kind).add_path(folder.join(path));
                    messages.send(Message::Event(Instant::now(), Ok(event))).unwrap();
                }
                let Ok(Some(first)) = debounce.next(None) else { panic!("nothing was heard") };
                let Ok((all, _)) = debounce.settle(LONGEST_WAIT, first) else { panic!("it has stopped") };
                assert_eq!(all.change(&debounce.places).only_files, only_files, "{burst:?}");
            }
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    fn create_no_path() -> Event {
        Event::new(notify::EventKind::Create(CreateKind::Any))
    }
}
