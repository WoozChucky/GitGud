//! PromptHub — bridges `ask_pass` socket requests to the UI (Phase 2).
//!
//! Flow: `gud-askpass` connects on the `ask_pass` domain → the handler
//! registers a pending prompt and emits `gud://prompt` → the UI shows a
//! modal → the user answers → the `prompt_answer` command resolves the
//! oneshot → the credential flows back to the helper → git continues.
//!
//! Fast path: when a credential is already stored in the OS credential
//! store for this (kind, target), the prompt is answered automatically
//! without bothering the user (remembered credentials are reused).
//!
//! Only what works is remembered: an answer with "Remember" is kept until its
//! git command ends, stored when that succeeded and nobody refused the answer,
//! and dropped otherwise. When a sign-in with a stored credential is refused,
//! the credential is deleted, so that the next prompt asks. Settings list what
//! is stored and can forget it.
//!
//! Prompts time out after [`PROMPT_TIMEOUT`] instead of living forever, so an ignored modal
//! fails the git command instead of hanging it indefinitely.

use std::collections::HashMap;
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::Duration;

use gud_git::CommandWatcher;
use gud_ipc::protocol::{AskPassRequest, PromptKind, Response, DOMAIN_ASK_PASS};
use gud_store::{Vault, DEFAULT_PROFILE};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::{oneshot, Mutex};

use crate::core::WeakCore;
use crate::events::{Event, EventSink};
use crate::Core;

/// How long to wait for a user answer before failing the git command.
pub const PROMPT_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Prompt shown in the UI (event payload + `prompt_pending` result).
#[derive(Debug, Clone, Serialize)]
pub struct PromptInfo {
    pub session_id: String,
    pub kind: PromptKind,
    pub url_or_key: Option<String>,
    pub command_id: Option<String>,
}

/// How a prompt ended.
#[derive(Clone)]
pub enum Outcome {
    Answered(String),
    Cancelled,
    TimedOut,
}

/// By hand, so that no log or panic message ever shows the answer.
impl std::fmt::Debug for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Answered(_) => "Answered(..)",
            Self::Cancelled => "Cancelled",
            Self::TimedOut => "TimedOut",
        })
    }
}

/// The profile a git command was started in: the executor puts it in front
/// of the command id. Switching profile while a fetch runs must not hand it
/// the other profile's password. None when it was not known which one is
/// active: then only the user can answer, and nothing is remembered.
fn vault_of(command_id: Option<&str>) -> Option<Vault> {
    let profile =
        command_id.and_then(|id| id.split_once('/')).map_or(DEFAULT_PROFILE, |(profile, _)| profile);
    (!profile.is_empty()).then(|| Vault::new(profile))
}

/// An answer git was given. Not to be printed.
#[derive(Clone)]
struct Answer {
    kind: &'static str,
    target: String,
    secret: String,
}

impl Answer {
    /// Whether git says in `stderr` that this did not let it in.
    fn was_refused(&self, stderr: &str) -> bool {
        // What a server prints about servers of its own does not count.
        let mut lines = stderr.split(['\n', '\r']).filter(|line| !line.starts_with("remote:"));
        if self.kind == PromptKind::Passphrase.as_str() {
            // ssh and ssh-keygen.
            return lines
                .any(|line| line.contains("Permission denied (") || line.contains("incorrect passphrase"));
        }
        lines.any(|line| {
            // Git names the repository, but no proxy that refused.
            line.contains("error: 407") || line.contains("response 407") || {
                let refused = line.split_once("Authentication failed for '").and_then(|(_, url)| server(url));
                refused.is_some_and(|refused| {
                    server(&self.target).is_some_and(|asked| asked.eq_ignore_ascii_case(refused))
                })
            }
        })
    }
}

/// Host and port of an address, without the user in front of them.
fn server(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '\'']).next()?;
    Some(authority.rsplit_once('@').map_or(authority, |(_, server)| server))
}

/// What a git command that still runs was given.
#[derive(Default)]
struct Given {
    /// Typed, and to be remembered if it works.
    typed: Vec<Answer>,
    /// Remembered from before.
    stored: Vec<Answer>,
}

struct Pending {
    info: PromptInfo,
    tx: oneshot::Sender<Outcome>,
}

pub struct PromptHub {
    pending: Mutex<HashMap<String, Pending>>,
    /// By command id, from the start of the command to its end.
    given: std::sync::Mutex<HashMap<String, Given>>,
    timeout: Duration,
}

