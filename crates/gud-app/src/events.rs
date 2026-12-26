//! What an interface is told without asking.

use std::time::Instant;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::{json, Value};

use crate::editor::MessageInfo;
use crate::prompts::PromptInfo;
use crate::rebase::TodoInfo;

/// Names and payloads are what the web interface listens for.
#[derive(Clone)]
pub enum Event {
    /// Files of an open repository changed; `path` as `open_repo` returned it.
    /// With `only_files`, `repo_files` has all that can be another now. Who began
    /// to read after `last` has seen it.
    FsChanged { path: String, only_files: bool, last: Instant },
    /// The `gud` command or a second start asks to open a repository.
    OpenRepo { path: String },
    /// Git needs a user name, a password or a passphrase.
    Prompt(PromptInfo),
    /// Git waits for the list of an interactive rebase.
    RebaseTodo(TodoInfo),
    /// Git waits for a commit message.
    EditorMessage(MessageInfo),
    /// Nobody waits for the answer to the last question with this session id
    /// any more: its time ran out, git ended, or git's helper did.
    PromptGone { session_id: String },
    /// `id` is the one the interface gave the clone.
    CloneProgress { id: String, line: String, percent: Option<u8> },
    /// The page to sign in at, and the code it asks for.
    SignIn { provider: String, url: String, code: Option<String> },
    /// What a shell printed. A character may be split between two of them.
    TerminalOutput { id: String, data: Vec<u8> },
    /// A shell ended; nothing follows for this `id`.
    TerminalExit { id: String },
    /// A settings file was damaged. `take_damaged_settings` says which, and
    /// where its copy is.
    SettingsDamaged,
    /// Another program changed servers, accounts or AI providers of the active
    /// profile. What an interface shows of them has to be asked for again.
    AccountsChanged,
    /// Bytes of an update.
    UpdateProgress { received: u64, total: Option<u64> },
}

/// Only the name, so that no log ever shows a sign-in code, a commit message
/// or what is in a terminal.
impl std::fmt::Debug for Event {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Event({})", self.name())
    }
}

impl Event {
    pub fn name(&self) -> &'static str {
        match self {
            Self::FsChanged { .. } => "gud://fs-changed",
            Self::OpenRepo { .. } => "cli://open-repo",
            Self::Prompt(_) => "gud://prompt",
            Self::RebaseTodo(_) => "gud://rebase-todo",
            Self::EditorMessage(_) => "gud://editor-message",
            Self::PromptGone { .. } => "gud://prompt-gone",
            Self::CloneProgress { .. } => "gud://clone-progress",
            Self::SignIn { .. } => "gud://sign-in",
            Self::TerminalOutput { .. } => "gud://terminal-output",
            Self::TerminalExit { .. } => "gud://terminal-exit",
            Self::SettingsDamaged => "gud://settings-damaged",
            Self::AccountsChanged => "gud://accounts-changed",
            Self::UpdateProgress { .. } => "update-progress",
        }
    }

    /// As JSON, for an interface that is not written in Rust. Terminal output
    /// is base64, because it need not be whole characters.
    pub fn payload(&self) -> Value {
        match self {
            // `ago` is in milliseconds, as there is no clock both sides have.
            Self::FsChanged { path, only_files, last } => json!({
                "path": path, "only_files": only_files, "ago": last.elapsed().as_millis() as u64
            }),
            Self::OpenRepo { path } => json!({ "path": path }),
            Self::Prompt(info) => serde_json::to_value(info).unwrap_or_default(),
            Self::RebaseTodo(info) => serde_json::to_value(info).unwrap_or_default(),
            Self::EditorMessage(info) => serde_json::to_value(info).unwrap_or_default(),
            Self::PromptGone { session_id } => json!({ "session_id": session_id }),
            Self::CloneProgress { id, line, percent } => {
                json!({ "id": id, "line": line, "percent": percent })
            }
            Self::SignIn { provider, url, code } => {
                json!({ "provider": provider, "url": url, "code": code })
            }
            Self::TerminalOutput { id, data } => json!({ "id": id, "data": STANDARD.encode(data) }),
            Self::TerminalExit { id } => json!({ "id": id }),
            Self::SettingsDamaged | Self::AccountsChanged => json!({}),
            Self::UpdateProgress { received, total } => json!({ "received": received, "total": total }),
        }
    }
}

/// Where events go: the one connection from the core to an interface.
///
/// Rules for whoever sends:
///
/// 1. Never send while holding a lock of the core: the interface may call
///    back into it.
/// 2. Events from one source (one shell, one clone) are sent from one thread,
///    in order; a question and its `PromptGone` too. Nothing is promised
///    between two sources, nor between an event and the answer of a command.
/// 3. Register before sending: what an event is about exists when it arrives,
///    so that a prompt can be answered at once.
///
/// Rules for a sink:
///
/// 1. `send` may be called from any thread, returns at once and never fails.
/// 2. `Prompt`, `RebaseTodo`, `EditorMessage`, `PromptGone`, `OpenRepo`,
///    `TerminalOutput` and `TerminalExit` are never dropped or merged. Of
///    `CloneProgress` with the same id, of `UpdateProgress`, of
///    `SettingsDamaged` and of `AccountsChanged`, the latest is enough. Two `FsChanged` with the same
///    path are one with the later `last`, and `only_files` if both are.
/// 3. The prompts of one git command share their session id. A second one with
///    a known id is a new question, not a repetition.
pub trait EventSink: Send + Sync + 'static {
    fn send(&self, event: Event);
}
