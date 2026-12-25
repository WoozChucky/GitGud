//! What the native program leaves behind, with several processes at the same
//! time: `instance-probe` stands for the programs.
#![cfg(windows)]

use std::io::{BufRead, BufReader, Lines, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use tempfile::TempDir;

struct Place(TempDir);

impl Place {
    fn new() -> Self {
        Self(TempDir::new().unwrap())
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    fn start(&self, mode: &str) -> Probe {
        let mut child = Command::new(env!("CARGO_BIN_EXE_instance-probe"))
            .env("GUD_CONFIG_DIR", self.0.path())
            .env("PROBE", mode)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        Probe { child, lines }
    }

    /// A run that goes on, and has a window.
    fn run(&self) -> Probe {
        let mut run = self.start("run");
        assert_eq!(run.says(), "runs");
        run.does("ready");
        run
    }

    /// How all runs that ended badly did, as the next start finds it.
    fn failures(&self) -> Vec<(String, String)> {
        assert_eq!(self.start("look").says(), "looked");
        self.noted()
    }

    fn noted(&self) -> Vec<(String, String)> {
        let Ok(file) = std::fs::read(self.file("native-run.json")) else { return Vec::new() };
        let runs: serde_json::Value = serde_json::from_slice(&file).unwrap();
        let text = |value: &serde_json::Value| value.as_str().unwrap().to_string();
        let failures = runs["failures"].as_array().unwrap();
        failures.iter().map(|failure| (text(&failure["stage"]), text(&failure["reason"]))).collect()
    }

    /// Whether a run has said that it is there.
    fn is_marked(&self) -> bool {
        is_filled(&self.file("native-alive.json"))
    }
}

fn is_filled(file: &Path) -> bool {
    file.metadata().is_ok_and(|file| file.len() > 0)
}

struct Probe {
    child: Child,
    lines: Lines<BufReader<ChildStdout>>,
}

impl Probe {
    fn says(&mut self) -> String {
        self.lines.next().expect("it says nothing").unwrap()
    }

    fn does(&mut self, what: &str) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{what}").unwrap();
        assert_eq!(self.says(), what);
    }

    fn ends(mut self) {
        writeln!(self.child.stdin.as_mut().unwrap(), "end").unwrap();
        assert!(self.child.wait().unwrap().success());
    }

    fn crashes(mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        sleep(Duration::from_millis(5));
    }
}

fn crash(stage: &str) -> (String, String) {
    (stage.into(), "it ended unexpectedly".into())
}

/// A run that lost the graphics card starts its successor itself, and is gone
/// only after that; or never, if it hangs.
#[test]
fn a_crash_counts_when_the_next_run_begins_before_the_old_one_is_gone() {
    for after in [0, 50, 200, 400, 1500] {
        let place = Place::new();
        let mut old = place.run();
        old.does("the graphics card is gone");
        let mut new = place.start("run");
        sleep(Duration::from_millis(after));
        old.crashes();
        assert_eq!(new.says(), "runs");
        let first = ("ready".to_string(), "the graphics card is gone".to_string());
        until("the old one is not counted", || place.noted().len() == 1);
        assert_eq!(place.noted(), std::slice::from_ref(&first), "gone after {after} ms");

        new.does("ready");
        new.crashes();
        assert_eq!(place.failures(), [first, crash("ready")], "gone after {after} ms");
    }
}

#[test]
fn a_run_beside_another_one_that_goes_on_ends_without_a_trace() {
    let place = Place::new();
    let old = place.run();
    let new = place.run();
    new.ends();
    assert!(place.is_marked());
    old.ends();
    assert_eq!((place.failures(), place.is_marked()), (vec![], false));
}

/// Two native programs and two web ones look at the same crash. It counts once,
/// and none of them takes away what says that another one runs.
#[test]
fn starts_at_the_same_moment_leave_each_other_alone() {
    for round in 0..25 {
        let place = Place::new();
        place.run().crashes();
        let mut starts = ["run", "look", "run", "look"].map(|mode| place.start(mode));
        assert_eq!(starts.each_mut().map(Probe::says), ["runs", "looked", "runs", "looked"]);
        assert_eq!(place.failures(), [crash("ready")], "round {round}");

        let [one, _, two, _] = starts;
        let (one, two) = if round % 2 == 0 { (one, two) } else { (two, one) };
        one.ends();
        until("the other one runs without a mark", || place.is_marked());
        two.crashes();
        assert_eq!(place.failures(), [crash("ready"), crash("starting")], "round {round}");
    }
}
