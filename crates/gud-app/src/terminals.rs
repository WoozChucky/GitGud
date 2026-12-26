//! Embedded terminal (Phase 4 part 2).
//!
//! Sessions live in the core, keyed by an app-assigned id. Each open
//! also spawns an emitter thread that pumps PTY output to the frontend until
//! the shell exits.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use gud_terminal::{Output, PtySession, SpawnOpts};

use crate::{Core, Event};

static NEXT_TERM_ID: AtomicU64 = AtomicU64::new(1);

/// Where a shell starts, and how large it is.
#[derive(Debug, Clone, Default)]
pub struct TerminalOptions {
    pub path: Option<String>,
    pub repo: Option<String>,
    pub cols: u16,
    pub rows: u16,
}

/// What a shell has to say.
#[derive(Clone)]
pub enum TerminalEvent {
    /// A character may be split between two of them.
    Output(Vec<u8>),
    /// The shell ended; nothing follows.
    Exit,
}

impl TerminalEvent {
    /// For an interface that gets all events through its sink.
    pub fn into_event(self, id: &str) -> Event {
        match self {
            Self::Output(data) => Event::TerminalOutput { id: id.to_string(), data },
            Self::Exit => Event::TerminalExit { id: id.to_string() },
        }
    }
}

/// Pump one session's output to the frontend until the shell exits, then
/// tell that it did and drop the session from the map. Runs on a
/// plain std thread (blocking `recv`).
fn spawn_terminal_emitter(
    core: Core,
    mut on_event: impl FnMut(&str, TerminalEvent) + Send + 'static,
    id: String,
    session: Arc<PtySession>,
) {
    thread::spawn(move || {
        loop {
            match session.recv(Duration::from_millis(100)) {
                Some(Output::Data(data)) => on_event(&id, TerminalEvent::Output(data)),
                Some(Output::Eof) => break,
                None => {} // timeout; keep polling until EOF
            }
        }
        on_event(&id, TerminalEvent::Exit);
        if let Ok(mut terms) = core.terms().lock() {
            terms.remove(&id);
        };
    });
}

impl Core {
    fn lookup_term(&self, id: &str) -> Result<Arc<PtySession>, String> {
        let terms = self.terms().lock().map_err(|e| e.to_string())?;
        terms.get(id).map(|(_, session)| Arc::clone(session)).ok_or_else(|| format!("unknown terminal: {id}"))
    }

    /// Starts a shell and returns its id. `on_event` gets that id with
    /// everything the shell says, in order and on a thread of its own, the
    /// first of it perhaps before this returns.
    pub fn terminal_open(
        &self,
        options: TerminalOptions,
        on_event: impl FnMut(&str, TerminalEvent) + Send + 'static,
    ) -> Result<String, String> {
        let TerminalOptions { path, repo, cols, rows } = options;
        // Missing/absent path (or one that no longer exists) → the shell
        // inherits the app's cwd; a stale repo path must not brick the terminal.
        let cwd = path.map(PathBuf::from).filter(|p| p.is_dir());
        // The repo a session belongs to (part 3): explicit `repo`, else
        // the cwd, else a sentinel for "no repo" so close_repo never matches.
        let repo_path = repo.map(PathBuf::from).or_else(|| cwd.clone());
        // User's shell choice from the settings UI (part 4); `None` =
        // gud-terminal auto-detect (WT default profile → installed → ComSpec).
        let shell = {
            let s = self.settings().lock().map_err(|e| e.to_string())?;
            s.ui.terminal_shell.clone()
        };
        let session = PtySession::spawn(SpawnOpts {
            cols: cols.max(2),
            rows: rows.max(2),
            cwd,
            shell,
            ..Default::default()
        })
        .map_err(|e| e.to_string())?;
        let session = Arc::new(session);
        eprintln!("GitGud: terminal session spawned (pid={:?})", session.pid());
        let id = {
            let mut terms = self.terms().lock().map_err(|e| e.to_string())?;
            let id = format!("term-{}", NEXT_TERM_ID.fetch_add(1, Ordering::Relaxed));
            terms.insert(id.clone(), (repo_path.unwrap_or_default(), Arc::clone(&session)));
            id
        };
        spawn_terminal_emitter(self.clone(), on_event, id.clone(), session);
        Ok(id)
    }

    /// Two writes arrive in the order of the calls, so an interface makes them
    /// one after the other, never in tasks of their own.
    pub fn terminal_write(&self, id: &str, data: &[u8]) -> Result<(), String> {
        // Lock dropped before the (potentially blocking) pipe write.
        let session = self.lookup_term(id)?;
        session.send(data).map_err(|e| e.to_string())
    }

    pub fn terminal_resize(&self, id: &str, cols: u16, rows: u16) -> Result<(), String> {
        let session = self.lookup_term(id)?;
        session.resize(cols.max(2), rows.max(2)).map_err(|e| e.to_string())
    }

    pub fn terminal_close(&self, id: &str) -> Result<(), String> {
        let session = {
            let mut terms = self.terms().lock().map_err(|e| e.to_string())?;
            terms.remove(id).map(|(_, session)| session)
        };
        // Idempotent: unknown/already-gone ids are a no-op. A live session is
        // killed here; its emitter thread then sees EOF, says
        // `Exit` and re-removes (no-op) from the map on its own.
        if let Some(session) = session {
            session.kill().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Whether a program runs in one of the shells: a build, a server, an editor.
    pub fn terminals_at_work(&self) -> bool {
        let shells: Vec<_> = match self.terms().lock() {
            Ok(terms) => terms.values().filter_map(|(_, session)| session.pid()).collect(),
            Err(_) => return false,
        };
        gud_terminal::have_programs(&shells)
    }
}
