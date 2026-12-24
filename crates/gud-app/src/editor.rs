//! EditorHub — bridges `editor` socket requests to the UI (Phase 3 part 2).
//!
//! Flow: `gud-editor` connects on the `editor` domain → the handler reads
//! git's message file, registers a pending edit and emits
//! `gud://editor-message` → the UI shows the message modal → the user
//! edits the text and applies → the hub writes the edited text back and
//! answers `{c:0}` so git commits with it.
//!
//! Cancel or timeout answers `{c:1}`: git fails the operation cleanly —
//! `rebase --continue` fails ("could not commit staged changes") with the
//! rebase state preserved; a plain commit aborts with the index intact.
//! The app owns the file write; the helper never touches the message file.
//!
//! Unlike the todo editor (rebase.rs), the content is raw text: no
//! parsing, no validation — whatever the textarea holds is written back
//! verbatim (exact round-trip).
//!
//! Like credential prompts and todo edits, message edits time out after
//! [`EDITOR_TIMEOUT`] (same as `PROMPT_TIMEOUT`/`REBASE_TIMEOUT`) instead of
//! living forever.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gud_ipc::protocol::{Response, SeqEditorRequest, DOMAIN_EDITOR};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::{oneshot, Mutex};

use crate::events::{Event, EventSink};
use crate::Core;

/// Parity with `PROMPT_TIMEOUT`/`REBASE_TIMEOUT`: an ignored modal fails
/// the editor (git aborts the operation) instead of hanging git forever.
pub const EDITOR_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Message edit shown in the UI (event payload + `editor_pending`).
#[derive(Debug, Clone, Serialize)]
pub struct MessageInfo {
    pub session_id: String,
    /// git's message file (`.git/COMMIT_EDITMSG`); the hub writes the
    /// edited version back on apply.
    pub file_path: String,
    pub command_id: Option<String>,
    /// Raw file content — pre-fills the modal's textarea verbatim.
    pub content: String,
}

/// How a message edit ended.
#[derive(Debug, Clone)]
pub enum Outcome {
    /// UI text to write back to the message file verbatim.
    Applied {
        content: String,
    },
    Cancelled,
    TimedOut,
}

struct Pending {
    info: MessageInfo,
    tx: oneshot::Sender<Outcome>,
}

pub struct EditorHub {
    pending: Mutex<HashMap<String, Pending>>,
    timeout: Duration,
}

impl Default for EditorHub {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorHub {
    pub fn new() -> Self {
        Self { pending: Mutex::new(HashMap::new()), timeout: EDITOR_TIMEOUT }
    }

    /// Test seam: shorter timeout.
    #[cfg(test)]
    fn with_timeout(timeout: Duration) -> Self {
        Self { pending: Mutex::new(HashMap::new()), timeout }
    }

    /// Message edits awaiting an answer (UI rehydration on startup).
    pub async fn pending_list(&self) -> Vec<MessageInfo> {
        self.pending.lock().await.values().map(|p| p.info.clone()).collect()
    }

    /// Register a pending message edit; returns the receiver the socket
    /// handler awaits. A duplicate session id replaces the earlier edit
    /// (its waiter sees the dropped sender → timed out, same semantics as
    /// [`PromptHub`] / [`RebaseHub`]).
    async fn register(&self, info: MessageInfo) -> oneshot::Receiver<Outcome> {
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(info.session_id.clone(), Pending { tx, info });
        rx
    }

    /// Resolve + forget a message edit. Err when unknown (answered
    /// elsewhere or timed out first).
    async fn resolve(&self, session_id: &str, outcome: Outcome) -> Result<(), String> {
        match self.pending.lock().await.remove(session_id) {
            Some(p) => {
                let _ = p.tx.send(outcome); // receiver may be gone (timeout)
                Ok(())
            }
            None => Err(format!("no pending message edit for session {session_id}")),
        }
    }

    /// User applied a message edit; the file write happens when the
    /// handler answers the socket request.
    pub async fn apply(&self, session_id: &str, content: String) -> Result<(), String> {
        self.resolve(session_id, Outcome::Applied { content }).await
    }

