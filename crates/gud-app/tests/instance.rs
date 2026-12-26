//! One GitGud, however often it is started: with real processes, each of
//! which ends by itself after a minute at the latest.
#![cfg(windows)]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use tempfile::TempDir;

const LIMIT: Duration = Duration::from_secs(25);

/// A folder for settings, so that these starts meet neither the user's GitGud
/// nor those of another test, and folders to open.
struct Place(TempDir);

impl Place {
    fn new() -> Self {
        let place = Self(TempDir::new().unwrap());
        for folder in ["config", "one", "two", "three", "sub/one"] {
            std::fs::create_dir_all(place.0.path().join(folder)).unwrap();
        }
        place
    }

    fn folder(&self, name: &str) -> String {
        self.0.path().join(name).to_str().unwrap().replace('/', "\\")
    }

    fn start(&self, mode: &str, cwd: &str, args: &[&str]) -> Probe {
        self.start_as(Path::new(env!("CARGO_BIN_EXE_instance-probe")), mode, cwd, args)
    }

    fn start_as(&self, program: &Path, mode: &str, cwd: &str, args: &[&str]) -> Probe {
        let mut child = Command::new(program)
            .args(args)
            .current_dir(self.folder(cwd))
            .env("GUD_CONFIG_DIR", self.folder("config"))
            .env("PROBE", mode)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (sender, lines) = channel();
        let output = BufReader::new(child.stdout.take().unwrap());
        thread::spawn(move || output.lines().map_while(Result::ok).try_for_each(|line| sender.send(line)));
        Probe { child, lines }
    }
}

struct Probe {
    child: Child,
    lines: Receiver<String>,
}

impl Probe {
    fn says(&self) -> String {
        self.lines.recv_timeout(LIMIT).expect("it says nothing")
    }

    /// The folders it is asked to open, once it is.
    fn opens(&self) -> Vec<String> {
        let line = self.says();
        serde_json::from_str(&line).unwrap_or_else(|_| panic!("{line}"))
    }

