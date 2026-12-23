//! `gud-seqeditor` — the GIT_SEQUENCE_EDITOR helper (Phase 3).
//!
//! Git invokes this as `gud-seqeditor <todo-file>` for `git rebase -i`.
//! The binary asks the GitGud app over the helper socket service
//! (`seq_editor` domain); the app reads the todo, shows its editor UI,
//! writes the edited todo back and replies with the exit code git sees:
//! 0 = todo edited (the rebase continues), non-zero = abort the todo edit
//! (git stops the rebase cleanly, leaving the branch untouched).
//!
//! Env contract (set by the git executor):
//! `GUD_SOCKET_PORT` (optional — falls back to the port file),
//! `GUD_COMMAND_ID`, `GUD_DEBUG_SEQEDITOR`.
//!
//! The todo path arrives as argv[1]; the session id is helper-generated unless `GUD_SEQEDITOR_SESSION_ID` overrides it.

use gud_ipc::client::SocketClient;
use gud_ipc::protocol::{Response, SeqEditorRequest, DOMAIN_SEQ_EDITOR};

/// The executor's env contract lives in gud-git; mirror the names here so
/// the helper does not depend on the whole git crate (same pattern as
/// gud-askpass).
mod env_contract {
    pub const SOCKET_PORT: &str = "GUD_SOCKET_PORT";
    pub const SESSION_ID: &str = "GUD_SEQEDITOR_SESSION_ID";
    pub const COMMAND_ID: &str = "GUD_COMMAND_ID";
    pub const DEBUG: &str = "GUD_DEBUG_SEQEDITOR";
}

fn debug_log(debug: Option<&str>, msg: &str) {
    let Some(dest) = debug else { return };
    let line = format!("gud-seqeditor: {msg}\n");
    // Accepts `1|true|stderr|<filepath>`; a value that looks
    // like a path gets the log file, everything else goes to stderr.
    if dest.contains('\\') || dest.contains('/') || dest.ends_with(".log") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dest) {
            let _ = f.write_all(line.as_bytes());
        }
    } else {
        eprint!("{line}");
    }
}

/// Ask the app to edit the todo; returns the exit code for git.
async fn request_exit_code(port: u16, req: &SeqEditorRequest) -> Result<i32, String> {
    let mut client =
        SocketClient::connect(port, DOMAIN_SEQ_EDITOR).await.map_err(|e| format!("connect: {e}"))?;
    let resp_value = client
        .request(&serde_json::to_value(req).map_err(|e| e.to_string())?)
        .await
        .map_err(|e| format!("request: {e}"))?;
    let resp: Response = serde_json::from_value(resp_value).map_err(|e| format!("bad response: {e}"))?;
    if let Some(e) = resp.error {
        return Err(e);
    }
    // Fail safe: a response without an exit code must not let git proceed.
    resp.exit_code.ok_or_else(|| "app returned no exit code".to_string())
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(todo_path) = args.first().cloned() else {
        eprintln!("gud-seqeditor: usage: gud-seqeditor <todo-file>");
        std::process::exit(1);
    };
    let debug = std::env::var(env_contract::DEBUG)
        .ok()
        .filter(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"));
    let session_id = std::env::var(env_contract::SESSION_ID)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    debug_log(debug.as_deref(), &format!("todo={todo_path} session={session_id}"));

    let port = std::env::var(env_contract::SOCKET_PORT)
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .or_else(gud_ipc::portfile::read);
    let Some(port) = port else {
        eprintln!("gud-seqeditor: no socket service port (env or port file)");
        std::process::exit(1);
    };

    let req = SeqEditorRequest {
        file_path: todo_path.clone(),
        session_id,
        command_id: std::env::var(env_contract::COMMAND_ID).ok().filter(|v| !v.is_empty()),
    };
    let code = match request_exit_code(port, &req).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("gud-seqeditor: {e}");
            1
        }
    };
    debug_log(debug.as_deref(), &format!("exit={code}"));
    std::process::exit(code);
}