    /// User cancelled (the editor answers non-zero; git fails the
    /// operation cleanly — rebase state / index preserved).
    pub async fn cancel(&self, session_id: &str) -> Result<(), String> {
        self.resolve(session_id, Outcome::Cancelled).await
    }

    /// Full request path: read the message file, register, emit, await the
    /// UI (with timeout), then write the edited file and answer.
    async fn request_inner(&self, emit: impl FnOnce(&MessageInfo), req: SeqEditorRequest) -> Response {
        let content = match std::fs::read_to_string(&req.file_path) {
            Ok(c) => c,
            Err(e) => return Response::err(format!("could not read message {}: {e}", req.file_path)),
        };
        let info = MessageInfo {
            session_id: req.session_id.clone(),
            file_path: req.file_path.clone(),
            command_id: req.command_id.clone(),
            content,
        };
        let rx = self.register(info.clone()).await;
        emit(&info);

        let outcome = match tokio::time::timeout(self.timeout, rx).await {
            Ok(Ok(outcome)) => outcome,
            // Sender dropped: the edit was replaced by a newer request (or
            // the hub went away). Leave the map alone — the new entry owns
            // its session id now.
            Ok(Err(_)) => Outcome::TimedOut,
            // Timed out: drop the pending entry so a lingering UI modal
            // stops being answerable. (A replaced entry would have dropped
            // our receiver instead, so this entry is ours.)
            Err(_) => {
                self.pending.lock().await.remove(&info.session_id);
                Outcome::TimedOut
            }
        };

        match outcome {
            Outcome::Applied { content } => match std::fs::write(&req.file_path, content) {
                Ok(()) => Response::exit(0),
                Err(e) => Response::err(format!("could not write message: {e}")),
            },
            // Cancel or timeout → exit 1 = "editor failed": git fails the
            // operation cleanly (the continue variant is
            // verified empirically in gud-editor's full-chain test).
            Outcome::Cancelled | Outcome::TimedOut => Response::exit(1),
        }
    }

    /// Socket-handler entry point.
    pub async fn request(&self, events: &dyn EventSink, req: SeqEditorRequest) -> Response {
        self.request_inner(|info| events.send(Event::EditorMessage(info.clone())), req).await
    }
}

/// `editor` domain handler: parse the request, route to the hub.
pub struct EditorHandler {
    events: Arc<dyn EventSink>,
    hub: Arc<EditorHub>,
}

impl EditorHandler {
    pub fn new(events: Arc<dyn EventSink>, hub: Arc<EditorHub>) -> Self {
        Self { events, hub }
    }
}

impl gud_ipc::server::DomainHandler for EditorHandler {
    async fn handle(&self, domain: &str, request: Value) -> Response {
        if domain != DOMAIN_EDITOR {
            return Response::err(format!("domain not allowed: {domain}"));
        }
        let req: SeqEditorRequest = match serde_json::from_value(request) {
            Ok(r) => r,
            Err(e) => return Response::err(format!("bad editor request: {e}")),
        };
        self.hub.request(&*self.events, req).await
    }
}

impl Core {
    /// Pending commit-message edits (UI rehydration on startup).
    pub async fn editor_pending(&self) -> Result<Vec<MessageInfo>, String> {
        Ok(self.editor_hub().pending_list().await)
    }

    /// User applied a message edit: `content` is written back to git's
    /// message file verbatim and the editor answers 0, so git commits with
    /// it (rebase --continue, reword/squash, plain commit).
    pub async fn editor_apply(&self, session_id: String, content: String) -> Result<(), String> {
        self.editor_hub().apply(&session_id, content).await
    }

