//! End-to-end: the real `gud-editor` binary talks to a real socket
//! service (helpers over real sockets). The stand-in handler
//! mirrors the app contract: write the edited message back, reply with the
//! exit code git should see.
//!
//! The last two tests run the *full* part 2 chain against real git:
//! executor env → git → sh → helper → socket → handler writes the message
//! → git commits with it.

use std::sync::{Arc, Mutex};

use gud_ipc::protocol::Response;
use gud_ipc::server::DomainHandler;
use serde_json::Value;
use tempfile::TempDir;

struct MessageEditor {
    /// Content the "app" writes back into the message file.
    edited: String,
    /// Exit code to reply with (0 = edited, non-zero = editor failed).
    exit_code: i32,
    /// Whether the "app" writes the file at all (false = cancel path).
    write: bool,
    /// Reply with an error instead of an exit code (app-side failure).
    error: bool,
    received: Arc<Mutex<Vec<Value>>>,
}

impl DomainHandler for MessageEditor {
    async fn handle(&self, domain: &str, request: Value) -> Response {
        if domain != gud_ipc::protocol::DOMAIN_EDITOR {
            return Response::err(format!("domain not allowed: {domain}"));
        }
        self.received.lock().unwrap().push(request.clone());
        if self.error {
            return Response::err("app-side failure");
        }
        if self.write {
            if let Some(p) = request.get("filePathToClose").and_then(|v| v.as_str()) {
                std::fs::write(p, &self.edited).expect("write message");
            }
        }
        Response::exit(self.exit_code)
    }
}

async fn run_editor(port: u16, msg_path: &str) -> (String, i32) {
    let out = tokio::process::Command::new(env!("CARGO_BIN_EXE_gud-editor"))
        .arg(msg_path)
        .env("GUD_SOCKET_PORT", port.to_string())
        .env("GUD_EDITOR_SESSION_ID", "test-sess")
        .env("GUD_COMMAND_ID", "cmd-1")
        .output()
        .await
        .expect("spawn gud-editor");
    (String::from_utf8_lossy(&out.stderr).into_owned(), out.status.code().unwrap_or(-1))
}

fn msg_file(tmp: &TempDir) -> std::path::PathBuf {
    let p = tmp.path().join("COMMIT_EDITMSG");
    std::fs::write(&p, "original message\n").unwrap();
    p
}

#[tokio::test]
async fn message_edit_roundtrip() {
    let tmp = TempDir::new().unwrap();
    let msg = msg_file(&tmp);

    let received = Arc::new(Mutex::new(Vec::new()));
    let svc = gud_ipc::server::SocketService::start(MessageEditor {
        edited: "reworked message\n\nwith a body".into(),
        exit_code: 0,
        write: true,
        error: false,
        received: received.clone(),
    })
    .await
    .unwrap();

    let (_stderr, code) = run_editor(svc.port(), msg.to_str().unwrap()).await;
    assert_eq!(code, 0);
    assert_eq!(std::fs::read_to_string(&msg).unwrap(), "reworked message\n\nwith a body");

    let reqs = received.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    let r = &reqs[0];
    assert_eq!(r["filePathToClose"], msg.to_str().unwrap());
    assert_eq!(r["s"], "test-sess");
    assert_eq!(r["g"], "cmd-1");
}

#[tokio::test]
async fn cancel_leaves_message_untouched_and_exits_nonzero() {
    let tmp = TempDir::new().unwrap();
    let msg = msg_file(&tmp);

    let received = Arc::new(Mutex::new(Vec::new()));
    let svc = gud_ipc::server::SocketService::start(MessageEditor {
        edited: String::new(),
        exit_code: 1,
        write: false, // cancel path: the app never writes the file
        error: false,
        received: received.clone(),
    })
    .await
    .unwrap();

    let (_stderr, code) = run_editor(svc.port(), msg.to_str().unwrap()).await;
    assert_eq!(code, 1);
    assert_eq!(std::fs::read_to_string(&msg).unwrap(), "original message\n");
    assert_eq!(received.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn app_error_response_exits_nonzero() {
    let tmp = TempDir::new().unwrap();
    let msg = msg_file(&tmp);

    let received = Arc::new(Mutex::new(Vec::new()));
    let svc = gud_ipc::server::SocketService::start(MessageEditor {
        edited: String::new(),
        exit_code: 0,
        write: true,
        error: true,
        received: received.clone(),
    })
    .await
    .unwrap();

    let (stderr, code) = run_editor(svc.port(), msg.to_str().unwrap()).await;
    assert_eq!(code, 1);
    assert!(stderr.contains("app-side failure"), "{stderr}");
}

#[tokio::test]
async fn missing_socket_service_fails_cleanly() {
    // Port 1 is reserved/closed; the helper must error, not hang or panic.
    let tmp = TempDir::new().unwrap();
    let msg = msg_file(&tmp);
    let (stderr, code) = run_editor(1, msg.to_str().unwrap()).await;
    assert_ne!(code, 0);
    assert!(stderr.contains("gud-editor"), "{stderr}");
}

// ---- full chain: git → executor env → sh → helper → socket → git ----

/// Raw git for fixture setup + assertions (returns stdout).
async fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out =
        tokio::process::Command::new("git").args(args).current_dir(dir).output().await.expect("spawn git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Conflict fixture (same shape as the gud-git rebase tests): main and
/// feature both change a.txt from the same base, so replaying f2 stops
/// the rebase mid-way.
async fn conflicting() -> (TempDir, std::path::PathBuf) {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().to_path_buf();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    git(&repo, &["config", "user.name", "Test Author"]).await;
    git(&repo, &["config", "user.email", "author@test.invalid"]).await;
    git(&repo, &["config", "commit.gpgsign", "false"]).await;

    std::fs::write(repo.join("a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;
    git(&repo, &["checkout", "-q", "-b", "feature"]).await;
    std::fs::write(repo.join("b.txt"), "b").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "f1"]).await;
    std::fs::write(repo.join("a.txt"), "feature-side").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "f2"]).await;
    git(&repo, &["checkout", "-q", "main"]).await;
    std::fs::write(repo.join("a.txt"), "main-side").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "m1"]).await;
    git(&repo, &["checkout", "-q", "feature"]).await;
    (tmp, repo)
}