impl Default for PromptHub {
    fn default() -> Self {
        Self::new()
    }
}

impl PromptHub {
    pub fn new() -> Self {
        Self { pending: Mutex::default(), given: Default::default(), timeout: PROMPT_TIMEOUT }
    }

    /// Test seam: shorter timeout.
    #[cfg(test)]
    fn with_timeout(timeout: Duration) -> Self {
        Self { timeout, ..Self::new() }
    }

    /// Prompts awaiting an answer (UI rehydration on startup).
    pub async fn pending_list(&self) -> Vec<PromptInfo> {
        self.pending.lock().await.values().map(|p| p.info.clone()).collect()
    }

    /// Register a pending prompt; returns the receiver the socket
    /// handler awaits. A duplicate session id replaces the earlier
    /// prompt (its waiter sees the dropped sender → cancelled).
    async fn register(&self, info: PromptInfo) -> oneshot::Receiver<Outcome> {
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(info.session_id.clone(), Pending { tx, info });
        rx
    }

    /// Resolve + forget a prompt. Err when unknown (answered elsewhere
    /// or timed out first).
    pub async fn resolve(&self, session_id: &str, outcome: Outcome) -> Result<(), String> {
        match self.pending.lock().await.remove(session_id) {
            Some(p) => {
                let _ = p.tx.send(outcome); // receiver may be gone (timeout)
                Ok(())
            }
            None => Err(format!("no pending prompt for session {session_id}")),
        }
    }

    fn given(&self) -> MutexGuard<'_, HashMap<String, Given>> {
        self.given.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// From here on, what the command is given is kept.
    fn git_started(&self, command_id: &str) {
        self.given().insert(command_id.into(), Given::default());
    }

    /// What the command was given. Nothing is kept about it any more.
    fn take_given(&self, command_id: &str) -> Option<Given> {
        self.given().remove(command_id)
    }

    /// User answered. With `remember`, and if the prompt has an addressable
    /// target, the answer is stored once the git command has succeeded.
    pub async fn answer(&self, session_id: &str, value: String, remember: bool) -> Result<(), String> {
        let prompt = self.pending.lock().await.remove(session_id);
        let prompt = prompt.ok_or_else(|| format!("no pending prompt for session {session_id}"))?;
        // Before git hears it: the command can end right after.
        if let (true, Some(target), Some(command)) =
            (remember, prompt.info.url_or_key, &prompt.info.command_id)
        {
            if let Some(given) = self.given().get_mut(command) {
                given.typed.push(Answer { kind: prompt.info.kind.as_str(), target, secret: value.clone() });
            }
        }
        let _ = prompt.tx.send(Outcome::Answered(value)); // receiver may be gone (timeout)
        Ok(())
    }

    /// The answer to a question nobody has to be asked. A command that asks
    /// twice, such as a fetch from two remotes on one server, gets what was
    /// typed the first time.
    fn known(&self, req: &AskPassRequest) -> Option<String> {
        let (kind, target) = (req.kind.as_str(), req.url_or_key.as_deref()?);
        let Some(command) = req.command_id.as_deref() else {
            return vault_of(None)?.get(kind, target);
        };
        let same = |answer: &&Answer| (answer.kind, &*answer.target) == (kind, target);
        let typed = self.given().get(command).and_then(|given| given.typed.iter().find(same).cloned());
        if let Some(answer) = typed {
            return Some(answer.secret);
        }
        let secret = vault_of(Some(command))?.get(kind, target)?;
        if let Some(given) = self.given().get_mut(command) {
            given.stored.push(Answer { kind, target: target.into(), secret: secret.clone() });
        }
        Some(secret)
    }

    /// User cancelled (or the modal was dismissed).
    pub async fn cancel(&self, session_id: &str) -> Result<(), String> {
        self.resolve(session_id, Outcome::Cancelled).await
    }