    /// User cancelled a message edit (the editor answers non-zero; git fails
    /// the operation cleanly — rebase state / index preserved).
    pub async fn editor_cancel(&self, session_id: String) -> Result<(), String> {
        self.editor_hub().cancel(&session_id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn msg_file(dir: &std::path::Path) -> std::path::PathBuf {
        let p = dir.join("COMMIT_EDITMSG");
        std::fs::write(&p, "f2 original message\n").unwrap();
        p
    }

    fn req(path: &std::path::Path, session: &str) -> SeqEditorRequest {
        SeqEditorRequest {
            file_path: path.display().to_string(),
            session_id: session.into(),
            command_id: Some("cmd-1".into()),
        }
    }

    /// No-op emit: hub logic without an interface.
    async fn request(hub: &EditorHub, req: SeqEditorRequest) -> Response {
        hub.request_inner(|_| {}, req).await
    }

    /// Spawn `request` on a task and wait until the hub shows a pending
    /// message edit (or the test fails by timeout).
    async fn spawn_and_wait(hub: Arc<EditorHub>, req: SeqEditorRequest) -> tokio::task::JoinHandle<Response> {
        let hub_task = hub.clone();
        let handle = tokio::spawn(async move { request(&hub_task, req).await });
        for _ in 0..500 {
            if !hub.pending_list().await.is_empty() {
                return handle;
            }
            tokio::task::yield_now().await;
        }
        panic!("message edit was never registered");
    }

    #[tokio::test]
    async fn apply_writes_edited_message_and_answers_zero() {
        let tmp = TempDir::new().unwrap();
        let file = msg_file(tmp.path());
        let hub = Arc::new(EditorHub::new());
        let waiter = spawn_and_wait(hub.clone(), req(&file, "s-apply")).await;
        assert_eq!(hub.pending_list().await[0].content, "f2 original message\n");
        // Exact round-trip: multi-line, no trailing newline — written as-is.
        hub.apply("s-apply", "f2 reworked\n\nCo-authored-by: someone".into()).await.unwrap();
        let resp = waiter.await.unwrap();
        assert_eq!(resp.exit_code, Some(0));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "f2 reworked\n\nCo-authored-by: someone");
        assert!(hub.pending_list().await.is_empty());
    }

    #[tokio::test]
    async fn cancel_answers_nonzero_and_leaves_file() {
        let tmp = TempDir::new().unwrap();
        let file = msg_file(tmp.path());
        let hub = Arc::new(EditorHub::new());
        let waiter = spawn_and_wait(hub.clone(), req(&file, "s-cancel")).await;
        hub.cancel("s-cancel").await.unwrap();
        let resp = waiter.await.unwrap();
        assert_eq!(resp.exit_code, Some(1));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "f2 original message\n");
        assert!(hub.pending_list().await.is_empty());
    }

    #[tokio::test]
    async fn timeout_answers_nonzero_and_cleans_up() {
        let tmp = TempDir::new().unwrap();
        let file = msg_file(tmp.path());
        let hub = EditorHub::with_timeout(Duration::from_millis(30));
        let resp = request(&hub, req(&file, "s-timeout")).await;
        assert_eq!(resp.exit_code, Some(1));
        assert!(hub.pending_list().await.is_empty());
    }

    #[tokio::test]
    async fn unknown_session_errors() {
        let hub = EditorHub::new();
        assert!(hub.cancel("nope").await.is_err());
        assert!(hub.apply("nope", "x".into()).await.is_err());
    }

    #[tokio::test]
    async fn duplicate_session_replaces_earlier_edit() {
        let tmp = TempDir::new().unwrap();
        let file = msg_file(tmp.path());
        let hub = Arc::new(EditorHub::new());
        let first = spawn_and_wait(hub.clone(), req(&file, "dup")).await;
        let second = spawn_and_wait(hub.clone(), req(&file, "dup")).await;
        // The second registration overwrites the first entry and drops its
        // sender, so awaiting `first` synchronizes on that overwrite —
        // the map state alone can't distinguish "replaced" from "pending".
        let resp = first.await.unwrap();
        assert_eq!(resp.exit_code, Some(1)); // replaced waiter → TimedOut → exit 1
        assert_eq!(hub.pending_list().await.len(), 1);
        hub.cancel("dup").await.unwrap();
        let resp = second.await.unwrap();
        assert_eq!(resp.exit_code, Some(1));
        assert!(hub.pending_list().await.is_empty());
    }

    #[tokio::test]
    async fn missing_message_file_answers_error() {
        let hub = EditorHub::new();
        let resp =
            request(&hub, req(std::path::Path::new("Z:/nonexistent/COMMIT_EDITMSG"), "s-missing")).await;
        assert!(resp.error.is_some());
        assert!(hub.pending_list().await.is_empty());
    }
}
