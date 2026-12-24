//! What GitGud does, whichever interface shows it. An interface calls into
//! this crate and hears from it through an [`EventSink`]; nothing here knows
//! Tauri, a web page or a window.

pub mod core;
pub mod editor;
pub mod events;
pub mod problems;
pub mod prompts;
pub mod rebase;
pub mod uri;

pub use crate::core::{Core, CoreOptions};
pub use events::{Event, EventSink};
