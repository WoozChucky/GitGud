//! RebaseHub — bridges `seq_editor` socket requests to the UI (Phase 3).
//!
//! Flow: `gud-seqeditor` connects on the `seq_editor` domain → the handler
//! reads + parses git's todo file, registers a pending edit and emits
//! `gud://rebase-todo` → the UI shows the todo editor modal → the user
//! reorders/changes actions and applies → the hub runs `apply_edits`,
//! writes the edited todo back and answers `{c:0}` so git continues.
//!
//! Cancel or timeout answers `{c:1}`: git aborts the todo edit cleanly
//! (no rebase state, branch untouched — verified empirically).
//! The app owns the file write; the helper never touches the todo.
//!
//! Like credential prompts, todo edits time out after [`REBASE_TIMEOUT`]
//! (same as `PROMPT_TIMEOUT`) instead of living forever.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gud_git::ops::rebase::{apply_edits, parse_todo, TodoLine};
use gud_ipc::protocol::{Response, SeqEditorRequest, DOMAIN_SEQ_EDITOR};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::{oneshot, Mutex};

use crate::events::{Event, EventSink};
use crate::Core;

/// Parity with `PROMPT_TIMEOUT`: an ignored modal fails the editor
/// (git aborts the todo edit) instead of hanging git forever.
pub const REBASE_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Todo edit shown in the UI (event payload + `rebase_todo_pending`).
#[derive(Debug, Clone, Serialize)]
pub struct TodoInfo {
    pub session_id: String,
    /// git's todo file; the hub writes the edited version back on apply.
    pub file_path: String,
    pub command_id: Option<String>,
    /// Parsed todo lines (UI renders one row per line).
    pub lines: Vec<TodoLine>,
}

/// How a todo edit ended.
#[derive(Debug, Clone)]
pub enum Outcome {
    /// UI edits: `order[i]` is the original line index for output position
    /// `i` (a permutation); `actions[i]` replaces the command word for
    /// editable lines ("" = keep the original word).
    Applied {
        order: Vec<usize>,
        actions: Vec<String>,
    },
    Cancelled,
    TimedOut,
}

struct Pending {
    info: TodoInfo,
    tx: oneshot::Sender<Outcome>,
}

pub struct RebaseHub {
    pending: Mutex<HashMap<String, Pending>>,
    timeout: Duration,
}

impl Default for RebaseHub {
    fn default() -> Self {
        Self::new()
    }
}

impl RebaseHub {
    pub fn new() -> Self {
        Self { pending: Mutex::new(HashMap::new()), timeout: REBASE_TIMEOUT }
    }

    /// Test seam: shorter timeout.
    #[cfg(test)]
    fn with_timeout(timeout: Duration) -> Self {
        Self { pending: Mutex::new(HashMap::new()), timeout }
    }

    /// Todo edits awaiting an answer (UI rehydration on startup).
    pub async fn pending_list(&self) -> Vec<TodoInfo> {
        self.pending.lock().await.values().map(|p| p.info.clone()).collect()
    }

    /// Register a pending todo edit; returns the receiver the socket
    /// handler awaits. A duplicate session id replaces the earlier edit
    /// (its waiter sees the dropped sender → timed out, same semantics as
    /// [`PromptHub`]).
    async fn register(&self, info: TodoInfo) -> oneshot::Receiver<Outcome> {
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(info.session_id.clone(), Pending { tx, info });
        rx
    }

    /// Resolve + forget a todo edit. Err when unknown (answered elsewhere
    /// or timed out first).
    async fn resolve(&self, session_id: &str, outcome: Outcome) -> Result<(), String> {
        match self.pending.lock().await.remove(session_id) {
            Some(p) => {
                let _ = p.tx.send(outcome); // receiver may be gone (timeout)
                Ok(())
            }
            None => Err(format!("no pending todo edit for session {session_id}")),
        }
    }

