//! What the native interface decides, without a window: which tab comes next,
//! what a menu offers, when to look for news. Nothing here draws, reads a file
//! or waits. Time comes in as an argument, in milliseconds since 1970, and
//! whatever should outlive GitGud goes out as a [`Save`].
//!
//! The rules are those of `app/ui/app`. Where they differ on purpose,
//! `docs/native-differences.md` says so.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::panic)]

pub mod blocks;
pub mod changes;
pub mod composer;
pub mod create_pull;
pub mod drafts;
pub mod history;
pub mod hosting;
pub mod interfaces;
mod label;
pub mod links;
pub mod menus;
pub mod news;
pub mod notices;
pub mod repo;
pub mod stopped;
pub mod sync;
pub mod tabs;
pub mod trackers;
pub mod updates;

pub use label::{t, Label};

/// Milliseconds since 1970, as the clock of the computer has them. A clock can
/// be set back, so use [`since`] to compare two.
pub type Millis = i64;

/// How long ago `then` was. A time that has not come yet means that the clock
/// was set back. It counts as long ago, or whatever waits for it would wait
/// until the clock is there again.
pub fn since(then: Millis, now: Millis) -> Millis {
    if then > now {
        Millis::MAX
    } else {
        now.saturating_sub(then)
    }
}

/// Something to remember, for `Core::ui_state_set`. A null value forgets it.
#[must_use = "it is only remembered once the core has it"]
#[derive(Clone, PartialEq)]
pub struct Save {
    pub key: String,
    pub value: serde_json::Value,
}

/// Neither the key, which can contain a path, nor the value, which can be a
/// text somebody typed.
impl std::fmt::Debug for Save {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Save(…)")
    }
}

/// Something to ask before going on. `title` and `message` for the dialog,
/// whose other button says Cancel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub title: Label,
    pub message: Label,
    /// What the button says that goes on; None for the usual OK.
    pub yes: Option<Label>,
    /// Something is lost: the button is red.
    pub danger: bool,
}

impl Question {
    pub(crate) fn new(title: Label, message: Label) -> Self {
        Question { title, message, yes: None, danger: false }
    }

    pub(crate) fn yes(self, yes: Label) -> Self {
        Question { yes: Some(yes), ..self }
    }

    pub(crate) fn danger(self, yes: Label) -> Self {
        Question { danger: true, ..self.yes(yes) }
    }
}
