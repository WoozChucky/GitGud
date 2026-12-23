//! End-to-end: the real `gud-seqeditor` binary talks to a real socket
//! service (helpers over real sockets). The stand-in handler
//! mirrors the app contract: write the edited todo back, reply with the
//! exit code git should see.

use std::sync::{Arc, Mutex};

use gud_ipc::protocol::Response;
use gud_ipc::server::DomainHandler;
use serde_json::Value;
use tempfile::TempDir;

struct TodoEditor {
    /// Content the "app" writes back into the todo file.
    edited: String,
    /// Exit code to reply with (0 = continue, non-zero = abort edit).
    exit_code: i32,
    /// Whether the "app" writes the file at all (false = cancel path).
    write: bool,
    /// Reply with an error instead of an exit code (app-side failure).
    error: bool,
    received: Arc<Mutex<Vec<Value>>>,
}

impl DomainHandler for TodoEditor {
    async fn handle(&self, domain: &str, request: Value) -> Response {
        if domain != gud_ipc::protocol::DOMAIN_SEQ_EDITOR {
            return Response::err(format!("domain not allowed: {domain}"));
        }
        self.received.lock().unwrap().push(request.clone());
        if self.error {
            return Response::err("app-side failure");
        }
        if self.write {
            if let Some(p) = request.get("filePathToClose").and_then(|v| v.as_str()) {
                std::fs::write(p, &self.edited).expect("write todo");
            }
        }
        Response::exit(self.exit_code)
    }
}

async fn run_seqeditor(port: u16, todo_path: &str) -> (String, i32) {
    let out = tokio::process::Command::new(env!("CARGO_BIN_EXE_gud-seqeditor"))
        .arg(todo_path)
        .env("GUD_SOCKET_PORT", port.to_string())
        .env("GUD_SEQEDITOR_SESSION_ID", "test-sess")
        .env("GUD_COMMAND_ID", "cmd-1")
        .output()
        .await
        .expect("spawn gud-seqeditor");
    (String::from_utf8_lossy(&out.stderr).into_owned(), out.status.code().unwrap_or(-1))
}

#[tokio::test]
async fn todo_edit_roundtrip() {
    let tmp = TempDir::new().unwrap();
    let todo = tmp.path().join("git-rebase-todo");
    std::fs::write(&todo, "pick 1111111 one\npick 2222222 two\n").unwrap();

    let received = Arc::new(Mutex::new(Vec::new()));
    let svc = gud_ipc::server::SocketService::start(TodoEditor {
        edited: "squash 2222222 two\n".into(),
        exit_code: 0,
        write: true,
        error: false,
        received: received.clone(),
    })
    .await
    .unwrap();

    let (_stderr, code) = run_seqeditor(svc.port(), todo.to_str().unwrap()).await;
    assert_eq!(code, 0);
    assert_eq!(std::fs::read_to_string(&todo).unwrap(), "squash 2222222 two\n");

    let reqs = received.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    let r = &reqs[0];
    assert_eq!(r["filePathToClose"], todo.to_str().unwrap());
    assert_eq!(r["s"], "test-sess");
    assert_eq!(r["g"], "cmd-1");
}

#[tokio::test]
async fn cancel_leaves_todo_untouched_and_exits_nonzero() {
    let tmp = TempDir::new().unwrap();
    let todo = tmp.path().join("git-rebase-todo");
    let original = "pick 1111111 one\n";
    std::fs::write(&todo, original).unwrap();

    let received = Arc::new(Mutex::new(Vec::new()));
    let svc = gud_ipc::server::SocketService::start(TodoEditor {
        edited: String::new(),
        exit_code: 1,
        write: false, // cancel path: the app never writes the file
        error: false,
        received: received.clone(),
    })
    .await
    .unwrap();

    let (_stderr, code) = run_seqeditor(svc.port(), todo.to_str().unwrap()).await;
    assert_eq!(code, 1);
    assert_eq!(std::fs::read_to_string(&todo).unwrap(), original);
    assert_eq!(received.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn app_error_response_exits_nonzero() {
    let tmp = TempDir::new().unwrap();
    let todo = tmp.path().join("git-rebase-todo");
    std::fs::write(&todo, "pick 1111111 one\n").unwrap();

    let received = Arc::new(Mutex::new(Vec::new()));
    let svc = gud_ipc::server::SocketService::start(TodoEditor {
        edited: String::new(),
        exit_code: 0,
        write: true,
        error: true,
        received: received.clone(),
    })
    .await
    .unwrap();

    let (stderr, code) = run_seqeditor(svc.port(), todo.to_str().unwrap()).await;
    assert_eq!(code, 1);
    assert!(stderr.contains("app-side failure"), "{stderr}");
}

#[tokio::test]
async fn missing_socket_service_fails_cleanly() {
    // Port 1 is reserved/closed; the helper must error, not hang or panic.
    let tmp = TempDir::new().unwrap();
    let todo = tmp.path().join("git-rebase-todo");
    std::fs::write(&todo, "pick 1111111 one\n").unwrap();
    let (stderr, code) = run_seqeditor(1, todo.to_str().unwrap()).await;
    assert_ne!(code, 0);
    assert!(stderr.contains("gud-seqeditor"), "{stderr}");
}
