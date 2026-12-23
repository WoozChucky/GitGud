//! `gud-askpass` — the GIT_ASKPASS helper binary (Phase 2).
//!
//! Git invokes this as `gud-askpass <prompt>` whenever it needs a
//! credential. The binary classifies the prompt, asks the GitGud app over the helper socket service
//! (`ask_pass` domain) and prints the answer for git.
//!
//! Prompts that match none of the known shapes take the GPG proxy path: fetch a passphrase from the app (sign session), then run
//! `gpg --batch --no-tty --passphrase-fd=0 --pinentry-mode=loopback`
//! with the original args, feeding the passphrase on gpg's stdin.
//!
//! Env contract (set by the git executor):
//! `GUD_SOCKET_PORT`, `GUD_ASKPASS_SESSION_ID`, `GUD_ASKPASS_SESSION_ID_SIGN`,
//! `GUD_ASKPASS_SSH_KEY`, `GUD_ASKPASS_SSH_KEY_SIGN`, `GUD_COMMAND_ID`,
//! `GUD_GPG_PROGRAM` (default `gpg`), `GUD_DEBUG_ASKPASS`.
//!
//! Known limits: `p` (ppid) is sent as 0 —
//! Windows PPID resolution needs native APIs and the app currently
//! correlates prompts by session id, not ppid. The GPG proxy inherits
//! stdout/stderr but does not forward the caller's stdin (git never
//! writes to askpass stdin in practice).

use std::process::Stdio;

use gud_ipc::client::SocketClient;
use gud_ipc::protocol::{AskPassRequest, PromptKind, DOMAIN_ASK_PASS};
use tokio::io::AsyncWriteExt;

/// What to do with this prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    /// Ask the app directly for `kind`.
    Direct { kind: PromptKind, session_id: String, url_or_key: Option<String> },
    /// Unmatched prompt → GPG loopback proxy.
    GpgProxy,
}

/// Env contract values, read once at startup.
#[derive(Debug, Clone, Default)]
struct Env {
    socket_port: Option<u16>,
    session_id: String,
    session_id_sign: Option<String>,
    ssh_key: Option<String>,
    ssh_key_sign: Option<String>,
    command_id: Option<String>,
    gpg_program: String,
    debug: Option<String>,
}

impl Env {
    fn from_process() -> Self {
        let get = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Self {
            socket_port: get(gud_git_env::SOCKET_PORT).and_then(|v| v.parse().ok()),
            session_id: get(gud_git_env::SESSION_ID).unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            session_id_sign: get(gud_git_env::SESSION_ID_SIGN),
            ssh_key: get(gud_git_env::SSH_KEY),
            ssh_key_sign: get(gud_git_env::SSH_KEY_SIGN),
            command_id: get(gud_git_env::COMMAND_ID),
            gpg_program: get(gud_git_env::GPG_PROGRAM).unwrap_or_else(|| "gpg".to_string()),
            debug: get(gud_git_env::DEBUG_ASKPASS),
        }
    }
}

/// The executor's env contract lives in gud-git; mirror the names here so
/// the helper does not depend on the whole git crate.
mod gud_git_env {
    pub const SOCKET_PORT: &str = "GUD_SOCKET_PORT";
    pub const SESSION_ID: &str = "GUD_ASKPASS_SESSION_ID";
    pub const SESSION_ID_SIGN: &str = "GUD_ASKPASS_SESSION_ID_SIGN";
    pub const SSH_KEY: &str = "GUD_ASKPASS_SSH_KEY";
    pub const SSH_KEY_SIGN: &str = "GUD_ASKPASS_SSH_KEY_SIGN";
    pub const COMMAND_ID: &str = "GUD_COMMAND_ID";
    pub const GPG_PROGRAM: &str = "GUD_GPG_PROGRAM";
    pub const DEBUG_ASKPASS: &str = "GUD_DEBUG_ASKPASS";
}

