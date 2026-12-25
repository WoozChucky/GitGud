//! What GitGud does, whichever interface shows it. An interface calls into
//! this crate and hears from it through an [`EventSink`]; nothing here knows
//! Tauri, a web page or a window.

pub mod account;
pub mod addresses;
pub mod ai;
pub mod branches;
pub mod commits;
pub mod conflicts;
pub mod core;
pub mod diffs;
pub mod editor;
pub mod events;
pub mod external;
pub mod hosting;
pub mod lifecycle;
pub mod links;
pub mod operations;
pub mod placement;
pub mod problems;
pub mod profiles;
pub mod prompts;
pub mod pulls;
pub mod rebase;
pub mod remotes;
pub mod repos;
pub mod run;
pub mod settings;
pub mod sign_in;
pub mod start;
pub mod stashes;
pub mod terminals;
pub mod trackers;
pub mod ui_state;
pub mod updating;
mod waiting;
pub mod worktrees;

pub use crate::account::ProfileId;
pub use crate::addresses::Addresses;
pub use crate::core::{Core, CoreOptions};
pub use events::{Event, EventSink};
pub use gud_http::{is_same_address, is_same_server, without, ADDRESS_WITH_LOGIN};
pub use run::{CoreTask, Running, RunningKind};
pub use terminals::{TerminalEvent, TerminalOptions};
