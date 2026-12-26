//! Timing-tolerant integration tests. Generous upper
//! bounds, no lower-bound assertions tighter than the quiet period.

use std::fs;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gud_watch::{spawn, Places, DEFAULT_QUIET, LONGEST_WAIT};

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
    let watcher = spawn(Places::new(dir.clone()), Duration::from_millis(100), move |_| {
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
    let watcher = spawn(Places::new(dir.clone()), Duration::from_millis(100), move |_| {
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

/// What `git fetch` does when there is nothing new. Windows says of the folder
/// that it has changed, and GitGud read everything again once a minute.
#[test]
fn a_lock_that_comes_and_goes_changes_nothing_but_a_ref_does() {
    let dir = temp_dir("refs");
    let origin = dir.join(".git").join("refs").join("remotes").join("origin");
    fs::create_dir_all(&origin).unwrap();
    let (tx, rx) = mpsc::channel();
    let watcher = spawn(Places::new(dir.clone()), Duration::from_millis(100), move |_| {
        let _ = tx.send(());
    })
    .unwrap();
    let is_noticed = || rx.recv_timeout(Duration::from_secs(5)).is_ok();

    fs::write(origin.join("HEAD.lock"), b"").unwrap();
    fs::remove_file(origin.join("HEAD.lock")).unwrap();
    // Windows tells about the folder once somebody looks into it, as Git does.
    for folder in origin.ancestors().take(4) {
        assert!(fs::read_dir(folder).unwrap().all(|entry| entry.unwrap().metadata().is_ok()));
    }
    assert!(rx.recv_timeout(Duration::from_millis(600)).is_err(), "nothing has changed");

    // As Git writes a ref, moves it and deletes it.
    for commit in ["a", "b"] {
        fs::write(origin.join("main.lock"), commit).unwrap();
        fs::rename(origin.join("main.lock"), origin.join("main")).unwrap();
        assert!(is_noticed(), "a fetch in a terminal brought {commit}");
    }
    fs::remove_file(origin.join("main")).unwrap();
    assert!(is_noticed(), "the branch is gone");
    fs::create_dir(origin.join("topic")).unwrap();
    fs::write(origin.join("topic").join("deep"), "a").unwrap();
    assert!(is_noticed(), "a branch in a folder of its own");
    fs::remove_dir_all(origin.join("topic")).unwrap();
    assert!(is_noticed(), "and gone with its folder");

    watcher.stop();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_file_written_in_place_and_a_renamed_folder_in_git_are_noticed() {
    let dir = temp_dir("place");
    let git = dir.join(".git");
    fs::create_dir_all(git.join("refs").join("heads").join("old")).unwrap();
    fs::write(git.join("refs").join("heads").join("old").join("topic"), "a").unwrap();
    fs::write(git.join("HEAD"), "a").unwrap();
    let (tx, rx) = mpsc::channel();
    let watcher = spawn(Places::new(dir.clone()), Duration::from_millis(100), move |_| {
        let _ = tx.send(());
    })
    .unwrap();
    let is_noticed = || rx.recv_timeout(Duration::from_secs(5)).is_ok();

    fs::write(git.join("HEAD"), "b").unwrap();
    assert!(is_noticed(), "not everybody writes another file and renames it");
    fs::rename(git.join("refs").join("heads").join("old"), git.join("refs").join("heads").join("new"))
        .unwrap();
    assert!(is_noticed(), "a folder of branches has another name");

    watcher.stop();
    let _ = fs::remove_dir_all(&dir);
}

/// Writes a file every 20 ms for this long.
fn write_for(dir: &std::path::Path, time: Duration) {
    let start = Instant::now();
    let mut count = 0;
    while start.elapsed() < time {
        count += 1;
        fs::write(dir.join("busy.txt"), count.to_string()).unwrap();
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn what_goes_on_is_told_once_after_it_or_after_a_while() {
    let dir = temp_dir("busy");
    let (tx, rx) = mpsc::channel();
    let quiet = Duration::from_millis(300);
    let watcher = spawn(Places::new(dir.clone()), quiet, move |_| {
        let _ = tx.send(Instant::now());
    })
    .unwrap();

    write_for(&dir, LONGEST_WAIT / 2);
    let end = Instant::now();
    let told = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(told + Duration::from_millis(100) > end + quiet, "each change postpones it");
    assert!(rx.recv_timeout(quiet * 2).is_err(), "and it comes once");

    let start = Instant::now();
    write_for(&dir, LONGEST_WAIT * 4);
    let told: Vec<_> = rx.try_iter().map(|told| told - start).collect();
    // After 2 s, and then 4 s later. Not every 2 s: a refresh is work too.
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told[0] >= LONGEST_WAIT && told[0] < LONGEST_WAIT * 3 / 2, "{told:?}");
    rx.recv_timeout(Duration::from_secs(5)).expect("the last change is told too");

    // It was quiet, so the next build does not have to wait for longer.
    assert!(rx.recv_timeout(quiet * 2).is_err());
    write_for(&dir, LONGEST_WAIT * 3 / 2);
    assert_eq!(rx.try_iter().count(), 1);

    watcher.stop();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn who_stops_watching_hears_nothing_more() {
    let dir = temp_dir("drop");
    let (tx, rx) = mpsc::channel();
    let watcher = spawn(Places::new(dir.clone()), Duration::from_secs(1), move |_| {
        let _ = tx.send(());
    })
    .unwrap();
    fs::write(dir.join("a.txt"), "a").unwrap();
    std::thread::sleep(Duration::from_millis(300)); // it has heard of it by now
    drop(watcher);
    // The thread has ended with its callback, long before the second is over.
    assert_eq!(rx.recv_timeout(Duration::from_millis(500)), Err(mpsc::RecvTimeoutError::Disconnected));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn stop_joins_thread_promptly() {
    let dir = temp_dir("stop");
    let watcher = spawn(Places::new(dir.clone()), DEFAULT_QUIET, |_| {}).unwrap();
    let start = Instant::now();
    watcher.stop();
    assert!(start.elapsed() < Duration::from_secs(2), "stop() should join the debounce thread quickly");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn missing_path_is_an_error() {
    let missing = std::env::temp_dir().join("gud-watch-it-missing-xyz");
    let _ = fs::remove_dir_all(&missing);
    assert!(
        spawn(Places::new(missing), DEFAULT_QUIET, |_| {}).is_err(),
        "watching a non-existent path must fail"
    );
}