/// Extract the URL-or-key from a git prompt. Prompts quote their target:
/// `Username for 'https://github.com':` → `https://github.com`.
fn extract_target(prompt: &str) -> Option<String> {
    // Single-quoted span first.
    if let Some(start) = prompt.find('\'') {
        if let Some(rel) = prompt[start + 1..].find('\'') {
            let span = &prompt[start + 1..start + 1 + rel];
            if !span.is_empty() {
                return Some(span.to_string());
            }
        }
    }
    // Then a bare scheme token: `https://host[:port]/path`, without
    // the prompt's trailing ':'.
    if let Some(pos) = prompt.find("://") {
        // Walk back to the scheme start (scheme chars: alnum + - .).
        let bytes = prompt.as_bytes();
        let mut s = pos;
        while s > 0 {
            let c = bytes[s - 1] as char;
            if c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.' {
                s -= 1;
            } else {
                break;
            }
        }
        let token = &prompt[s..];
        let end = token.find(char::is_whitespace).unwrap_or(token.len());
        let token = token[..end].trim_end_matches(':');
        if !token.is_empty() {
            return Some(token.to_string());
        }
    }
    None
}

/// Classify a prompt. SSH-key-sign prompts are the
/// passphrase shape with `GUD_ASKPASS_SSH_KEY_SIGN` set → sign session.
fn classify(prompt: &str, env: &Env) -> Mode {
    let lower = prompt.to_lowercase();
    if lower.contains("passphrase") {
        let signing = env.ssh_key_sign.is_some();
        let session_id = if signing {
            env.session_id_sign.clone().unwrap_or_else(|| env.session_id.clone())
        } else {
            env.session_id.clone()
        };
        let url_or_key = if signing {
            env.ssh_key_sign.clone()
        } else {
            env.ssh_key.clone().or_else(|| extract_target(prompt))
        };
        Mode::Direct { kind: PromptKind::Passphrase, session_id, url_or_key }
    } else if lower.contains("username for") {
        Mode::Direct {
            kind: PromptKind::Username,
            session_id: env.session_id.clone(),
            url_or_key: extract_target(prompt),
        }
    } else if lower.contains("password for") {
        Mode::Direct {
            kind: PromptKind::Password,
            session_id: env.session_id.clone(),
            url_or_key: extract_target(prompt),
        }
    } else {
        Mode::GpgProxy
    }
}

/// Ask the app for one credential. Returns the value to print for git.
async fn request_credential(
    env: &Env,
    session_id: &str,
    kind: PromptKind,
    url_or_key: Option<String>,
) -> Result<String, String> {
    let port = match env.socket_port {
        Some(p) => p,
        None => gud_ipc::portfile::read().ok_or("no socket service port (env or port file)")?,
    };
    let mut client =
        SocketClient::connect(port, DOMAIN_ASK_PASS).await.map_err(|e| format!("connect: {e}"))?;
    let req = AskPassRequest {
        session_id: session_id.to_string(),
        ppid: 0, // see module docs
        kind,
        url_or_key,
        command_id: env.command_id.clone(),
    };
    let resp_value = client
        .request(&serde_json::to_value(&req).map_err(|e| e.to_string())?)
        .await
        .map_err(|e| format!("request: {e}"))?;
    let resp: gud_ipc::protocol::Response =
        serde_json::from_value(resp_value).map_err(|e| format!("bad response: {e}"))?;
    if let Some(e) = resp.error {
        return Err(e);
    }
    match resp.result {
        Some(serde_json::Value::String(s)) => Ok(s),
        Some(other) => Ok(other.to_string()),
        None => Err("app returned no value".to_string()),
    }
}

/// GPG loopback proxy: passphrase from the app (sign
/// session), then `gpg --batch --no-tty --passphrase-fd=0
/// --pinentry-mode=loopback <original args>` with the passphrase on
/// gpg's stdin.
async fn gpg_proxy(env: &Env, args: &[String]) -> Result<i32, String> {
    let session = env.session_id_sign.clone().unwrap_or_else(|| env.session_id.clone());
    let passphrase = request_credential(env, &session, PromptKind::Passphrase, None).await?;

    let mut cmd = tokio::process::Command::new(&env.gpg_program);
    cmd.args(["--batch", "--no-tty", "--passphrase-fd=0", "--pinentry-mode=loopback"]);
    cmd.args(args); // original args, prompt included
    cmd.stdin(Stdio::piped()).stdout(Stdio::inherit()).stderr(Stdio::inherit());
    let mut child = cmd.spawn().map_err(|e| format!("spawn {}: {e}", env.gpg_program))?;
    {
        let mut stdin = child.stdin.take().expect("piped stdin");
        stdin
            .write_all(format!("{passphrase}\n").as_bytes())
            .await
            .map_err(|e| format!("write passphrase: {e}"))?;
        // Keep the write side open until gpg exits (proxy semantics).
        child.stdin = Some(stdin);
    }
    let status = child.wait().await.map_err(|e| format!("wait gpg: {e}"))?;
    Ok(status.code().unwrap_or(1))
}

