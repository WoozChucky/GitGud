//! Changing from the native interface to the other one.

use crate::updates::Refusal;
use crate::{t, Label};

pub fn busy() -> Refusal {
    Refusal::Later(t("interface.busy"))
}

/// What the core means by an error, see `gud_app::lifecycle::handover`.
pub fn refusal(error: &str) -> Refusal {
    match error {
        "busy: git" => busy(),
        "busy: sign-in" => Refusal::Later(t("interface.signIn")),
        "busy: request" => Refusal::Later(t("interface.request")),
        "busy: switch" => Refusal::Later(t("interface.changing")),
        "interface: unsavedText" => Refusal::Failed(t("interface.unsaved")),
        _ => Refusal::Failed(match error.strip_prefix("interface: failed: ") {
            Some(reason) => t("interface.webFailed").with("reason", reason),
            None => Label::Plain(error.into()),
        }),
    }
}
