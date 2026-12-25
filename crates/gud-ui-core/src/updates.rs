//! When to look for a new version of GitGud, and what to say about it.

use serde_json::Value;

use crate::{since, t, Label, Millis, Question, Save};

/// The first look, not while everything else starts.
pub const FIRST: Millis = 3_000;
/// How often to call [`Looks::is_time`].
pub const TICK: Millis = 10 * 60_000;
/// Many people leave GitGud open for days.
const WAIT: Millis = 4 * 60 * 60_000;
/// The version the user was told about, whether or not the notice is still
/// there.
const TOLD: &str = "gg.update.told";

/// When there was an answer the last time. After a look without one, the next
/// tick tries again.
#[derive(Debug, Default)]
pub struct Looks(Option<Millis>);

impl Looks {
    pub fn is_time(&self, now: Millis) -> bool {
        self.0.is_none_or(|last| since(last, now) >= WAIT)
    }

    pub fn answered(&mut self, now: Millis) {
        self.0 = Some(now);
    }
}

/// What to remember when the user has to be told about this version; None when
/// they were. `saved` finds what was remembered.
pub fn tell_once(version: &str, saved: impl FnOnce(&str) -> Option<Value>) -> Option<Save> {
    let value = Value::from(version);
    (saved(TOLD).as_ref() != Some(&value)).then(|| Save { key: TOLD.into(), value })
}

/// How much of a download is there. None when the server did not say how much
/// there is.
pub fn percent(received: u64, total: Option<u64>) -> Option<u8> {
    let total = total.filter(|total| *total > 0)?;
    let percent = u128::from(received) * 100 / u128::from(total);
    Some(u8::try_from(percent).unwrap_or(100).min(100))
}

/// The text of the button that starts an update.
pub fn button(version: &str, downloading: Option<u8>) -> Label {
    match downloading {
        Some(percent) => t("settings.general.downloading").with("percent", percent),
        None => t("settings.general.updateAvailableShort").with("version", version),
    }
}

/// Asked once the update is downloaded.
pub fn ready(version: &str) -> Question {
    let title = t("modal.updateReady").with("version", version);
    Question::new(title, t("modal.updateReadyHint")).yes(t("modal.updateInstall"))
}

/// What GitGud says when there is nothing newer.
pub fn is_latest(version: &str) -> Label {
    t("settings.general.updateLatestToast").with("version", version)
}

/// Why an update does not go on.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// It can go on as soon as something else is over.
    Later(Label),
    Failed(Label),
}

pub fn busy() -> Refusal {
    Refusal::Later(t("toasts.updateBusy"))
}

/// What the core means by an error, see `gud_app::updating`.
pub fn refusal(error: &str) -> Refusal {
    match error {
        "busy: git" => return busy(),
        "busy: sign-in" => return Refusal::Later(t("toasts.updateSignIn")),
        "busy: request" => return Refusal::Later(t("toasts.updateRequest")),
        "busy: switch" => return Refusal::Later(t("interface.changing")),
        _ => {}
    }
    let named = error.strip_prefix("update: ").map(|name| name.split_once(": ").unwrap_or((name, "")));
    let Some((name, reason)) = named else { return Refusal::Failed(Label::Plain(error.into())) };
    let because = |label: Label| label.with("reason", reason);
    Refusal::Failed(match name {
        "notPublished" => t("updateError.notPublished"),
        "unreachable" => because(t("updateError.unreachable")),
        "unreadable" => because(t("updateError.unreadable")),
        "noInstaller" => t("updateError.noInstaller"),
        "insecure" => t("updateError.insecure"),
        "stalled" => t("updateError.stalled"),
        "interrupted" => because(t("updateError.interrupted")),
        "tooLarge" => t("updateError.tooLarge"),
        "noProgram" => t("updateError.noProgram"),
        "refused" => because(t("updateError.refused")),
        "notSaved" => because(t("updateError.notSaved")),
        "notStarted" => because(t("updateError.notStarted")),
        "upToDate" => t("updateError.upToDate"),
        "notDownloaded" => t("updateError.notDownloaded"),
        "unsavedText" => t("updateError.unsavedText"),
        _ => Label::Plain(error.into()),
    })
}
