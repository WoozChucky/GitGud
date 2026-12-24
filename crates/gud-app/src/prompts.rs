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
//! Wrong/stale stored secrets can be cleared with `forget_credential`.
//!
//! Prompts time out after [`PROMPT_TIMEOUT`] instead of living forever, so an ignored modal
//! fails the git command instead of hanging it indefinitely.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gud_ipc::protocol::{AskPassRequest, PromptKind, Response, DOMAIN_ASK_PASS};
use gud_store::{Vault, DEFAULT_PROFILE};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::{oneshot, Mutex};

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

/// A credential that was stored, for the profile's settings to note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub profile: String,
    pub kind: &'static str,
    pub target: String,
}

struct Pending {
    info: PromptInfo,
    tx: oneshot::Sender<Outcome>,
}

pub struct PromptHub {
    pending: Mutex<HashMap<String, Pending>>,
    timeout: Duration,
}

impl Default for PromptHub {
    fn default() -> Self {
        Self::new()
    }
}

impl PromptHub {
    pub fn new() -> Self {
        Self { pending: Mutex::new(HashMap::new()), timeout: PROMPT_TIMEOUT }
    }

    /// Test seam: shorter timeout.
    #[cfg(test)]
    fn with_timeout(timeout: Duration) -> Self {
        Self { pending: Mutex::new(HashMap::new()), timeout }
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

    /// User answered. When `remember` is set and the prompt has an
    /// addressable target, persist to the OS credential store.
    pub async fn answer(
        &self,
        session_id: &str,
        value: String,
        remember: bool,
    ) -> Result<Option<Stored>, String> {
        let (kind, target, vault) = {
            let pending = self.pending.lock().await;
            match pending.get(session_id) {
                Some(p) => {
                    (p.info.kind.as_str(), p.info.url_or_key.clone(), vault_of(p.info.command_id.as_deref()))
                }
                None => return Err(format!("no pending prompt for session {session_id}")),
            }
        };
        self.resolve(session_id, Outcome::Answered(value.clone())).await?;
        let (Some(target), Some(vault), true) = (target, vault, remember) else { return Ok(None) };
        // Best-effort: the answer already reached git; a store failure just
        // means the credential isn't remembered.
        match vault.set(kind, &target, &value) {
            Ok(()) => Ok(Some(Stored { profile: vault.profile().to_string(), kind, target })),
            Err(e) => {
                eprintln!("GitGud: could not store credential: {e}");
                Ok(None)
            }
        }
    }

    /// User cancelled (or the modal was dismissed).
    pub async fn cancel(&self, session_id: &str) -> Result<(), String> {
        self.resolve(session_id, Outcome::Cancelled).await
    }

    /// Full request path: credential-store fast path, else register +
    /// emit + await the UI (with timeout).
    async fn request_inner(&self, emit: impl FnOnce(&PromptInfo), req: AskPassRequest) -> Outcome {
        // Fast path: remembered credential answers the prompt silently.
        if let (Some(target), Some(vault)) = (&req.url_or_key, vault_of(req.command_id.as_deref())) {
            if let Some(secret) = vault.get(req.kind.as_str(), target) {
                return Outcome::Answered(secret);
            }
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

impl Core {
    /// Pending credential prompts (UI rehydration on startup).
    pub async fn prompt_pending(&self) -> Result<Vec<PromptInfo>, String> {
        Ok(self.hub().pending_list().await)
    }

    /// User answered a prompt. `remember` persists the credential to the OS
    /// credential store (auto-answered on future prompts for the same target).
    /// Not while there are no settings to note it in: deleting the profile
    /// would leave it behind.
    pub async fn prompt_answer(
        &self,
        session_id: String,
        value: String,
        remember: Option<bool>,
    ) -> Result<(), String> {
        let remember = remember.unwrap_or(false) && self.loaded().is_ok();
        if let Some(stored) = self.hub().answer(&session_id, value, remember).await? {
            let profile = stored.profile.clone();
            let about = format!("{} for {}", stored.kind, stored.target);
            let _ = self
                .note_in_settings(&profile, about, move |s| s.note_remembered(stored.kind, &stored.target));
        }
        Ok(())
    }

    /// User cancelled a prompt (the git command fails cleanly).
    pub async fn prompt_cancel(&self, session_id: String) -> Result<(), String> {
        self.hub().cancel(&session_id).await
    }

    /// Escape hatch: delete a stored credential (kind: `u`/`pw`/`p`, target:
    /// the URL or key path). Wrong/stale secrets otherwise auto-answer forever.
    pub fn forget_credential(&self, kind: String, target: String) -> Result<(), String> {
        self.vault()?.delete(&kind, &target).map_err(|e| e.to_string())
    }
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
