//! Changed files, the files of a commit, and conflicts: what is in the right
//! pane below its head.
//!
//! Each list of files is one stop for Tab. Which line the keyboard is on is in
//! the model ([`files::Hand`]), because a line that is scrolled away does not
//! exist and could not keep the focus.

mod commit;
mod compact;
mod conflicts;
mod files;
mod rows;
mod says;
mod working;

use gpui::App;

pub use commit::CommitView;
pub(crate) use compact::Compact;
pub use conflicts::ConflictsView;
pub(crate) use conflicts::{open_tool, replace};
pub(crate) use says::says;
pub use working::{ChangesView, LEAST_BOTH};

/// Before the first window: the keys of this folder.
pub fn init(_: &mut App) {}
