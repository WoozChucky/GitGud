//! Whoever watches an executor hears of every command, however it ends.

use std::sync::{Arc, Mutex};

use gud_git::{CommandWatcher, GitExecutor};
use tempfile::TempDir;

#[derive(Debug, Default)]
struct Log(Mutex<Vec<String>>, Mutex<Vec<(String, Option<i32>, String)>>);

impl CommandWatcher for Log {
    fn started(&self, command_id: &str) {
        self.0.lock().unwrap().push(command_id.into());
    }

    fn ended(&self, command_id: &str, code: Option<i32>, stderr: &str) {
        self.1.lock().unwrap().push((command_id.into(), code, stderr.into()));
    }
}

impl Log {
    /// The only command since the last call: how it ended.
    fn take(&self) -> (Option<i32>, String) {
        let (started, mut ended) =
            (std::mem::take(&mut *self.0.lock().unwrap()), std::mem::take(&mut *self.1.lock().unwrap()));
        let ids: Vec<_> = ended.iter().map(|(id, ..)| id.clone()).collect();
        assert_eq!((started.len(), &ids), (1, &started));
        let (_, code, stderr) = ended.remove(0);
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

    let stopped = exec.run_streaming(tmp.path(), &["hash-object", "--stdin"], |_| {}, async {}).await;
    assert!(stopped.is_ok());
    log.take(); // stopped, or done before that
    let missing = watched(GitExecutor::with_bin(tmp.path().join("no git")));
    missing.run(tmp.path(), &["--version"]).await.unwrap_err();
    assert_eq!(log.take(), (None, String::new()));
}
