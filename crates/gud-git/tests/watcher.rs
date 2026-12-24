//! Whoever watches an executor hears of every command, however it ends.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gud_git::{CommandWatcher, GitExecutor};
use tempfile::TempDir;
use tokio::sync::Notify;

#[derive(Debug, Default)]
struct Log {
    started: Mutex<Vec<String>>,
    exited: Mutex<Vec<String>>,
    ended: Mutex<Vec<(String, Option<i32>, String)>>,
}

impl CommandWatcher for Log {
    fn started(&self, command_id: &str) {
        self.started.lock().unwrap().push(command_id.into());
    }

    fn exited(&self, command_id: &str) {
        assert!(self.ended.lock().unwrap().is_empty(), "it ended before git exited");
        self.exited.lock().unwrap().push(command_id.into());
    }

    fn ended(&self, command_id: &str, code: Option<i32>, stderr: &str) {
        self.ended.lock().unwrap().push((command_id.into(), code, stderr.into()));
    }
}

impl Log {
    /// The only command since the last call: how it ended.
    fn take(&self) -> (Option<i32>, String) {
        let started = std::mem::take(&mut *self.started.lock().unwrap());
        let mut ended = std::mem::take(&mut *self.ended.lock().unwrap());
        let ids: Vec<_> = ended.iter().map(|(id, ..)| id.clone()).collect();
        assert_eq!((started.len(), &ids), (1, &started));
        let (_, code, stderr) = ended.remove(0);
        let exited = std::mem::take(&mut *self.exited.lock().unwrap());
        assert!(exited == started || (exited.is_empty() && code.is_none()), "{exited:?}");
        (code, stderr)
    }
}

#[tokio::test]
async fn a_watcher_hears_how_every_command_ended() {
    let tmp = TempDir::new().unwrap();
    let log = Arc::new(Log::default());
    let watched = |exec: GitExecutor| exec.with_watcher(log.clone());
    let exec = watched(GitExecutor::system());
    let wrong = ["rev-parse", "--no-such\u{1}thing", "--verify"];
    let refused = |(code, stderr): (Option<i32>, String)| {
        assert!(code.is_some_and(|code| code != 0) && stderr.contains("fatal:"), "{code:?} {stderr}");
    };

    exec.run(tmp.path(), &["--version"]).await.unwrap();
    assert_eq!(log.take(), (Some(0), String::new()));
    exec.run_ok(tmp.path(), &wrong).await.unwrap_err();
    refused(log.take());
    exec.run_lossy(tmp.path(), &wrong).await.unwrap();
    refused(log.take());
    exec.run_with_stdin(tmp.path(), &["hash-object", "--stdin"], b"x").await.unwrap();
    assert_eq!(log.take().0, Some(0));
    exec.run_bytes(tmp.path(), &wrong).await.unwrap();
    refused(log.take());
    let never = std::future::pending;
    exec.run_streaming(tmp.path(), &wrong, |_| {}, never()).await.unwrap();
    refused(log.take());
    let read = || std::future::ready(|_: &[u8]| {});
    exec.run_reading(tmp.path(), &wrong, b"", read(), never()).await.unwrap();
    refused(log.take());

    // Something git leaves behind, with git's output still in its hands.
    let left = ["-c", "alias.leave=!(sleep 3; echo late >&2) &", "leave"];
    let start = Instant::now();
    let leave = async { (exec.run(tmp.path(), &left).await.unwrap(), start.elapsed()) };
    let exit = async {
        while log.exited.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        start.elapsed()
    };
    let ((run, ended), exited) = tokio::join!(leave, exit);
    assert_eq!((run.stderr.trim(), log.take().1.trim()), ("late", "late"));
    assert!(
        ended - exited > Duration::from_secs(1),
        "git exited after {exited:?}, all ended after {ended:?}"
    );

    // Stopped while it runs. It ends by itself, should nobody stop it.
    let running = Notify::new();
    let long = ["-c", "alias.long=!echo running >&2; sleep 20", "long"];
    let stopped = exec.run_streaming(tmp.path(), &long, |_| running.notify_one(), running.notified());
    assert_eq!(stopped.await.unwrap(), None);
    assert_eq!(log.exited.lock().unwrap().len(), 1, "nobody heard that git is gone");
    assert_eq!(log.take().0, None);
    let long = ["-c", "alias.long=!echo running; sleep 20", "long"];
    let on_output = std::future::ready(|_: &[u8]| running.notify_one());
    let stopped = exec.run_reading(tmp.path(), &long, b"", on_output, running.notified());
    assert!(stopped.await.unwrap().is_none());
    assert_eq!(log.exited.lock().unwrap().len(), 1, "nobody heard that git is gone");
    assert_eq!(log.take().0, None);
    let missing = watched(GitExecutor::with_bin(tmp.path().join("no git")));
    missing.run(tmp.path(), &["--version"]).await.unwrap_err();
    assert_eq!(log.take(), (None, String::new()));
}
