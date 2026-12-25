//! A computer for one test: a folder with settings and repositories, and a
//! real core that works there.

use std::cell::RefCell;
use std::future::Future;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use gitgud_native::app::AppModel;
use gitgud_native::bridge::Bridge;
use gitgud_native::{texts, ui};
use gpui_kit::{Entity, TestAppContext};
use gud_app::addresses::{set_addresses, Addresses};
use gud_app::Core;
use gud_store::{ProfileDraft, Settings};
use tempfile::TempDir;
use tokio::runtime::{Handle, Runtime};

use super::host::Host;

pub struct Place {
    folder: Option<TempDir>,
    cx: TestAppContext,
    /// Ends with the place, and with it whatever is still at work there.
    runtime: Option<Runtime>,
    /// All that work in it.
    cores: RefCell<Vec<Core>>,
    /// The folder of the settings is one for the whole process.
    _alone: MutexGuard<'static, ()>,
}

static RUNTIME: Mutex<Option<Handle>> = Mutex::new(None);

/// That of the [`Place`] there is.
pub fn runtime() -> Handle {
    RUNTIME.lock().unwrap().clone().expect("there is no place")
}

/// What comes from the core. A test that waits for ever says nothing.
pub fn soon<T>(answer: impl Future<Output = T>) -> T {
    let limited = async { tokio::time::timeout(Duration::from_secs(60), answer).await };
    runtime().block_on(limited).expect("an answer")
}

impl Place {
    pub fn new(cx: &mut TestAppContext) -> Self {
        static ALONE: Mutex<()> = Mutex::new(());
        let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let folder = tempfile::tempdir().unwrap();
        std::env::set_var("GUD_CONFIG_DIR", folder.path().join("config"));
        gud_store::credentials::use_memory();
        // No test asks another computer: not the core, and not Git.
        set_addresses(Addresses::default());
        std::env::set_var("GIT_ALLOW_PROTOCOL", "file");
        cx.executor().allow_parking();
        cx.update(|cx| {
            ui::init(cx);
            texts::init(Some("en"), cx);
        });
        let runtime = Runtime::new().unwrap();
        *RUNTIME.lock().unwrap() = Some(runtime.handle().clone());
        Self {
            folder: Some(folder),
            cx: cx.clone(),
            runtime: Some(runtime),
            cores: RefCell::default(),
            _alone: alone,
        }
    }

    /// The program as it is before its profile is loaded.
    pub fn model(&self, cx: &mut TestAppContext) -> Entity<AppModel> {
        let bridge = Bridge::new(runtime());
        self.cores.borrow_mut().push(bridge.core().clone());
        cx.update(|cx| AppModel::new(bridge, cx))
    }

    /// The profile has an account there: "github", "gitlab", "bitbucket",
    /// "azure-devops", "codeberg", "jira" or "trello". For a repository there,
    /// this is what its `origin` has to be. Call it before the window opens.
    ///
    /// GitHub is asked below `/api/v3`, GitLab below `/api/v4`, Jira below
    /// `/rest/api/2`, and the others as [`Host::addresses`] says.
    pub fn connected_to(&self, host: &Host, provider: &str) -> String {
        set_addresses(host.addresses());
        let address = host.address().to_owned();
        let mut settings = Settings::load().unwrap();
        let of_host = |settings: &mut Settings| match provider {
            "github" => settings.hosting.github_base_url = Some(address.clone()),
            "gitlab" => settings.hosting.gitlab_base_url = Some(address.clone()),
            "jira" => settings.jira.site_url = Some(address.clone()),
            "trello" => settings.trello.api_key = Some("the-key".into()),
            "bitbucket" | "azure-devops" | "codeberg" => (),
            _ => panic!("GitGud does not know {provider}"),
        };
        settings.change(of_host).unwrap();
        settings.vault().set_token(provider, "the-token").unwrap();
        match provider {
            "bitbucket" => "https://bitbucket.org/example/shop.git".into(),
            "azure-devops" => "https://dev.azure.com/example/project/_git/shop".into(),
            "codeberg" => "https://codeberg.org/example/shop.git".into(),
            _ => format!("{address}/example/shop.git"),
        }
    }

