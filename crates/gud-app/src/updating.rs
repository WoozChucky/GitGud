//! Updates, for whichever interface asks. Finding, verifying and starting them
//! is up to `gud-update`; here it is said when one may end GitGud.

use std::ffi::OsString;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use gud_update::{Ready, UpdateError, Updater};
use serde::Serialize;

use crate::{Core, Event, Running, RunningKind};

/// What an interface gets to hear where it is not `gud-update` that refuses;
/// see [`for_interface`].
const UP_TO_DATE: &str = "update: upToDate";
const NOT_DOWNLOADED: &str = "update: notDownloaded";
const UNSAVED_TEXT: &str = "update: unsavedText";

const RELEASES: &str = "https://github.com/WoozChucky/GitGud/releases";

/// See [`Core::use_updater`].
#[cfg(feature = "test-feed")]
pub type Pretend = fn(UpdateInfo) -> UpdateInfo;

pub(crate) struct Updates {
    updater: Updater,
    /// What GitGud was started with. The new version gets it too.
    args: Vec<OsString>,
    /// Downloaded and verified; waits for the user's go.
    ready: Mutex<Option<Ready>>,
    /// See [`Core::use_updater`].
    #[cfg(feature = "test-feed")]
    pretended: std::sync::OnceLock<(Updater, Pretend)>,
}

impl Updates {
    pub fn new(version: &str, args: Vec<OsString>) -> Self {
        Self {
            updater: Updater::new(version),
            args,
            ready: Mutex::default(),
            #[cfg(feature = "test-feed")]
            pretended: Default::default(),
        }
    }

    fn updater(&self) -> &Updater {
        #[cfg(feature = "test-feed")]
        if let Some((updater, _)) = self.pretended.get() {
            return updater;
        }
        &self.updater
    }

