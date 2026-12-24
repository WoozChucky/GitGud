//! What a running GitGud listens to: the socket Git's helpers and the `gud`
//! command talk to, and what it is asked to open.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use gud_ipc::{protocol, DomainHandler, Response, SocketService};
use serde_json::{json, Value};

use crate::run::{RunningKind, RunningList};
use crate::{editor, prompts, rebase, Core, Event, EventSink};

/// Composite socket handler: routes by domain (the service takes a single
/// handler). `cli` = the `gud` CLI, `ask_pass` = credential prompts,
/// `seq_editor` = rebase todo edits, `editor` = commit messages.
struct AppHandler {
    cli: CliHandler,
    askpass: prompts::AskPassHandler,
    seqeditor: rebase::SeqEditorHandler,
    editor: editor::EditorHandler,
    running: Arc<RunningList>,
}

impl DomainHandler for AppHandler {
    async fn handle(&self, domain: &str, request: Value) -> Response {
        // From here on Git waits for the user.
        let _running = (domain != protocol::DOMAIN_CLI).then(|| self.running.add(RunningKind::Prompt, None));
        match domain {
            protocol::DOMAIN_CLI => self.cli.handle(domain, request).await,
            protocol::DOMAIN_ASK_PASS => self.askpass.handle(domain, request).await,
            protocol::DOMAIN_SEQ_EDITOR => self.seqeditor.handle(domain, request).await,
            protocol::DOMAIN_EDITOR => self.editor.handle(domain, request).await,
            other => Response::err(format!("domain not allowed: {other}")),
        }
    }
}

/// Socket-service handler for the `cli` domain (the `gud` CLI talks to the
/// app through it). Phase 0: ping + open_repo (forwarded to the frontend as
/// an event). The full command surface grows in Phase 1+.
struct CliHandler {
    opening: Arc<Opening>,
}

impl DomainHandler for CliHandler {
    async fn handle(&self, domain: &str, request: Value) -> Response {
        if domain != protocol::DOMAIN_CLI {
            return Response::err(format!("domain not allowed: {domain}"));
        }
        match request.get("type").and_then(|t| t.as_str()) {
            Some("ping") => Response::ok(json!({ "pong": true })),
            Some("open_repo") => {
                let path = request.get("path").and_then(|p| p.as_str()).unwrap_or_default();
                if path.is_empty() {
                    return Response::err("missing path");
                }
                self.opening.open(path.into());
                Response::ok(json!({ "opened": path }))
            }
            other => Response::err(format!("unsupported request type: {other:?}")),
        }
    }
}

/// The repositories others ask to open: the launch, further starts and the
/// `gud` command.
pub(crate) struct Opening {
    events: Arc<dyn EventSink>,
    /// What waits for an interface; `None` once there is one, which gets events.
    waiting: Mutex<Option<Vec<String>>>,
}

impl Opening {
    pub fn new(events: Arc<dyn EventSink>) -> Self {
        Self { events, waiting: Mutex::new(Some(Vec::new())) }
    }

    fn waiting(&self) -> MutexGuard<'_, Option<Vec<String>>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn open(&self, path: String) {
        if let Some(waiting) = &mut *self.waiting() {
            return waiting.push(path);
        }
        // Not under the lock: the interface may take what waits right away.
        self.events.send(Event::OpenRepo { path });
    }

    fn take(&self) -> Vec<String> {
        self.waiting().take().unwrap_or_default()
    }

    fn wait(&self) {
        self.waiting().get_or_insert_default();
    }
}

impl Core {
    /// Opens repositories somebody outside asks for, in this order.
    pub fn open(&self, targets: Vec<String>) {
        for path in targets {
            self.opening().open(path);
        }
    }

    /// The repositories that were asked for before the interface was there, in
    /// order. Whoever calls this is ready for `OpenRepo`: further ones come as
    /// events.
    pub fn take_pending_open(&self) -> Vec<String> {
        self.opening().take()
    }

    /// The interface went away and will come again, like a page that is loaded
    /// anew. Until it takes them, repositories wait.
    pub fn interface_left(&self) {
        self.opening().wait();
    }

    /// Answers Git's helpers and the `gud` command, for [`start`](Self::start).
    pub fn handler(&self) -> impl DomainHandler {
        AppHandler {
            cli: CliHandler { opening: self.opening().clone() },
            askpass: prompts::AskPassHandler::new(self.events().clone(), self.hub().clone()),
            seqeditor: rebase::SeqEditorHandler::new(self.events().clone(), self.rebase_hub().clone()),
            editor: editor::EditorHandler::new(self.events().clone(), self.editor_hub().clone()),
            running: self.running().clone(),
        }
    }

    /// Helper socket service: announce the ephemeral port
    /// so the `gud` CLI and askpass/seqeditor/editor helpers can find
    /// a running instance. Call it on the core's runtime, before the first
    /// command and once events can arrive.
    pub async fn start(&self, handler: impl DomainHandler) -> Result<(), String> {
        let svc = SocketService::start(handler).await.map_err(|e| e.to_string())?;
        let port = svc.port();
        gud_ipc::portfile::write(port).map_err(|e| e.to_string())?;
        self.listens_on(port);
        let mut ipc = self.ipc().lock().map_err(|e| e.to_string())?;
        *ipc = Some(svc);
        eprintln!("GitGud socket service listening on 127.0.0.1:{port}");
        Ok(())
    }
}
