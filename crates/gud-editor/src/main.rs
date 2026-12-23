//! `gud-editor` — the commit-message GIT_EDITOR helper (Phase 3 part 2).
//!
//! Git invokes this as `gud-editor <message-file>` whenever it needs a
//! commit-message editor (`git rebase --continue` after a conflict stop,
//! reword/squash todo stops, plain `git commit` without `-m`, merge
//! messages). The binary asks the GitGud app over the helper socket
//! service (`editor` domain); the app reads the message, shows its
//! message modal, writes the edited message back and replies with the
//! exit code git sees: 0 = message edited (git commits with it),
//! non-zero = editor failed (git fails the operation cleanly — rebase
//! state / index preserved).
//!
//! Env contract (set by the git executor):
//! `GUD_SOCKET_PORT` (optional — falls back to the port file),
//! `GUD_COMMAND_ID`, `GUD_DEBUG_EDITOR`.
//!
//! The wire contract is identical to `gud-seqeditor` (same request shape:
//! "edit the file at this path"); the message path arrives as argv[1]
//! (verified by the part 1 probe: git passes `.git/COMMIT_EDITMSG` as the
//! single argument).
//!
//! The editor is GitGud's own UI: this helper only signals the app and waits
//! for its answer.

use gud_ipc::client::SocketClient;
use gud_ipc::protocol::{Response, SeqEditorRequest, DOMAIN_EDITOR};

/// The executor's env contract lives in gud-git; mirror the names here so
/// the helper does not depend on the whole git crate (same pattern as
/// gud-askpass / gud-seqeditor).
mod env_contract {
    pub const SOCKET_PORT: &str = "GUD_SOCKET_PORT";
    pub const SESSION_ID: &str = "GUD_EDITOR_SESSION_ID";
    pub const COMMAND_ID: &str = "GUD_COMMAND_ID";
    pub const DEBUG: &str = "GUD_DEBUG_EDITOR";
}

fn debug_log(debug: Option<&str>, msg: &str) {
    let Some(dest) = debug else { return };
    let line = format!("gud-editor: {msg}\n");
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

/// Ask the app to edit the message; returns the exit code for git.
async fn request_exit_code(port: u16, req: &SeqEditorRequest) -> Result<i32, String> {
    let mut client = SocketClient::connect(port, DOMAIN_EDITOR).await.map_err(|e| format!("connect: {e}"))?;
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
    let Some(msg_path) = args.first().cloned() else {
        eprintln!("gud-editor: usage: gud-editor <message-file>");
        std::process::exit(1);
    };
    let debug = std::env::var(env_contract::DEBUG)
        .ok()
        .filter(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"));
    let session_id = std::env::var(env_contract::SESSION_ID)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    debug_log(debug.as_deref(), &format!("message={msg_path} session={session_id}"));

    let port = std::env::var(env_contract::SOCKET_PORT)
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .or_else(gud_ipc::portfile::read);
    let Some(port) = port else {
        eprintln!("gud-editor: no socket service port (env or port file)");
        std::process::exit(1);
    };

    let req = SeqEditorRequest {
        file_path: msg_path.clone(),
        session_id,
        command_id: std::env::var(env_contract::COMMAND_ID).ok().filter(|v| !v.is_empty()),
    };
    let code = match request_exit_code(port, &req).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("gud-editor: {e}");
            1
        }
    };
    debug_log(debug.as_deref(), &format!("exit={code}"));
    std::process::exit(code);
}