fn debug_log(env: &Env, msg: &str) {
    let Some(dest) = &env.debug else { return };
    if dest == "0" || dest.eq_ignore_ascii_case("false") {
        return;
    }
    let line = format!("gud-askpass: {msg}\n");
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

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let prompt = args.first().cloned().unwrap_or_default();
    let env = Env::from_process();
    debug_log(&env, &format!("prompt={prompt:?} session={}", env.session_id));

    let code = match classify(&prompt, &env) {
        Mode::Direct { kind, session_id, url_or_key } => {
            match request_credential(&env, &session_id, kind, url_or_key).await {
                Ok(value) => {
                    // Git consumes askpass stdout as the credential.
                    use std::io::Write;
                    let mut out = std::io::stdout();
                    let _ = out.write_all(value.as_bytes());
                    let _ = out.flush();
                    0
                }
                Err(e) => {
                    eprintln!("gud-askpass: {e}");
                    1
                }
            }
        }
        Mode::GpgProxy => match gpg_proxy(&env, &args).await {
            Ok(code) => code,
            Err(e) => {
                eprintln!("gud-askpass: {e}");
                1
            }
        },
    };
    debug_log(&env, &format!("exit={code}"));
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_with(session: &str) -> Env {
        Env {
            session_id: session.to_string(),
            session_id_sign: Some(format!("{session}-sign")),
            ssh_key: None,
            ssh_key_sign: None,
            ..Default::default()
        }
    }

    #[test]
    fn extracts_quoted_targets() {
        assert_eq!(
            extract_target("Username for 'https://github.com':").as_deref(),
            Some("https://github.com")
        );
        assert_eq!(
            extract_target("Password for 'https://user@github.com':").as_deref(),
            Some("https://user@github.com")
        );
        assert_eq!(
            extract_target("Enter passphrase for key '/home/u/.ssh/id_ed25519':").as_deref(),
            Some("/home/u/.ssh/id_ed25519")
        );
    }

    #[test]
    fn extracts_bare_scheme_targets_and_strips_colon() {
        assert_eq!(extract_target("Password for https://github.com:").as_deref(), Some("https://github.com"));
        assert_eq!(extract_target("no target here"), None);
    }

    #[test]
    fn classifies_known_prompts() {
        let env = env_with("sess-1");
        assert_eq!(
            classify("Username for 'https://github.com':", &env),
            Mode::Direct {
                kind: PromptKind::Username,
                session_id: "sess-1".into(),
                url_or_key: Some("https://github.com".into()),
            }
        );
        assert_eq!(
            classify("Password for 'https://github.com':", &env),
            Mode::Direct {
                kind: PromptKind::Password,
                session_id: "sess-1".into(),
                url_or_key: Some("https://github.com".into()),
            }
        );
        assert_eq!(
            classify("Enter passphrase for key 'k':", &env),
            Mode::Direct {
                kind: PromptKind::Passphrase,
                session_id: "sess-1".into(),
                url_or_key: Some("k".into()),
            }
        );
    }

    #[test]
    fn ssh_key_sign_uses_sign_session() {
        let mut env = env_with("sess-1");
        env.ssh_key_sign = Some("/home/u/.ssh/sign_key".into());
        assert_eq!(
            classify("Enter passphrase for key '/home/u/.ssh/sign_key':", &env),
            Mode::Direct {
                kind: PromptKind::Passphrase,
                session_id: "sess-1-sign".into(),
                url_or_key: Some("/home/u/.ssh/sign_key".into()),
            }
        );
    }

    #[test]
    fn unmatched_prompt_is_gpg_proxy() {
        let env = env_with("sess-1");
        assert_eq!(classify("Some unexpected pinentry prompt", &env), Mode::GpgProxy);
    }
}