    /// User applied todo edits; the file write happens when the handler
    /// answers the socket request.
    pub async fn apply(
        &self,
        session_id: &str,
        order: Vec<usize>,
        actions: Vec<String>,
    ) -> Result<(), String> {
        self.resolve(session_id, Outcome::Applied { order, actions }).await
    }

    /// User cancelled (the editor answers non-zero; git aborts the todo
    /// edit cleanly).
    pub async fn cancel(&self, session_id: &str) -> Result<(), String> {
        self.resolve(session_id, Outcome::Cancelled).await
    }

    /// Full request path: read + parse the todo, register, emit, await the
    /// UI (with timeout), then write the edited file and answer.
    async fn request_inner(&self, emit: impl FnOnce(&TodoInfo), req: SeqEditorRequest) -> Response {
        let content = match std::fs::read_to_string(&req.file_path) {
            Ok(c) => c,
            Err(e) => return Response::err(format!("could not read todo {}: {e}", req.file_path)),
        };
        let lines = parse_todo(&content);
        let info = TodoInfo {
            session_id: req.session_id.clone(),
            file_path: req.file_path.clone(),
            command_id: req.command_id.clone(),
            lines,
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
            Outcome::Applied { order, actions } => match apply_edits(&info.lines, &order, &actions) {
                Err(e) => Response::err(format!("invalid todo edits: {e}")),
                Ok(edited) => match std::fs::write(&req.file_path, edited) {
                    Ok(()) => Response::exit(0),
                    Err(e) => Response::err(format!("could not write todo: {e}")),
                },
            },
            // Cancel or timeout → exit 1 = "editor failed": git aborts the
            // todo edit cleanly (verified empirically).
            Outcome::Cancelled | Outcome::TimedOut => Response::exit(1),
        }
    }

    /// Socket-handler entry point.
    pub async fn request(&self, events: &dyn EventSink, req: SeqEditorRequest) -> Response {
        self.request_inner(|info| events.send(Event::RebaseTodo(info.clone())), req).await
    }
}

/// `seq_editor` domain handler: parse the request, route to the hub.
pub struct SeqEditorHandler {
    events: Arc<dyn EventSink>,
    hub: Arc<RebaseHub>,
}

impl SeqEditorHandler {
    pub fn new(events: Arc<dyn EventSink>, hub: Arc<RebaseHub>) -> Self {
        Self { events, hub }
    }
}

impl gud_ipc::server::DomainHandler for SeqEditorHandler {
    async fn handle(&self, domain: &str, request: Value) -> Response {
        if domain != DOMAIN_SEQ_EDITOR {
            return Response::err(format!("domain not allowed: {domain}"));
        }
        let req: SeqEditorRequest = match serde_json::from_value(request) {
            Ok(r) => r,
            Err(e) => return Response::err(format!("bad seq editor request: {e}")),
        };
        self.hub.request(&*self.events, req).await
    }
}

impl Core {
    /// Pending rebase todo edits (UI rehydration on startup).
    pub async fn rebase_todo_pending(&self) -> Result<Vec<TodoInfo>, String> {
        Ok(self.rebase_hub().pending_list().await)
    }

    // `order[i]` is the original todo line index for output position `i`
    // (a permutation); `actions[i]` replaces the command word for editable
    // lines ("" = keep). The hub writes the edited todo and answers the
    // editor, so git proceeds.
    pub async fn rebase_todo_apply(
        &self,
        session_id: String,
        order: Vec<usize>,
        actions: Vec<String>,
    ) -> Result<(), String> {
        self.rebase_hub().apply(&session_id, order, actions).await
    }