    fn go(&mut self) {
        self.child.stdin.as_mut().unwrap().write_all(b"go\n").unwrap();
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn a_second_start_hands_its_folder_to_the_first() {
    let place = Place::new();
    let (one, two) = (place.folder("one"), place.folder("two"));
    let first = place.start("", "", &[&one]);
    assert_eq!(first.says(), "first");
    assert_eq!(first.opens(), [one]);

    assert_eq!(place.start("", "", &[&two, "--updated", "not there"]).says(), "forwarded");
    assert_eq!(first.opens(), [place.folder("two")]);
    // Nothing to open is still a reason to come to the front.
    assert_eq!(place.start("", "", &[]).says(), "forwarded");
    assert_eq!(first.opens(), [""; 0]);
    let uri = format!("GitGud://repo/{}", two.replace('\\', "/").replace("two", "a%20b%7Cc%C3%BC"));
    assert_eq!(place.start("", "", &[&uri]).says(), "forwarded");
    assert_eq!(first.opens(), [two.replace("two", "a b|cü")]);
}

#[test]
fn a_relative_folder_is_the_one_the_user_sees() {
    let place = Place::new();
    let first = place.start("", "sub", &["one"]);
    assert_eq!(first.says(), "first");
    assert_eq!(first.opens(), [place.folder("sub/one")]);
    assert_eq!(place.start("", "", &["one", "./two", "sub\\..\\three", ""]).says(), "forwarded");
    assert_eq!(first.opens(), [place.folder("one"), place.folder("two"), place.folder("three")]);
    assert_eq!(place.start("", "two", &["."]).says(), "forwarded");
    assert_eq!(first.opens(), [place.folder("two")]);
}

#[test]
fn what_arrives_before_anybody_listens_comes_once_and_in_order() {
    let place = Place::new();
    let mut first = place.start("late", "", &["one", "two"]);
    assert_eq!(first.says(), "first");
    for folder in ["three", "one", "two"] {
        assert_eq!(place.start("", "", &[folder]).says(), "forwarded");
    }
    first.go();
    let all: Vec<_> = ["one", "two", "three", "one", "two"].map(|name| place.folder(name)).into();
    assert_eq!(first.opens(), all);
    assert_eq!(place.start("", "", &["three"]).says(), "forwarded");
    assert_eq!(first.opens(), [place.folder("three")]);
}

#[test]
fn two_starts_at_the_same_moment_are_one_gitgud_with_both_folders() {
    for _ in 0..10 {
        let place = Place::new();
        let starts = [place.start("", "", &["one"]), place.start("", "", &["two"])];
        let said = [starts[0].says(), starts[1].says()];
        let first = said.iter().position(|said| said == "first").expect("nobody is the first");
        assert_eq!(said[1 - first], "forwarded");
        let mut opened = Vec::new();
        while opened.len() < 2 {
            opened.extend(starts[first].opens());
        }
        let mut both = [place.folder("one"), place.folder("two")];
        both.swap(0, first);
        assert_eq!(opened, both);
    }
}

#[test]
fn copies_with_other_settings_leave_each_other_alone() {
    let (here, there) = (Place::new(), Place::new());
    let first = here.start("", "", &["one"]);
    let other = there.start("", "", &["one"]);
    assert_eq!([first.says(), other.says()], ["first", "first"]);
}

#[test]
fn a_gitgud_that_does_not_answer_is_reported_after_ten_seconds() {
    let place = Place::new();
    let frozen = place.start("frozen", "", &["one"]);
    assert_eq!(frozen.says(), "first");
    let start = Instant::now();
    let mut second = place.start("", "", &["two"]);
    assert_eq!(second.says(), "silent false", "no program to offer to close: it is not called gitgud");
    let waited = start.elapsed();
    assert!(waited > Duration::from_secs(9) && waited < Duration::from_secs(14), "{waited:?}");
    assert!(second.child.wait().unwrap().success());
    let log = std::fs::read_to_string(place.0.path().join("config/logs/problems.log")).unwrap();
    assert!(log.contains("does not answer"), "{log}");
}

#[test]
fn a_gitgud_that_does_not_answer_can_be_closed() {
    let place = Place::new();
    let program = PathBuf::from(place.folder("gitgud.exe"));
    std::fs::copy(env!("CARGO_BIN_EXE_instance-probe"), &program).unwrap();
    let mut frozen = place.start_as(&program, "frozen", "", &["one"]);
    assert_eq!(frozen.says(), "first");
    let second = place.start("close", "", &["two"]);
    assert_eq!([second.says(), second.says()], ["closed true", "first"]);
    assert_eq!(second.opens(), [place.folder("two")]);
    assert!(!frozen.child.wait().unwrap().success());
}

/// Nobody would open what a program gets while it ends.
#[test]
fn a_start_while_gitgud_ends_waits_and_takes_over() {
    let place = Place::new();
    let mut leaving = place.start("leaving", "", &["one"]);
    assert_eq!([leaving.says(), leaving.says(), leaving.says()][2], "leaving");
    let next = place.start("asking", "", &["two"]);
    assert_eq!(next.says(), "asking");
    // Long enough to give its folder away, which takes a few milliseconds.
    let answer = next.lines.recv_timeout(Duration::from_secs(1));
    assert_eq!(answer, Err(RecvTimeoutError::Timeout), "the GitGud that ends still answers");
    leaving.go();
    let start = Instant::now();
    assert_eq!(next.says(), "first");
    assert!(start.elapsed() < Duration::from_secs(5), "it noticed late");
    assert_eq!(next.opens(), [place.folder("two")]);
    let more = leaving.lines.recv_timeout(LIMIT);
    assert_eq!(more, Err(RecvTimeoutError::Disconnected), "it said nothing more and ended");
}

fn account_control() -> bool {
    let policies = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System";
    let on = winreg::HKLM.open_subkey(policies).and_then(|key| key.get_value::<u32, _>("EnableLUA"));
    on.map_or(true, |on| on != 0)
}

/// With real rights of Windows, turned round: an administrator's GitGud is to
/// the user's what the user's is to one with fewer rights.
#[test]
fn a_gitgud_with_more_rights_is_reported_and_gets_nothing() {
    let place = Place::new();
    let first = place.start("", "", &["one"]);
    assert_eq!(first.says(), "first");
    assert_eq!(first.opens(), [place.folder("one")]);
    assert_eq!(place.start("low", "", &["two"]).says(), "elevated");
    // Windows also protects the window, should the mutex be open to all. Not
    // where user account control is switched off, as on GitHub's computers.
    if account_control() {
        assert_eq!(place.start("low message", "", &["two"]).says(), "elevated");
    }
    assert_eq!(place.start("", "", &["three"]).says(), "forwarded");
    assert_eq!(first.opens(), [place.folder("three")]);
}
