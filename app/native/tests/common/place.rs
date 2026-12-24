//! A computer for one test: a folder with settings and repositories, and a
//! real core that works there.

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use gitgud_native::app::AppModel;
use gitgud_native::bridge::Bridge;
use gitgud_native::{texts, ui};
use gpui_kit::{Entity, TestAppContext};
use tempfile::TempDir;
use tokio::runtime::Runtime;

pub struct Place {
    folder: TempDir,
    /// The folder of the settings is one for the whole process.
    _alone: MutexGuard<'static, ()>,
}

pub fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| Runtime::new().unwrap())
}

impl Place {
    pub fn new(cx: &mut TestAppContext) -> Self {
        static ALONE: Mutex<()> = Mutex::new(());
        let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let folder = tempfile::tempdir().unwrap();
        std::env::set_var("GUD_CONFIG_DIR", folder.path().join("config"));
        cx.executor().allow_parking();
        cx.update(|cx| {
            ui::init(cx);
            texts::init(Some("en"), cx);
        });
        Self { folder, _alone: alone }
    }

    /// The program as it is before its profile is loaded.
    pub fn model(&self, cx: &mut TestAppContext) -> Entity<AppModel> {
        let bridge = Bridge::new(runtime().handle().clone());
        cx.update(|cx| AppModel::new(bridge, cx))
    }

    pub fn path(&self, name: &str) -> String {
        self.folder.path().canonicalize().unwrap().join(name).display().to_string().replace(r"\\?\", "")
    }

    /// A repository without commits.
    pub fn empty_repo(&self, name: &str) -> String {
        let path = self.path(name);
        std::fs::create_dir_all(&path).unwrap();
        git(&path, &["init", "-q", "-b", "main"]);
        for (key, value) in [
            ("user.name", "Test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
        ] {
            git(&path, &["config", key, value]);
        }
        path
    }

    /// A repository with one commit of `a.txt`.
    pub fn repo(&self, name: &str) -> String {
        let path = self.empty_repo(name);
        commit(&path, "a.txt", "one\n", "First");
        path
    }
}

pub fn git(path: &str, args: &[&str]) -> String {
    let run = Command::new("git").args(args).current_dir(path).output().unwrap();
    assert!(run.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&run.stderr));
    String::from_utf8(run.stdout).unwrap().trim().to_owned()
}

pub fn write(path: &str, file: &str, text: &str) {
    std::fs::write(Path::new(path).join(file), text).unwrap();
}

/// Writes a file and commits it. Gives back the id of the commit.
pub fn commit(path: &str, file: &str, text: &str, message: &str) -> String {
    write(path, file, text);
    git(path, &["add", file]);
    git(path, &["commit", "-q", "-m", message]);
    git(path, &["rev-parse", "HEAD"])
}

/// A line of commits on `main`, by `git fast-import`: quicker than one Git for
/// each. They follow those that are there.
pub fn many_commits(path: &str, count: usize) {
    commits(path, "Commit", count);
}

pub fn commits(path: &str, name: &str, count: usize) {
    let mut git = Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = std::io::BufWriter::new(git.stdin.take().unwrap());
    let is_first = !Path::new(path).join(".git/refs/heads/main").exists();
    for at in 0..count {
        let text = format!("{name} {at}");
        let time = 1_700_000_000 + at;
        let from = if at == 0 && !is_first { "from refs/heads/main^0\n" } else { "" };
        writeln!(
            input,
            "commit refs/heads/main\ncommitter A <a@b> {time} +0000\ndata {}\n{text}\n{from}",
            text.len()
        )
        .unwrap();
    }
    drop(input);
    assert!(git.wait().unwrap().success());
}

/// The core works on threads that a test cannot step, so both clocks run here.
/// Patient, because starting Git takes long while something else is built.
pub fn until(cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    let start = Instant::now();
    cx.run_until_parked();
    while !done(cx) {
        assert!(start.elapsed() < Duration::from_secs(60), "{what}");
        wait(cx, 5);
    }
}

pub fn wait(cx: &mut TestAppContext, milliseconds: u64) {
    let start = Instant::now();
    std::thread::sleep(Duration::from_millis(milliseconds.min(5)));
    while start.elapsed() < Duration::from_millis(milliseconds) {
        cx.executor().advance_clock(Duration::from_millis(5));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    cx.executor().advance_clock(Duration::from_millis(5));
    cx.run_until_parked();
}