/// Executor with the real helper wired as GIT_EDITOR; the todo editor is
/// pinned to `true` (accept the todo as-is — part 1 covers todo editing;
/// this test is about the message-editor chain).
fn chained_exec(port: u16) -> gud_git::GitExecutor {
    gud_git::GitExecutor::system()
        .with_editor(gud_git::EditorConfig {
            bin: std::path::PathBuf::from(env!("CARGO_BIN_EXE_gud-editor")),
            socket_port: Some(port),
        })
        .with_env("GIT_SEQUENCE_EDITOR", "true")
}

/// The full part 2 chain against real git: the rebase stops on a conflict,
/// `rebase --continue` launches the real `gud-editor` helper (executor
/// quotes GIT_EDITOR for sh, part 1 lesson), the helper reaches the socket
/// service, the handler writes the edited message — and git commits with
/// it. This proves the env contract, sh quoting, argv[1] hand-off, port
/// inheritance and the file-write-then-answer contract end to end.
#[tokio::test]
async fn full_chain_continue_message_edit_lands_in_history() {
    let (_tmp, repo) = conflicting().await;

    let received = Arc::new(Mutex::new(Vec::new()));
    let svc = gud_ipc::server::SocketService::start(MessageEditor {
        edited: "f2 reworked (edited in app)".into(),
        exit_code: 0,
        write: true,
        error: false,
        received: received.clone(),
    })
    .await
    .unwrap();

    let exec = chained_exec(svc.port());
    let run = gud_git::rebase_start(&exec, &repo, "main").await.unwrap();
    assert_ne!(run.code, Some(0), "conflict must stop the rebase");

    // Resolve, stage, continue — git invokes the helper for the message.
    std::fs::write(repo.join("a.txt"), "resolved").unwrap();
    git(&repo, &["add", "-A"]).await;
    let run = gud_git::rebase_continue(&exec, &repo).await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);

    let log = git(&repo, &["log", "--pretty=format:%s"]).await;
    assert!(log.contains("f2 reworked (edited in app)"), "edited message must land: {log}");
    assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "resolved");

    let reqs = received.lock().unwrap();
    assert_eq!(reqs.len(), 1, "exactly one editor request: {reqs:?}");
    let path = reqs[0]["filePathToClose"].as_str().unwrap_or_default();
    assert!(path.contains("COMMIT_EDITMSG"), "message file path: {path}");
    assert!(!reqs[0]["s"].as_str().unwrap_or("").is_empty(), "session id");
    assert!(!reqs[0]["g"].as_str().unwrap_or("").is_empty(), "command id from executor");
}

/// Cancel (or timeout) answers non-zero: git fails the continue
/// ("could not commit staged changes") but keeps the rebase state — the
/// user can retry (answer the modal again) or abort.
#[tokio::test]
async fn full_chain_cancelled_editor_fails_continue_but_keeps_rebase() {
    let (_tmp, repo) = conflicting().await;

    let received = Arc::new(Mutex::new(Vec::new()));
    let svc = gud_ipc::server::SocketService::start(MessageEditor {
        edited: String::new(),
        exit_code: 1,
        write: false, // cancel path
        error: false,
        received: received.clone(),
    })
    .await
    .unwrap();

    let exec = chained_exec(svc.port());
    let run = gud_git::rebase_start(&exec, &repo, "main").await.unwrap();
    assert_ne!(run.code, Some(0), "conflict must stop the rebase");
    std::fs::write(repo.join("a.txt"), "resolved").unwrap();
    git(&repo, &["add", "-A"]).await;

    let run = gud_git::rebase_continue(&exec, &repo).await.unwrap();
    assert_ne!(run.code, Some(0), "cancelled editor must fail the continue");
    let st = gud_git::rebase_status(&exec, &repo).await.unwrap();
    assert!(st.in_progress, "rebase state must survive a cancelled editor");
    assert_eq!(received.lock().unwrap().len(), 1);
}