    /// User cancelled a todo edit (the editor answers non-zero; git aborts
    /// the todo edit cleanly — no rebase state, branch untouched).
    pub async fn rebase_todo_cancel(&self, session_id: String) -> Result<(), String> {
        self.rebase_hub().cancel(&session_id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn todo_file(dir: &std::path::Path) -> std::path::PathBuf {
        let p = dir.join("git-rebase-todo");
        std::fs::write(&p, "pick 1111111 one\npick 2222222 two\n").unwrap();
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
    async fn request(hub: &RebaseHub, req: SeqEditorRequest) -> Response {
        hub.request_inner(|_| {}, req).await
    }

    /// Spawn `request` on a task and wait until the hub shows a pending
    /// todo edit (or the test fails by timeout).
    async fn spawn_and_wait(hub: Arc<RebaseHub>, req: SeqEditorRequest) -> tokio::task::JoinHandle<Response> {
        let hub_task = hub.clone();
        let handle = tokio::spawn(async move { request(&hub_task, req).await });
        for _ in 0..500 {
            if !hub.pending_list().await.is_empty() {
                return handle;
            }
            tokio::task::yield_now().await;
        }
        panic!("todo edit was never registered");
    }

    #[tokio::test]
    async fn apply_writes_edited_todo_and_answers_zero() {
        let tmp = TempDir::new().unwrap();
        let file = todo_file(tmp.path());
        let hub = Arc::new(RebaseHub::new());
        let waiter = spawn_and_wait(hub.clone(), req(&file, "s-apply")).await;
        assert_eq!(hub.pending_list().await[0].lines.len(), 2);
        // Swap the two picks and fixup the second.
        hub.apply("s-apply", vec![1, 0], vec!["fixup".into(), "".into()]).await.unwrap();
        let resp = waiter.await.unwrap();
        assert_eq!(resp.exit_code, Some(0));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "fixup 2222222 two\npick 1111111 one\n");
        assert!(hub.pending_list().await.is_empty());
    }

    #[tokio::test]
    async fn cancel_answers_nonzero_and_leaves_file() {
        let tmp = TempDir::new().unwrap();
        let file = todo_file(tmp.path());
        let hub = Arc::new(RebaseHub::new());
        let waiter = spawn_and_wait(hub.clone(), req(&file, "s-cancel")).await;
        hub.cancel("s-cancel").await.unwrap();
        let resp = waiter.await.unwrap();
        assert_eq!(resp.exit_code, Some(1));
        assert!(std::fs::read_to_string(&file).unwrap().starts_with("pick 1111111"));
        assert!(hub.pending_list().await.is_empty());
    }

    #[tokio::test]
    async fn timeout_answers_nonzero_and_cleans_up() {
        let tmp = TempDir::new().unwrap();
        let file = todo_file(tmp.path());
        let hub = RebaseHub::with_timeout(Duration::from_millis(30));
        let resp = request(&hub, req(&file, "s-timeout")).await;
        assert_eq!(resp.exit_code, Some(1));
        assert!(hub.pending_list().await.is_empty());
    }

    #[tokio::test]
    async fn unknown_session_errors() {
        let hub = RebaseHub::new();
        assert!(hub.cancel("nope").await.is_err());
        assert!(hub.apply("nope", vec![], vec![]).await.is_err());
    }

    #[tokio::test]
    async fn duplicate_session_replaces_earlier_edit() {
        let tmp = TempDir::new().unwrap();
        let file = todo_file(tmp.path());
        let hub = Arc::new(RebaseHub::new());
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
    async fn invalid_edits_answer_error_and_leave_file() {
        let tmp = TempDir::new().unwrap();
        let file = todo_file(tmp.path());
        let hub = Arc::new(RebaseHub::new());
        let waiter = spawn_and_wait(hub.clone(), req(&file, "s-bad")).await;
        hub.apply("s-bad", vec![0, 1], vec!["nope".into(), "".into()]).await.unwrap();
        let resp = waiter.await.unwrap();
        assert!(resp.error.is_some(), "invalid edits must surface an error");
        assert!(std::fs::read_to_string(&file).unwrap().starts_with("pick 1111111"));
    }

    #[tokio::test]
    async fn missing_todo_file_answers_error() {
        let hub = RebaseHub::new();
        let resp = request(&hub, req(std::path::Path::new("Z:/nonexistent/todo"), "s-missing")).await;
        assert!(resp.error.is_some());
        assert!(hub.pending_list().await.is_empty());
    }
}
