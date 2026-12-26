//! A repository in which each operation stops with a conflict.
#![allow(dead_code)] // each file uses some of it

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gud_git::{GitExecutor, StoppedKind};
use tempfile::TempDir;
use StoppedKind::{CherryPick, Merge, Rebase, Revert};

pub const KINDS: [StoppedKind; 4] = [Merge, Revert, CherryPick, Rebase];

pub fn command(kind: StoppedKind) -> &'static str {
    match kind {
        Merge => "merge",
        Revert => "revert",
        CherryPick => "cherry-pick",
        Rebase => "rebase",
    }
}

pub fn run_with(dir: &Path, args: &[&str], input: &[u8]) -> (bool, String) {
    let mut git = Command::new("git");
    git.args(args).current_dir(dir).env("GIT_EDITOR", ":").env("GIT_SEQUENCE_EDITOR", ":");
    git.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut git = git.spawn().unwrap();
    let _ = git.stdin.take().unwrap().write_all(input); // some do not read it
    let out = git.wait_with_output().unwrap();
    let words = [&out.stdout[..], &out.stderr].concat();
    (out.status.success(), String::from_utf8_lossy(&words).into_owned())
}

pub fn run(dir: &Path, args: &[&str]) -> (bool, String) {
    run_with(dir, args, b"")
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let (worked, words) = run(dir, args);
    assert!(worked, "git {args:?}: {words}");
    words.trim_end().to_owned()
}