    fn ready(&self) -> MutexGuard<'_, Option<Ready>> {
        self.ready.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Clears away the installers of earlier updates, in the background. For the
/// start of a program, not of a test.
pub fn clear_leftovers() {
    std::thread::spawn(gud_update::remove_leftovers);
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UpdateInfo {
    /// Version this build reports itself as.
    pub current: String,
    /// The newer version, when there is one.
    pub latest: Option<String>,
    /// Its release page.
    pub url: Option<String>,
    /// Only an installed copy can replace itself; others open the page.
    pub installable: bool,
}

fn release_page(version: &str) -> String {
    format!("{RELEASES}/tag/v{version}")
}

/// The installer leaves its uninstaller next to the program. `folder` is empty
/// when nobody knows where that is.
fn is_installed(folder: &Path) -> bool {
    folder.is_absolute() && folder.join("uninstall.exe").is_file()
}

impl Core {
    pub async fn check_for_updates(&self) -> Result<UpdateInfo, String> {
        let offer = self.updates().updater().check().await.map_err(for_interface)?;
        let info = UpdateInfo {
            current: self.version().to_string(),
            url: offer.as_ref().map(|offer| release_page(&offer.version)),
            latest: offer.map(|offer| offer.version),
            installable: is_installed(self.helpers()),
        };
        #[cfg(feature = "test-feed")]
        let info = self.updates().pretended.get().map_or(info.clone(), |(_, pretend)| pretend(info));
        Ok(info)
    }

    /// Downloads the newest version and keeps it for
    /// [`install_update`](Self::install_update). Sends `UpdateProgress` on the
    /// way and returns the version.
    pub async fn download_update(&self) -> Result<String, String> {
        let updates = self.updates();
        let offer = updates.updater().check().await.map_err(for_interface)?;
        let offer = offer.ok_or(UP_TO_DATE)?;
        let mut told = 0;
        let progress = |received, total: Option<u64>| {
            // A step of one percent is as fine as anybody sees.
            if received - told >= total.map_or(1 << 20, |total| total / 100) {
                told = received;
                self.events().send(Event::UpdateProgress { received, total });
            }
        };
        let ready = updates.updater().download(&offer, progress).await.map_err(for_interface)?;
        *updates.ready() = Some(ready);
        Ok(offer.version)
    }

    /// Starts the installer, which opens the new version. After that GitGud is
    /// shut down and has to end at once. After an error it goes on as before.
    /// `leave` makes further starts wait for the new version.
    ///
    /// Nothing may be started between this and the end, so call it where the
    /// user could do that, and not from another thread.
    pub fn install_update(&self, leave: impl FnOnce()) -> Result<(), String> {
        let updates = self.updates();
        let mut ready = updates.ready();
        let update = ready.as_ref().ok_or(NOT_DOWNLOADED)?;
        // The installer may end this process at once.
        let save = || self.save_all().map_err(|_| UNSAVED_TEXT.into());
        let start = || update.start(&updates.args).map_err(for_interface);
        hand_over(&self.busy(), save, start, leave, || self.shutdown())?;
        *ready = None; // a second click must not start a second one
        Ok(())
    }

    /// Stands in for the feed of the releases. `pretend` may change what is
    /// known about a version, where a test cannot have it as it is.
    #[cfg(feature = "test-feed")]
    pub fn use_updater(&self, updater: Updater, pretend: Pretend) {
        assert!(self.updates().pretended.set((updater, pretend)).is_ok(), "there is one already");
    }

    /// Stands in for a download.
    #[cfg(feature = "test-feed")]
    pub fn use_update(&self, ready: Ready) {
        *self.updates().ready() = Some(ready);
    }
}

/// What an interface gets to hear: a name it has a text for in each language, under
/// `updateError`, and the technical reason, if there is one.
fn for_interface(error: UpdateError) -> String {
    use UpdateError::*;
    let (name, reason) = match error {
        NotPublished => ("notPublished", None),
        Unreachable(reason) => ("unreachable", Some(reason)),
        Unreadable(reason) => ("unreadable", Some(reason)),
        NoInstaller => ("noInstaller", None),
        Insecure => ("insecure", None),
        Stalled => ("stalled", None),
        Interrupted(reason) => ("interrupted", Some(reason)),
        TooLarge => ("tooLarge", None),
        NoProgram => ("noProgram", None),
        Refused(reason) => ("refused", Some(reason.to_string())),
        NotSaved(reason) => ("notSaved", Some(reason.to_string())),
        NotStarted(reason) => ("notStarted", Some(reason)),
    };
    let reason = reason.map(|reason| format!(": {reason}")).unwrap_or_default();
    format!("update: {name}{reason}")
}

/// Everything goes on as before unless the installer runs.
fn hand_over(
    busy: &[Running],
    save: impl FnOnce() -> Result<(), String>,
    start: impl FnOnce() -> Result<(), String>,
    leave: impl FnOnce(),
    shutdown: impl FnOnce(),
) -> Result<(), String> {
    if let Some(reason) = refusal(busy) {
        return Err(reason.into());
    }
    save()?;
    start()?;
    // At once: nobody will see any more what another start asks for.
    leave();
    shutdown();
    Ok(())
}

/// Why GitGud cannot end now. The interfaces know these words, and have a text
/// for them in each language.
fn refusal(busy: &[Running]) -> Option<&'static str> {
    if busy.iter().any(|running| running.kind != RunningKind::SignIn) {
        return Some("busy: git");
    }
    (!busy.is_empty()).then_some("busy: sign-in")
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::time::Instant;

    use super::*;

    #[test]
    fn release_pages_are_named_after_the_tag() {
        assert_eq!(release_page("1.2.3"), "https://github.com/WoozChucky/GitGud/releases/tag/v1.2.3");
    }

    /// Both interfaces have the texts, `gud-update` the same in English.
    #[test]
    fn there_is_a_text_for_everything_that_goes_wrong() {
        use UpdateError::*;
        let page: serde_json::Value =
            serde_json::from_str(include_str!("../../../app/ui/i18n/en.json")).unwrap();
        let texts = page["updateError"].as_object().unwrap();
        let why = || "a: b".to_string();
        let errors = [
            NotPublished,
            Unreachable(why()),
            Unreadable(why()),
            NoInstaller,
            Insecure,
            Stalled,
            Interrupted(why()),
            TooLarge,
            NoProgram,
            Refused(gud_update::Refused::Signature(why())),
            NotSaved(std::io::Error::other(why())),
            NotStarted(why()),
        ];
        let own = [UP_TO_DATE, NOT_DOWNLOADED, UNSAVED_TEXT];
        assert_eq!(errors.len() + own.len(), texts.len());
        for answer in own {
            assert!(texts[answer.strip_prefix("update: ").unwrap()].is_string(), "{answer}");
        }
        for error in errors {
            let text = error.to_string();
            let sent = for_interface(error);
            let sent = sent.strip_prefix("update: ").unwrap();
            let (code, reason) = sent.split_once(": ").unwrap_or((sent, "none"));
            let shown = texts[code].as_str().unwrap().replace("{reason}", reason);
            assert_eq!(shown, text);
        }
    }

    #[test]
    fn a_build_from_source_does_not_count_as_installed() {
        let folder = tempfile::tempdir().unwrap();
        assert!(!is_installed(folder.path()));
        std::fs::write(folder.path().join("uninstall.exe"), "").unwrap();
        assert!(is_installed(folder.path()));
        assert!(!is_installed(Path::new("")));
    }

    /// The updater compares these, and the release workflow checks the tag.
    #[test]
    fn the_version_is_a_plain_one() {
        let parts: Vec<_> = env!("CARGO_PKG_VERSION").split('.').map(str::parse::<u64>).collect();
        assert!(parts.len() == 3 && parts.iter().all(Result::is_ok));
    }

    /// What happens to GitGud, in order, and the answer.
    fn handing_over(
        busy: &[RunningKind],
        saved: Result<(), String>,
        started: Result<(), String>,
    ) -> (Vec<&'static str>, Result<(), String>) {
        let running = |kind: &RunningKind| Running { kind: *kind, repository: None, since: Instant::now() };
        let busy: Vec<_> = busy.iter().map(running).collect();
        let steps = RefCell::default();
        let step = |name| RefCell::<Vec<_>>::borrow_mut(&steps).push(name);
        let save = || {
            step("save");
            saved
        };
        let start = || {
            step("start");
            started
        };
        let result = hand_over(&busy, save, start, || step("leave"), || step("shutdown"));
        (steps.take(), result)
    }

    #[test]
    fn the_installer_runs_before_anything_is_shut_down() {
        let steps = vec!["save", "start", "leave", "shutdown"];
        assert_eq!(handing_over(&[], Ok(()), Ok(())), (steps, Ok(())));
    }

    #[test]
    fn nothing_is_shut_down_when_the_installer_does_not_start() {
        let blocked = Err("The installer could not be started: blocked".to_string());
        assert_eq!(handing_over(&[], Ok(()), blocked.clone()), (vec!["save", "start"], blocked));
    }

    #[test]
    fn no_installer_starts_while_a_text_cannot_be_saved() {
        let unsaved = Err("ui-state.json could not be saved: disk full".to_string());
        assert_eq!(handing_over(&[], unsaved.clone(), Ok(())), (vec!["save"], unsaved));
    }

    #[test]
    fn nothing_starts_while_something_would_be_cut_off() {
        use RunningKind::*;
        for kind in [Change, Remote, BackgroundFetch, Clone, Prompt] {
            assert_eq!(handing_over(&[SignIn, kind], Ok(()), Ok(())), (vec![], Err("busy: git".into())));
        }
        assert_eq!(handing_over(&[SignIn], Ok(()), Ok(())), (vec![], Err("busy: sign-in".into())));
    }
}
