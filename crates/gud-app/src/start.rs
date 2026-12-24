//! From the first moment of a running GitGud to its last: the socket Git's
//! helpers and the `gud` command talk to, what a launch asks to open, and
//! the end.

use std::sync::Arc;

use gud_ipc::{protocol, DomainHandler, Response, SocketService};
use serde_json::{json, Value};

use crate::run::{RunningKind, RunningList};
use crate::{editor, prompts, rebase, uri, Core, Event, EventSink};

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
    events: Arc<dyn EventSink>,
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
                self.events.send(Event::OpenRepo { path: path.into() });
                Response::ok(json!({ "opened": path }))
            }
            other => Response::err(format!("unsupported request type: {other:?}")),
        }
    }
}

/// The repositories launch arguments ask for. Anything else is only logged.
fn open_targets(args: impl IntoIterator<Item = String>) -> impl Iterator<Item = String> {
    args.into_iter().filter_map(|arg| match uri::resolve_open_target(&arg) {
        Ok(path) => Some(path),
        Err(reason) => {
            eprintln!("GitGud: ignoring launch argument: {reason}");
            None
        }
    })
}

impl Core {
    // First launch with a `gitgud://…` URI or plain repo path: the
    // single-instance plugin only forwards
    // *second*-instance argv, so resolve our own here and let the
    // frontend pull it once at boot (no event-timing race).
    pub fn open_at_start(&self, args: impl IntoIterator<Item = String>) -> Result<(), String> {
        let pending = open_targets(args).next();
        if let Some(path) = &pending {
            eprintln!("GitGud: launch argument opens repo {path}");
        }
        *self.pending_open().lock().map_err(|e| e.to_string())? = pending;
        Ok(())
    }

    /// Second instance: opens what its arguments ask for in this one. The
    /// frontend is loaded by now, so events reach its listeners
    /// (unlike the first-launch path, which uses `pending_open`).
    pub fn open_for_second_start(&self, args: impl IntoIterator<Item = String>) {
        for path in open_targets(args) {
            self.events().send(Event::OpenRepo { path });
        }
    }

    /// Answers Git's helpers and the `gud` command, for [`start`](Self::start).
    pub fn handler(&self) -> impl DomainHandler {
        AppHandler {
            cli: CliHandler { events: self.events().clone() },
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

    /// Writes what is remembered and lets go of what would outlive GitGud: the
    /// port file and the shells. Waits for nothing else, so Git goes on with
    /// what it is doing, and may run twice. Work given to
    /// [`run_ordered`](Self::run_ordered), such as saving a setting, is not
    /// waited for either: an interface first waits for the last of it.
    pub fn shutdown(&self) {
        let _ = self.save_ui_state(); // too late to ask anybody
        if let Ok(mut ipc) = self.ipc().lock() {
            *ipc = None; // stops listening
        }
        gud_ipc::portfile::clear();
        // Kill live terminals so no shell process outlives the app.
        if let Ok(mut terms) = self.terms().lock() {
            for (_, session) in terms.values() {
                let _ = session.kill();
            }
            terms.clear();
        }
    }
}