pub fn write(repo: &Path, file: &str, text: &str) {
    let file = repo.join(file);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

pub fn read(repo: &Path, file: &str) -> Option<String> {
    std::fs::read_to_string(repo.join(file)).ok()
}

pub fn commit(repo: &Path, files: &[(&str, &str)], message: &str) -> String {
    files.iter().for_each(|(file, text)| write(repo, file, text));
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", message]);
    git(repo, &["rev-parse", "HEAD"])
}

pub fn exec() -> GitExecutor {
    // If Git asked for a message where it should not, this would fail.
    GitExecutor::system().with_env("GIT_EDITOR", "false").with_env("GIT_SEQUENCE_EDITOR", ":")
}

/// A Git with something that happens before its commands, in the words of `cmd`.
#[cfg(windows)]
pub fn odd_git(repo: &Path, before: &str) -> GitExecutor {
    let file = repo.with_file_name("odd git.cmd");
    std::fs::write(&file, format!("{before}\r\n@git %*\r\n")).unwrap();
    GitExecutor::with_bin(file).with_env("GIT_EDITOR", ":")
}

/// Does this once, right before the first command with `at` in it.
#[cfg(windows)]
pub fn once_before(repo: &Path, at: &str, what: &str) -> GitExecutor {
    let _ = std::fs::remove_file(repo.with_file_name("done"));
    let is_it = format!("@echo %* | findstr /c:\"{at}\" >nul && if not exist ..\\done");
    odd_git(repo, &format!("{is_it} (echo x>..\\done& {what})"))
}

/// All that Git and the folder say, to see that nothing was changed.
pub fn state(repo: &Path) -> [String; 3] {
    let status = git(repo, &["status", "--porcelain=v2", "--untracked-files=all", "--ignored"]);
    [status, git(repo, &["ls-files", "-s", "-v"]), git(repo, &["rev-parse", "HEAD"])]
}

/// `main` and `feature` both change `a.txt`. `feature` also changes
/// `clean.txt`, deletes `gone.txt` and adds `new.txt`, which merge without a
/// conflict; `other.txt` and `b.txt` are the same everywhere.
pub struct World {
    pub tmp: TempDir,
    pub repo: PathBuf,
    pub feature: String,
}

impl World {
    pub fn new() -> Self {
        Self::with(|_| ())
    }

    /// With more in the first commit.
    pub fn with(more: impl Fn(&Path)) -> Self {
        Self::fill(TempDir::new().unwrap(), &[], more)
    }

    pub fn fill(tmp: TempDir, init: &[&str], more: impl Fn(&Path)) -> Self {
        let repo = tmp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &[&["init", "-q", "-b", "main"], init].concat());
        for (key, value) in [
            ("user.name", "Test"),
            ("user.email", "test@test.invalid"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
        ] {
            git(&repo, &["config", key, value]);
        }
        let base = [
            ("a.txt", "base\n"),
            ("clean.txt", "base\n"),
            ("gone.txt", "gone\n"),
            ("other.txt", "o\n"),
            ("b.txt", "b\n"),
        ];
        more(&repo);
        commit(&repo, &base, "base");
        git(&repo, &["checkout", "-q", "-b", "feature"]);
        std::fs::remove_file(repo.join("gone.txt")).unwrap();
        let files = [("a.txt", "feature\n"), ("clean.txt", "feature\n"), ("new.txt", "new\n")];
        let feature = commit(&repo, &files, "Change it all");
        git(&repo, &["checkout", "-q", "main"]);
        commit(&repo, &[("a.txt", "main\n")], "Main goes on");
        Self { tmp, repo, feature }
    }

    /// Runs into the conflict. For a revert, `feature` is a commit in between.
    pub fn stop(&self, kind: StoppedKind) {
        let repo = &self.repo;
        if kind == Rebase {
            git(repo, &["checkout", "-q", "feature"]);
        } else if kind == Revert {
            git(repo, &["reset", "-q", "--hard", "feature"]);
            commit(repo, &[("a.txt", "main\n")], "Main goes on");
        }
        self.stop_again(kind);
    }

    /// When everything is as [`stop`](Self::stop) has left it.
    pub fn stop_again(&self, kind: StoppedKind) {
        let (worked, words) = match kind {
            Merge => run(&self.repo, &["merge", "feature"]),
            CherryPick => run(&self.repo, &["cherry-pick", "feature"]),
            Rebase => run(&self.repo, &["rebase", "main"]),
            Revert => run(&self.repo, &["revert", "--no-edit", "feature"]),
        };
        assert!(!worked && words.contains("CONFLICT"), "{kind:?}: {words}");
    }

    /// Merges two branches at once, which do not agree about `b.txt`.
    pub fn stop_with_several(&self) {
        let repo = &self.repo;
        for branch in ["one", "two"] {
            git(repo, &["checkout", "-q", "-b", branch, "main"]);
            commit(repo, &[("b.txt", &format!("{branch}\n")), (branch, "new\n")], branch);
        }
        git(repo, &["checkout", "-q", "main"]);
        commit(repo, &[("main.txt", "main\n")], "More on main");
        assert!(!run(repo, &["merge", "one", "two"]).0);
        assert_eq!(git(repo, &["diff", "--name-only", "--diff-filter=U"]), "b.txt");
    }

    /// A branch `topic` on top of `main`, with three commits.
    pub fn topic(&self) {
        let repo = &self.repo;
        git(repo, &["checkout", "-q", "-b", "topic", "main"]);
        commit(repo, &[("f.txt", "1\n"), ("g.txt", "g\n")], "One");
        commit(repo, &[("f.txt", "2\n")], "Two");
        commit(repo, &[("h.txt", "h\n")], "Three");
    }

    /// Rebases what is checked out onto `main`, with these steps.
    pub fn rebase_with(&self, steps: &str) {
        self.rebase_onto("main", steps);
    }

    pub fn rebase_onto(&self, onto: &str, steps: &str) {
        let file = self.repo.join(".git/steps");
        std::fs::write(&file, steps).unwrap();
        let editor = format!("sequence.editor=cp '{}'", file.to_string_lossy().replace('\\', "/"));
        let mut rebase = Command::new("git");
        rebase.args(["-c", &editor, "rebase", "-q", "-i", onto]).current_dir(&self.repo);
        let out = rebase.env("GIT_EDITOR", ":").output().unwrap();
        assert!(self.repo.join(".git/rebase-merge").exists(), "{}", String::from_utf8_lossy(&out.stderr));
    }
}
