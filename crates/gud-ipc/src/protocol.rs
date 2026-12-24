//! Wire protocol for the helper socket service.
//!
//! Contract: NUL-terminated JSON requests, `{r, e, c}`
//! responses, `ask_pass` prompt classification (`p`/`u`/`pw`), askpass
//! request keys `s` (session), `p` (ppid), `f` (kind), `u` (url/key),
//! `g` (git command id).
//!
//! Every frame including `ready` is NUL-terminated. Domains are an explicit
//! allowlist, and the ephemeral port is announced via port file as well as
//! env.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Helper domains: one per helper binary, plus the CLI.
pub const DOMAIN_ASK_PASS: &str = "ask_pass";
pub const DOMAIN_SEQ_EDITOR: &str = "seq_editor";
/// Commit-message editor bridge (Phase 3 part 2). Same
/// "edit this file and answer with an exit code" contract as the
/// sequence editor; [`SeqEditorRequest`] is shared (it means "edit the
/// file at this path" — naming debt kept to avoid churn).
pub const DOMAIN_EDITOR: &str = "editor";
pub const DOMAIN_CLI: &str = "cli";

/// Handshake reply.
pub const READY: &str = "ready";

/// AskPass prompt kind — serialized as short codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PromptKind {
    #[serde(rename = "p")]
    Passphrase,
    #[serde(rename = "u")]
    Username,
    #[serde(rename = "pw")]
    Password,
}

impl PromptKind {
    /// Short wire code (`p`/`u`/`pw`) — also the credential-store key
    /// prefix (gud-store::credentials).
    pub fn as_str(self) -> &'static str {
        match self {
            PromptKind::Passphrase => "p",
            PromptKind::Username => "u",
            PromptKind::Password => "pw",
        }
    }
}

/// AskPass request, with short keys on the wire.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AskPassRequest {
    /// Session id (`..._SIGN` variants for signing).
    #[serde(rename = "s")]
    pub session_id: String,
    /// Process id of the program that asks, such as git or ssh; 0 when it is
    /// not known. A program that asks the same twice was given a wrong answer.
    #[serde(rename = "p")]
    pub ppid: u32,
    /// Prompt classification.
    #[serde(rename = "f")]
    pub kind: PromptKind,
    /// URL or SSH key path (trailing ':' stripped by the helper).
    #[serde(rename = "u", skip_serializing_if = "Option::is_none")]
    pub url_or_key: Option<String>,
    /// GIT_EXECUTOR_COMMAND_ID equivalent (git command correlation).
    #[serde(rename = "g", skip_serializing_if = "Option::is_none")]
    pub command_id: Option<String>,
}

/// Sequence-editor request (rebase todo). `filePathToClose` is the file to
/// edit; `s`/`g` are for session + git-command correlation. The app reads the todo, shows its
/// editor UI, writes the edited file back, then replies with an exit
/// code: 0 = todo edited (git continues), non-zero = abort the todo edit
/// (git stops the rebase cleanly, leaving the branch untouched).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeqEditorRequest {
    /// Path to git's todo file (the app writes the edited version back).
    #[serde(rename = "filePathToClose")]
    pub file_path: String,
    /// Session id for UI correlation (helper-generated uuid).
    #[serde(rename = "s")]
    pub session_id: String,
    /// GIT_COMMAND_ID equivalent (git command correlation).
    #[serde(rename = "g", skip_serializing_if = "Option::is_none")]
    pub command_id: Option<String>,
}

/// Standard response envelope `{r: result, e: error, c: exitCode}`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Response {
    #[serde(rename = "r", skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(rename = "e", skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(rename = "c", skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
}

impl Response {
    pub fn ok(result: Value) -> Self {
        Self { result: Some(result), ..Default::default() }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self { error: Some(msg.into()), ..Default::default() }
    }

    pub fn exit(code: i32) -> Self {
        Self { exit_code: Some(code), ..Default::default() }
    }
}

/// Classify a git askpass prompt, by substring.
pub fn classify_prompt(args: &[String]) -> PromptKind {
    let joined = args.join(" ").to_lowercase();
    if joined.contains("passphrase") {
        PromptKind::Passphrase
    } else if joined.contains("username for") {
        PromptKind::Username
    } else if joined.contains("password for") {
        PromptKind::Password
    } else {
        // Unmatched → GPG proxy path, which also fetches a passphrase.
        PromptKind::Passphrase
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_prompt_shapes() {
        let passphrase = vec!["Enter passphrase for key '/home/u/.ssh/id_ed25519':".to_string()];
        assert_eq!(classify_prompt(&passphrase), PromptKind::Passphrase);
        let username = vec!["Username for 'https://github.com':".to_string()];
        assert_eq!(classify_prompt(&username), PromptKind::Username);
        let password = vec!["Password for 'https://user@github.com':".to_string()];
        assert_eq!(classify_prompt(&password), PromptKind::Password);
    }

    #[test]
    fn askpass_request_serializes_with_short_keys() {
        let req = AskPassRequest {
            session_id: "sess-1".into(),
            ppid: 4242,
            kind: PromptKind::Password,
            url_or_key: Some("https://github.com".into()),
            command_id: Some("cmd-9".into()),
        };
        let v = serde_json::to_value(&req).unwrap();
        assert_eq!(v["s"], "sess-1");
        assert_eq!(v["p"], 4242);
        assert_eq!(v["f"], "pw");
        assert_eq!(v["u"], "https://github.com");
        assert_eq!(v["g"], "cmd-9");
    }

    #[test]
    fn seqeditor_request_serializes_with_its_file_key() {
        let req = SeqEditorRequest {
            file_path: r"C:\tmp\repo\.git\rebase-merge\git-rebase-todo".into(),
            session_id: "sess-7".into(),
            command_id: Some("cmd-3".into()),
        };
        let v = serde_json::to_value(&req).unwrap();
        assert_eq!(v["filePathToClose"], r"C:\tmp\repo\.git\rebase-merge\git-rebase-todo");
        assert_eq!(v["s"], "sess-7");
        assert_eq!(v["g"], "cmd-3");
    }

    #[test]
    fn response_envelope_keys() {
        let v = serde_json::to_value(Response::ok(serde_json::json!({ "x": 1 }))).unwrap();
        assert_eq!(v["r"]["x"], 1);
        let v = serde_json::to_value(Response::err("boom")).unwrap();
        assert_eq!(v["e"], "boom");
        let v = serde_json::to_value(Response::exit(0)).unwrap();
        assert_eq!(v["c"], 0);
    }
}