    /// Full request path: credential-store fast path, else register +
    /// emit + await the UI (with timeout).
    async fn request_inner(&self, emit: impl FnOnce(&PromptInfo), req: AskPassRequest) -> Outcome {
        // Fast path: remembered credential answers the prompt silently.
        if let Some(secret) = self.known(&req) {
            return Outcome::Answered(secret);
        }

        let info = PromptInfo {
            session_id: req.session_id.clone(),
            kind: req.kind,
            url_or_key: req.url_or_key.clone(),
            command_id: req.command_id.clone(),
        };
        let rx = self.register(info.clone()).await;
        emit(&info);

        match tokio::time::timeout(self.timeout, rx).await {
            Ok(Ok(outcome)) => outcome,
            // Sender dropped: the prompt was replaced by a newer one (or
            // the hub went away). Leave the map alone — the new entry
            // owns its session id now.
            Ok(Err(_)) => Outcome::TimedOut,
            // Timed out: drop the pending entry so a lingering UI modal
            // stops being answerable. (A replaced entry would have
            // dropped our receiver instead, so this entry is ours.)
            Err(_) => {
                self.pending.lock().await.remove(&info.session_id);
                Outcome::TimedOut
            }
        }
    }

    /// Socket-handler entry point.
    pub async fn request(&self, events: &dyn EventSink, req: AskPassRequest) -> Outcome {
        self.request_inner(|info| events.send(Event::Prompt(info.clone())), req).await
    }
}

/// `ask_pass` domain handler: parse the request, route to the hub.
pub struct AskPassHandler {
    events: Arc<dyn EventSink>,
    hub: Arc<PromptHub>,
}

impl AskPassHandler {
    pub fn new(events: Arc<dyn EventSink>, hub: Arc<PromptHub>) -> Self {
        Self { events, hub }
    }
}

impl gud_ipc::server::DomainHandler for AskPassHandler {
    async fn handle(&self, domain: &str, request: Value) -> Response {
        if domain != DOMAIN_ASK_PASS {
            return Response::err(format!("domain not allowed: {domain}"));
        }
        let req: AskPassRequest = match serde_json::from_value(request) {
            Ok(r) => r,
            Err(e) => return Response::err(format!("bad askpass request: {e}")),
        };
        match self.hub.request(&*self.events, req).await {
            Outcome::Answered(v) => Response::ok(json!(v)),
            Outcome::Cancelled => Response::err("credential prompt cancelled"),
            Outcome::TimedOut => Response::err("credential prompt timed out"),
        }
    }
}

/// Tells the core which git commands run and how they end.
pub(crate) struct GitWatcher(pub WeakCore);

impl std::fmt::Debug for GitWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GitWatcher")
    }
}

impl CommandWatcher for GitWatcher {
    fn started(&self, command_id: &str) {
        if let Some(core) = self.0.upgrade() {
            core.hub().git_started(command_id);
        }
    }

    fn ended(&self, command_id: &str, code: Option<i32>, stderr: &str) {
        let Some(core) = self.0.upgrade() else { return };
        let given = core.hub().take_given(command_id);
        if let (Some(given), Some(vault)) = (given, vault_of(Some(command_id))) {
            core.remember_or_forget(&vault, given, code == Some(0), stderr);
        }
    }
}

impl Core {
    /// Stores what was typed and worked, and deletes what was stored and does
    /// not work any more. Best effort: neither is worth failing the command.
    /// Nothing is stored for a profile that is gone, nor while there are no
    /// settings to note it in: deleting the profile would leave it behind.
    fn remember_or_forget(&self, vault: &Vault, given: Given, succeeded: bool, stderr: &str) {
        let Given { mut typed, mut stored } = given;
        // A command can succeed although a server refused: a commit does not
        // care about what its hook fetches.
        typed.retain(|answer| succeeded && !answer.was_refused(stderr));
        stored.retain(|answer| answer.was_refused(stderr));
        if typed.is_empty() && stored.is_empty() {
            return;
        }
        // Kept to the end, so that nobody deletes the profile meanwhile.
        let Ok(profiles) = self.profiles().lock() else { return };
        let noted = |result: Result<(), String>| {
            if let Err(e) = result {
                eprintln!("GitGud: could not note which credentials are stored: {e}");
            }
        };
        if profiles.get(vault.profile()).is_some() && self.loaded().is_ok() {
            for Answer { kind, target, secret } in typed {
                match vault.set(kind, &target, &secret) {
                    Ok(()) => {
                        noted(self.note_with(&profiles, vault.profile(), about(kind, &target), move |s| {
                            s.note_remembered(kind, &target)
                        }))
                    }
                    Err(e) => eprintln!("GitGud: could not store credential: {e}"),
                }
            }
        }
        for Answer { kind, target, secret } in stored {
            // Another command may have stored a better one meanwhile.
            if vault.get(kind, &target).is_some_and(|now| now != secret) {
                continue;
            }
            match vault.forget(kind, &target) {
                Ok(()) => noted(self.note_with(&profiles, vault.profile(), about(kind, &target), move |s| {
                    s.note_forgotten(kind, &target)
                })),
                Err(e) => eprintln!("GitGud: could not delete credential: {e}"),
            }
        }
    }

