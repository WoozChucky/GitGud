//! A core to test with: settings in a folder of their own, secrets in memory,
//! and events that can be looked at.
#![allow(dead_code)] // no test file needs all of it

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use gud_app::lifecycle::interface::Interface;
use gud_app::{Core, CoreOptions, Event, EventSink};
use tempfile::TempDir;

/// Keeps what it is sent.
#[derive(Default)]
pub struct Events(pub Mutex<Vec<Event>>);

impl EventSink for Events {
    fn send(&self, event: Event) {
        self.0.lock().unwrap().push(event);
    }
}

/// The settings folder all tests of one file share. Empty at the start. Call
/// it before anything that reads settings; `core` does.
pub fn config() -> PathBuf {
    static START: Once = Once::new();
    // `state::common` for tests/state.rs
    let name = module_path!().split("::").next().unwrap();
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("gud-app-{name}"));
    START.call_once(|| {
        gud_store::credentials::use_memory();
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::env::set_var("GUD_CONFIG_DIR", &folder);
    });
    folder
}

/// Starts from the settings that are in `config` by now. Has no helpers, so
/// Git cannot ask for anything. Needs a tokio runtime.
pub fn core() -> (Core, Arc<Events>) {
    core_on(tokio::runtime::Handle::current(), PathBuf::new())
}

/// The same, on a runtime of its own and with a folder for helpers.
pub fn core_on(runtime: tokio::runtime::Handle, helpers: PathBuf) -> (Core, Arc<Events>) {
    make(runtime, helpers, Vec::new())
}

/// `core` of a GitGud that was started with these arguments.
pub fn core_opened_with(opened: Vec<OsString>) -> (Core, Arc<Events>) {
    make(tokio::runtime::Handle::current(), PathBuf::new(), opened)
}

fn make(runtime: tokio::runtime::Handle, helpers: PathBuf, opened: Vec<OsString>) -> (Core, Arc<Events>) {
    config();
    let events = Arc::new(Events::default());
    let core = Core::new(CoreOptions {
        events: events.clone(),
        runtime,
        helpers,
        version: "1.2.3",
        interface: Interface::Native,
        opened,
    });
    (core, events)
}

/// Raw git for fixtures.
pub fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git").args(args).current_dir(dir).output().expect("spawn git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
}

/// A repository with one commit, in a folder of its own inside `tmp`.
pub fn init_repo(tmp: &TempDir) -> PathBuf {
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.name", "Test Author"]);
    git(&repo, &["config", "user.email", "author@test.invalid"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.join("src/a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "c1"]);
    // Git reports long names; the temp folder may be given by its short one.
    let long = repo.canonicalize().unwrap();
    PathBuf::from(long.to_string_lossy().trim_start_matches(r"\\?\"))
}

pub fn text(path: &Path) -> String {
    path.display().to_string()
}

/// Waits until `done`, but not for ever.
pub async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..1000 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{what}: still waiting after 20 seconds");
}

/// A repository whose pushes to `origin` can be held up: Git notes "start"
/// and "end" of each one, and waits in between until it is let go.
pub struct SlowPush {
    pub tmp: TempDir,
    pub path: String,
}

impl SlowPush {
    pub fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let repo = init_repo(&tmp);
        git(tmp.path(), &["init", "-q", "--bare", "-b", "main", "origin.git"]);
        git(&repo, &["remote", "add", "origin", "../origin.git"]);
        let hooks = tmp.path().join("hooks");
        std::fs::create_dir(&hooks).unwrap();
        // Ends by itself, in case the test fails before it lets go.
        let hook = "#!/bin/sh\n\
            echo start >> ../log\n\
            for i in $(seq 200); do [ -e ../go ] && break; sleep 0.1; done\n\
            echo end >> ../log\n";
        std::fs::write(hooks.join("pre-push"), hook).unwrap();
        git(&repo, &["config", "core.hooksPath", &hooks.to_string_lossy()]);
        Self { path: text(&repo), tmp }
    }

    pub fn log(&self) -> Vec<String> {
        let log = std::fs::read_to_string(self.tmp.path().join("log")).unwrap_or_default();
        log.lines().map(String::from).collect()
    }

    pub async fn started(&self) {
        until("no push started", || !self.log().is_empty()).await;
    }

    pub fn let_go(&self) {
        std::fs::write(self.tmp.path().join("go"), "").unwrap();
    }
}

/// Leaves nothing behind: Git and its hook may still be in there.
impl Drop for SlowPush {
    fn drop(&mut self) {
        self.let_go();
        for _ in 0..500 {
            if std::fs::remove_dir_all(self.tmp.path()).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(std::thread::panicking(), "{} stays", self.tmp.path().display());
    }
}
