//! Timing-tolerant integration tests. Generous upper
//! bounds, no lower-bound assertions tighter than the quiet period.

use std::fs;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gud_watch::{spawn, DEFAULT_QUIET};

fn temp_dir(tag: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("gud-watch-it-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn create_file_triggers_callback_and_watcher_stays_alive() {
    let dir = temp_dir("create");
    let (tx, rx) = mpsc::channel();
    let watcher = spawn(dir.clone(), Duration::from_millis(100), move || {
        let _ = tx.send(());
    })
    .expect("watch should start on an existing dir");

    fs::write(dir.join("hello.txt"), b"hi").unwrap();
    rx.recv_timeout(Duration::from_secs(5)).expect("callback should fire after a file create");

    // The debounce loop must keep working after the first burst.
    fs::write(dir.join("second.txt"), b"hi").unwrap();
    rx.recv_timeout(Duration::from_secs(5)).expect("callback should fire again after a later create");

    watcher.stop();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn git_bookkeeping_is_ignored_but_a_new_head_is_noticed() {
    let dir = temp_dir("gitignore");
    fs::create_dir_all(dir.join(".git").join("objects")).unwrap();
    let (tx, rx) = mpsc::channel();
    let watcher = spawn(dir.clone(), Duration::from_millis(100), move || {
        let _ = tx.send(());
    })
    .unwrap();

    fs::write(dir.join(".git").join("objects").join("ab"), b"x").unwrap();
    fs::write(dir.join(".git").join("index.lock"), b"x").unwrap();
    assert!(
        rx.recv_timeout(Duration::from_millis(400)).is_err(),
        "git's own bookkeeping must not trigger the callback"
    );

    fs::write(dir.join(".git").join("HEAD"), b"ref: refs/heads/main").unwrap();
    assert!(
        rx.recv_timeout(Duration::from_secs(5)).is_ok(),
        "a checkout made elsewhere must trigger the callback"
    );

    watcher.stop();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn stop_joins_thread_promptly() {
    let dir = temp_dir("stop");
    let watcher = spawn(dir.clone(), DEFAULT_QUIET, || {}).unwrap();
    let start = Instant::now();
    watcher.stop();
    assert!(start.elapsed() < Duration::from_secs(2), "stop() should join the debounce thread quickly");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn missing_path_is_an_error() {
    let missing = std::env::temp_dir().join("gud-watch-it-missing-xyz");
    let _ = fs::remove_dir_all(&missing);
    assert!(spawn(missing, DEFAULT_QUIET, || {}).is_err(), "watching a non-existent path must fail");
}