    /// Pending credential prompts (UI rehydration on startup).
    pub async fn prompt_pending(&self) -> Result<Vec<PromptInfo>, String> {
        Ok(self.hub().pending_list().await)
    }

    /// User answered a prompt. With `remember` the credential goes to the OS
    /// credential store once git has succeeded with it, and answers future
    /// prompts for the same target.
    pub async fn prompt_answer(
        &self,
        session_id: String,
        value: String,
        remember: Option<bool>,
    ) -> Result<(), String> {
        self.hub().answer(&session_id, value, remember.unwrap_or(false)).await
    }

    /// User cancelled a prompt (the git command fails cleanly).
    pub async fn prompt_cancel(&self, session_id: String) -> Result<(), String> {
        self.hub().cancel(&session_id).await
    }

    /// Deletes a credential the active profile remembers (kind: `u`/`pw`/`p`,
    /// target: the URL or key path), so that git asks for it again.
    pub fn forget_credential(&self, kind: String, target: String) -> Result<(), String> {
        let mut settings = self.settings().lock().map_err(|e| e.to_string())?;
        self.loaded()?;
        settings.vault().forget(&kind, &target).map_err(|e| e.to_string())?;
        self.change_settings(&mut settings, |s| s.note_forgotten(&kind, &target))
    }
}

