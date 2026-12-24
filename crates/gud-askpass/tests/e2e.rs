//! End-to-end: the real `gud-askpass` binary talks to a real socket
//! service (helpers over real sockets). The service stands
//! in for the app and answers every prompt with a canned credential.

use std::sync::{Arc, Mutex};

use gud_ipc::protocol::Response;
use gud_ipc::server::DomainHandler;
use serde_json::{json, Value};

struct AutoAnswer {
    received: Arc<Mutex<Vec<Value>>>,
}

impl DomainHandler for AutoAnswer {
    async fn handle(&self, domain: &str, request: Value) -> Response {
        if domain != gud_ipc::protocol::DOMAIN_ASK_PASS {
            return Response::err(format!("domain not allowed: {domain}"));
        }
        // Echo back a credential derived from the prompt kind so the test
        // can assert the full request shape arrived intact.
        let kind = request.get("f").and_then(|v| v.as_str()).unwrap_or("?").to_string();
        self.received.lock().unwrap().push(request);
        Response::ok(json!(format!("cred-{kind}")))
    }
}

async fn run_askpass(port: u16, prompt: &str) -> (String, i32) {
    let out = tokio::process::Command::new(env!("CARGO_BIN_EXE_gud-askpass"))
        .arg(prompt)
        .env("GUD_SOCKET_PORT", port.to_string())
        .env("GUD_ASKPASS_SESSION_ID", "test-sess")
        .env("GUD_COMMAND_ID", "cmd-1")
        .output()
        .await
        .expect("spawn gud-askpass");
    (String::from_utf8_lossy(&out.stdout).into_owned(), out.status.code().unwrap_or(-1))
}

#[tokio::test]
async fn username_prompt_roundtrip() {
    let received = Arc::new(Mutex::new(Vec::new()));
    let svc = gud_ipc::server::SocketService::start(AutoAnswer { received: received.clone() }).await.unwrap();

    let (stdout, code) = run_askpass(svc.port(), "Username for 'https://github.com':").await;
    assert_eq!(code, 0);
    assert_eq!(stdout, "cred-u");

    let reqs = received.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    let r = &reqs[0];
    assert_eq!(r["s"], "test-sess");
    assert_eq!(r["f"], "u");
    assert_eq!(r["u"], "https://github.com");
    assert_eq!(r["g"], "cmd-1");
}

#[tokio::test]
async fn password_prompt_roundtrip() {
    let received = Arc::new(Mutex::new(Vec::new()));
    let svc = gud_ipc::server::SocketService::start(AutoAnswer { received: received.clone() }).await.unwrap();

    let (stdout, code) = run_askpass(svc.port(), "Password for 'https://user@github.com':").await;
    assert_eq!(code, 0);
    assert_eq!(stdout, "cred-pw");
    assert_eq!(received.lock().unwrap()[0]["f"], "pw");
}

#[tokio::test]
async fn passphrase_prompt_uses_ssh_key_as_target() {
    let received = Arc::new(Mutex::new(Vec::new()));
    let svc = gud_ipc::server::SocketService::start(AutoAnswer { received: received.clone() }).await.unwrap();

    let out = tokio::process::Command::new(env!("CARGO_BIN_EXE_gud-askpass"))
        .arg("Enter passphrase for key '/home/u/.ssh/id_ed25519':")
        .env("GUD_SOCKET_PORT", svc.port().to_string())
        .env("GUD_ASKPASS_SESSION_ID", "test-sess")
        .env("GUD_ASKPASS_SSH_KEY", "/home/u/.ssh/id_ed25519")
        .output()
        .await
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "cred-p");

    let r = &received.lock().unwrap()[0];
    assert_eq!(r["f"], "p");
    assert_eq!(r["u"], "/home/u/.ssh/id_ed25519");
}

#[tokio::test]
async fn missing_socket_service_fails_cleanly() {
    // Port 1 is reserved/closed; the helper must error, not hang or panic.
    let out = tokio::process::Command::new(env!("CARGO_BIN_EXE_gud-askpass"))
        .arg("Username for 'https://x':")
        .env("GUD_SOCKET_PORT", "1")
        .env("GUD_ASKPASS_SESSION_ID", "test-sess")
        .output()
        .await
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("error: GitGud cannot be reached"));
}