    /// Another profile with an account of its own there, whose token is
    /// `other-token`. The first one stays active. Call it before the window opens.
    pub fn other_profile_at(&self, host: &Host, provider: &str, cx: &mut TestAppContext) -> String {
        let core = self.model(cx).read_with(cx, |model, _| model.bridge().core().clone());
        let first = core.list_profiles().unwrap().active;
        let draft = ProfileDraft { name: "Work".into(), ..Default::default() };
        let id = core.create_profile(draft).unwrap().profiles.last().unwrap().id.clone();
        core.switch_profile(id.clone()).unwrap();
        self.connected_to(host, provider);
        Settings::load().unwrap().vault().set_token(provider, "other-token").unwrap();
        core.switch_profile(first).unwrap();
        id
    }

    /// A repository with one commit whose `origin` is with that host.
    pub fn repo_at(&self, host: &Host, provider: &str) -> String {
        let origin = self.connected_to(host, provider);
        let path = self.repo("shop");
        git(&path, &["remote", "add", "origin", &origin]);
        path
    }

    /// From now on models use a Git in which one command can be made to fail.
    #[cfg(windows)]
    pub fn failing_git(&self) -> FailingGit {
        let file = self.folder.as_ref().unwrap().path().join("git.cmd");
        let script = [
            "@if \"%~1\"==\"%GUD_TEST_FAILS%\" exit /b 1",
            "@if \"%~1 %~2\"==\"%GUD_TEST_FAILS%\" exit /b 1",
            "@git.exe %*",
            "@if \"%~1-late\"==\"%GUD_TEST_FAILS%\" exit /b 1",
            "",
        ];
        std::fs::write(&file, script.join("\r\n")).unwrap();
        let git = FailingGit(());
        git.fails("");
        std::env::set_var("GUD_GIT_BIN", file);
        git
    }

    /// Another remote of that repository, in a folder. GitGud fetches all of
    /// them, and Git goes to no server in a test.
    pub fn mirror(&self, path: &str) -> String {
        let mirror = self.repo("mirror");
        git(path, &["remote", "add", "mirror", &mirror]);
        mirror
    }

    pub fn path(&self, name: &str) -> String {
        self.folder
            .as_ref()
            .unwrap()
            .path()
            .canonicalize()
            .unwrap()
            .join(name)
            .display()
            .to_string()
            .replace(r"\\?\", "")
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

/// Ends before the [`Place`], which only one test at a time has.
#[cfg(windows)]
pub struct FailingGit(());

#[cfg(windows)]
impl FailingGit {
    /// `status`, two words of the command, or `log-late` to fail after it.
    pub fn fails(&self, command: &str) {
        std::env::set_var("GUD_TEST_FAILS", command);
    }
}

#[cfg(windows)]
impl Drop for FailingGit {
    fn drop(&mut self) {
        std::env::remove_var("GUD_GIT_BIN");
        std::env::remove_var("GUD_TEST_FAILS");
    }
}

/// Leaves nothing behind. What a model changed is written a moment later: into a
/// folder that would come back, or into that of the next test.
impl Drop for Place {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.cx.quit(); // the views have shells that run in there
        }
        let (cores, runtime) = (self.cores.take(), self.runtime.take().unwrap());
        for core in &cores {
            let _ = runtime.block_on(core.run_ordered(|_| Ok(()))); // the last of them
        }
        runtime.shutdown_timeout(Duration::from_secs(20));
        for core in &cores {
            core.shutdown();
            core.save_nothing_more();
        }
        let folder = self.folder.take().unwrap().keep();
        let start = Instant::now();
        // Git may still work there for the model.
        while let Err(e) = std::fs::remove_dir_all(&folder) {
            if start.elapsed() > Duration::from_secs(20) {
                assert!(std::thread::panicking(), "{} stays: {e}", folder.display());
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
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