/// What a note about a stored credential is about. The last one counts.
fn about(kind: &str, target: &str) -> String {
    format!("{kind} for {target}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(session: &str, kind: PromptKind, target: Option<&str>) -> AskPassRequest {
        AskPassRequest {
            session_id: session.into(),
            ppid: 0,
            kind,
            url_or_key: target.map(Into::into),
            command_id: Some("cmd-1".into()),
        }
    }

    /// No-op emit: hub logic without an interface.
    async fn request(hub: &PromptHub, req: AskPassRequest) -> Outcome {
        hub.request_inner(|_| {}, req).await
    }

    /// Spawn `request` on a task and wait until the hub shows a pending
    /// prompt (or the test fails by timeout).
    async fn spawn_and_wait(hub: Arc<PromptHub>, req: AskPassRequest) -> tokio::task::JoinHandle<Outcome> {
        let hub_task = hub.clone();
        let handle = tokio::spawn(async move { request(&hub_task, req).await });
        for _ in 0..500 {
            if !hub.pending_list().await.is_empty() {
                return handle;
            }
            tokio::task::yield_now().await;
        }
        panic!("prompt was never registered");
    }

    #[tokio::test]
    async fn prompt_resolved_by_answer() {
        let hub = Arc::new(PromptHub::new());
        let waiter = spawn_and_wait(hub.clone(), req("s-ans", PromptKind::Password, None)).await;
        assert_eq!(hub.pending_list().await.len(), 1);
        hub.answer("s-ans", "hunter2".into(), false).await.unwrap();
        assert!(matches!(waiter.await.unwrap(), Outcome::Answered(v) if v == "hunter2"));
        assert!(hub.pending_list().await.is_empty());
    }

    #[tokio::test]
    async fn prompt_resolved_by_cancel() {
        let hub = Arc::new(PromptHub::new());
        let waiter = spawn_and_wait(hub.clone(), req("s-cancel", PromptKind::Username, None)).await;
        hub.cancel("s-cancel").await.unwrap();
        assert!(matches!(waiter.await.unwrap(), Outcome::Cancelled));
        assert!(hub.pending_list().await.is_empty());
    }

    #[tokio::test]
    async fn unknown_session_errors() {
        let hub = PromptHub::new();
        assert!(hub.cancel("nope").await.is_err());
        assert!(hub.answer("nope", "x".into(), false).await.is_err());
    }

    #[tokio::test]
    async fn timeout_fails_the_prompt() {
        let hub = Arc::new(PromptHub::with_timeout(Duration::from_millis(30)));
        let outcome = request(&hub, req("s-timeout", PromptKind::Passphrase, None)).await;
        assert!(matches!(outcome, Outcome::TimedOut));
        // The pending entry is cleaned up.
        assert!(hub.pending_list().await.is_empty());
    }

    #[tokio::test]
    async fn duplicate_session_replaces_earlier_prompt() {
        let hub = Arc::new(PromptHub::new());
        let first = spawn_and_wait(hub.clone(), req("dup", PromptKind::Username, None)).await;
        let second = spawn_and_wait(hub.clone(), req("dup", PromptKind::Username, None)).await;
        // The second registration overwrites the first entry and drops its
        // sender, so awaiting `first` synchronizes on that overwrite —
        // the map state alone can't distinguish "replaced" from "pending".
        assert!(matches!(first.await.unwrap(), Outcome::TimedOut));
        assert_eq!(hub.pending_list().await.len(), 1);
        hub.cancel("dup").await.unwrap();
        assert!(matches!(second.await.unwrap(), Outcome::Cancelled));
        assert!(hub.pending_list().await.is_empty());
    }

    #[tokio::test]
    async fn stored_credential_answers_silently() {
        gud_store::credentials::use_memory();
        let target = format!("https://hub-fastpath-{}.invalid", std::process::id());
        Vault::new(DEFAULT_PROFILE).set("pw", &target, "stored-secret").unwrap();
        let hub = PromptHub::new();
        let outcome = request(&hub, req("s-fast", PromptKind::Password, Some(&target))).await;
        let _ = Vault::new(DEFAULT_PROFILE).delete("pw", &target);
        assert!(matches!(outcome, Outcome::Answered(v) if v == "stored-secret"));
    }

    #[tokio::test]
    async fn nothing_is_kept_about_a_command_that_is_over() {
        gud_store::credentials::use_memory();
        let hub = Arc::new(PromptHub::new());
        hub.git_started("cmd-1");
        let question = req("s-given", PromptKind::Password, Some("https://given.invalid"));
        let waiter = spawn_and_wait(hub.clone(), question).await;
        hub.answer("s-given", "hunter2".into(), true).await.unwrap();
        waiter.await.unwrap();
        assert_eq!(hub.take_given("cmd-1").map(|given| given.typed.len()), Some(1));
        assert!(hub.given().is_empty(), "every git command would leave something behind");
    }

    #[test]
    fn a_refused_answer_is_one_for_the_server_that_refused() {
        let refused = |kind, target: &str, stderr: &str| {
            Answer { kind, target: target.into(), secret: String::new() }.was_refused(stderr)
        };
        let text = "remote: Denied\nfatal: Authentication failed for 'https://Git.test:8443/a/b.git/'\n";
        for target in
            ["https://git.test:8443", "https://ann@git.test:8443", "https://a@b.c@git.test:8443/a/b"]
        {
            assert!(refused("pw", target, text), "{target}");
        }
        for target in ["https://git.test", "https://other.test:8443", "git.test:8443", ""] {
            assert!(!refused("pw", target, text), "{target}");
        }
        let two = "fatal: Authentication failed for 'https://a.test/x/'\nfatal: Authentication failed for 'https://b.test/x/'";
        assert!(refused("u", "https://b.test", two));
        for other in
            ["", "fatal: unable to access 'https://git.test:8443/a/': error: 403", "! [rejected] main"]
        {
            assert!(!refused("pw", "https://git.test:8443", other), "{other}");
        }
        assert!(refused("pw", "http://ann@proxy:8080", "CONNECT tunnel failed, response 407"));

        // The server's own words, which git only passes on.
        assert!(!refused(
            "pw",
            "https://git.test:8443",
            "remote: mirror: The requested URL returned error: 407"
        ));

        assert!(refused("p", "C:/keys/id", "git@git.test: Permission denied (publickey).\n"));
        assert!(!refused("p", "C:/keys/id", text));
        assert!(!refused("pw", "https://git.test", "git@git.test: Permission denied (publickey).\n"));
    }

    #[test]
    fn the_answer_is_not_printed() {
        let printed = format!("{:?}", Outcome::Answered("hunter2".into()));
        assert!(printed.starts_with("Answered") && !printed.contains("hunter2"), "{printed}");
    }

    #[test]
    fn prompts_belong_to_the_profile_that_started_git() {
        assert_eq!(vault_of(Some("work/1b4e28ba")), Some(Vault::new("work")));
        assert_eq!(vault_of(Some("1b4e28ba")), Some(Vault::new(DEFAULT_PROFILE)));
        assert_eq!(vault_of(None), Some(Vault::new(DEFAULT_PROFILE)));
        assert_eq!(vault_of(Some("/1b4e28ba")), None);
    }
}
