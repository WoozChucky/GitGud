//! GitGud's interface drawn with GPUI.
//!
//! It shows what `gud-app` knows and does; no rule about Git lives here. What
//! it looks like and how it behaves is that of the web interface in `app/ui`:
//! `docs/native-parity.md` lists what is compared, and
//! `docs/native-differences.md` what differs on purpose.

#![cfg(windows)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::panic)
)]

pub mod accounts;
pub mod alive;
pub mod app;
pub mod assist;
pub mod bridge;
pub mod changes;
mod clipboard;
pub mod code;
pub mod composer;
pub mod dates;
mod fail;
pub mod focus;
pub mod frame;
#[cfg(debug_assertions)]
pub mod gallery;
pub mod graph;
pub mod hosting;
pub mod memory;
pub mod merge;
pub mod overlay;
pub mod problems;
pub mod reflog;
pub mod settings;
pub mod shell;
pub mod sidebar;
pub mod soon;
pub mod spelling;
pub mod start;
pub mod switch;
pub mod terminal;
pub mod texts;
pub mod theme;
pub mod ui;
pub mod window;
