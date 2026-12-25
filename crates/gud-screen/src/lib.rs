//! gud-screen: everything about a terminal that needs no window.
//!
//! [`Screen`] runs a shell, keeps what it prints and hands out what is visible
//! as a [`Snapshot`]. It turns keys, mouse and pasted text into what programs
//! expect. An interface only draws snapshots and passes events on; none of the
//! calls waits for the shell.
//!
//! The rules are those of xterm.js, which the web interface uses, so that both
//! behave alike. `tests/xterm.rs` compares them; the differences that are on
//! purpose are listed in `tests/reference/README.md`.
//!
//! What a shell prints is not trusted: it may come from a repository or from
//! another computer. All of it is limited in size, and none of it reaches the
//! clipboard, the window title or a link that is not http or https.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::indexing_slicing))]

mod colour;
mod copy;
mod emulator;
mod keys;
mod mouse;
mod paste;
mod resize;
mod screen;
mod select;
mod snapshot;
mod strings;
mod threads;

#[cfg(test)]
extern crate self as gud_screen; // as in `tests/shells`, which is used here too
#[cfg(test)]
mod tests;

pub use colour::{Rgb, Theme};
pub use keys::{encode, shortcut, Code, Key, Shortcut};
pub use mouse::{drag_scroll, Action, Button, Modifiers, Mouse, Scroll};
pub use paste::{prepare_paste, Paste};
pub use screen::{Ended, Screen, Size, SpawnOptions};
pub use select::{Select, Spot};
pub use snapshot::{
    Attributes, Cell, Cursor, Link, Modes, More, Row, Selected, Shape, Snapshot, Underline, Width,
};
