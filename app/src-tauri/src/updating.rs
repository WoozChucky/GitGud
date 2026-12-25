//! Updates, as the page asks for them. Finding, verifying and starting them is
//! up to `gud-update`.

use std::ffi::OsString;
use std::sync::Mutex;

use gud_app::{Core, Event, EventSink, Running, RunningKind};
use gud_update::{Ready, UpdateError, Updater};
use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime};

/// What the page gets to hear where it is not `gud-update` that refuses; see
/// [`for_page`].
const UP_TO_DATE: &str = "update: upToDate";
const NOT_DOWNLOADED: &str = "update: notDownloaded";
const UNSAVED_TEXT: &str = "update: unsavedText";

const RELEASES: &str = "https://github.com/WoozChucky/GitGud/releases";

pub struct Updates {
    updater: Updater,
    /// What GitGud was started with. The new version gets it too.
    args: Vec<OsString>,
    /// Downloaded and verified; waits for the user's go.
    ready: Mutex<Option<Ready>>,
}

impl Updates {
    /// Also clears away the installers of earlier updates. `args` are without
    /// the program, and without what was meant for this start only.
    pub fn start(args: Vec<OsString>) -> Self {
        std::thread::spawn(gud_update::remove_leftovers);
        Self { updater: Updater::new(env!("CARGO_PKG_VERSION")), args, ready: Mutex::default() }
    }
}

#[derive(Debug, Clone, Serialize)]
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

/// The installer leaves its uninstaller next to the program.
fn is_installed() -> bool {
    std::env::current_exe().is_ok_and(|exe| exe.with_file_name("uninstall.exe").is_file())
}

pub async fn check(updates: &Updates) -> Result<UpdateInfo, String> {
    let offer = updates.updater.check().await.map_err(for_page)?;
    Ok(UpdateInfo {
        current: env!("CARGO_PKG_VERSION").to_string(),
        url: offer.as_ref().map(|offer| release_page(&offer.version)),
        latest: offer.map(|offer| offer.version),
        installable: is_installed(),
    })
}

/// Downloads the newest version and keeps it for [`install`]. Reports
/// `update-progress` on the way and returns the version.
pub async fn download(updates: &Updates, events: &dyn EventSink) -> Result<String, String> {
    let offer = updates.updater.check().await.map_err(for_page)?;
    let offer = offer.ok_or(UP_TO_DATE)?;
    let mut told = 0;
    let progress = |received, total: Option<u64>| {
        // A step of one percent is as fine as anybody sees.
        if received - told >= total.map_or(1 << 20, |total| total / 100) {
            told = received;
            events.send(Event::UpdateProgress { received, total });
        }
    };
    let ready = updates.updater.download(&offer, progress).await.map_err(for_page)?;
    *updates.ready.lock().map_err(|e| e.to_string())? = Some(ready);
    Ok(offer.version)
}

/// Starts the installer and ends GitGud. The installer opens the new version.
/// `leave` makes further starts wait for that.
pub fn install<R: Runtime>(
    app: &AppHandle<R>,
    core: &Core,
    updates: &Updates,
    leave: impl FnOnce(),
) -> Result<(), String> {
    let mut ready = updates.ready.lock().map_err(|e| e.to_string())?;
    let update = ready.as_ref().ok_or(NOT_DOWNLOADED)?;
    // The installer may end this process at once.
    let save = || core.save_all().map_err(|_| UNSAVED_TEXT.into());
    let start = || update.start(&updates.args).map_err(for_page);
    hand_over(&core.busy(), save, start, leave, || core.shutdown())?;
    *ready = None; // a second click must not start a second one
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.close(); // which saves where it was
    }
    app.exit(0);
    Ok(())
}

/// What the page gets to hear: a name it has a text for in each language, under
/// `updateError`, and the technical reason, if there is one.
fn for_page(error: UpdateError) -> String {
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

/// Why GitGud cannot end now. The page knows these words and has a text for
/// them in each language.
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

    /// The page has the texts, `gud-update` the same in English.
    #[test]
    fn the_page_has_a_text_for_everything_that_goes_wrong() {
        use UpdateError::*;
        let page: serde_json::Value = serde_json::from_str(include_str!("../../ui/i18n/en.json")).unwrap();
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
            let sent = for_page(error);
            let sent = sent.strip_prefix("update: ").unwrap();
            let (code, reason) = sent.split_once(": ").unwrap_or((sent, "none"));
            let shown = texts[code].as_str().unwrap().replace("{reason}", reason);
            assert_eq!(shown, text);
        }
    }

    #[test]
    fn a_build_from_source_does_not_count_as_installed() {
        assert!(!is_installed());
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

    /// The same with the real parts. Nothing would start, even by mistake: the
    /// installer is no program.
    #[test]
    fn a_text_that_cannot_be_saved_stops_the_update() {
        struct Nobody;
        impl EventSink for Nobody {
            fn send(&self, _: Event) {}
        }
        let folder = tempfile::tempdir().unwrap();
        // Nobody can write a file that is a folder.
        std::fs::create_dir(folder.path().join("ui-state.json")).unwrap();
        std::env::set_var("GUD_CONFIG_DIR", folder.path());
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let core = Core::new(gud_app::CoreOptions {
            events: std::sync::Arc::new(Nobody),
            runtime: runtime.handle().clone(),
            helpers: Default::default(),
            version: "1.2.3",
            interface: gud_app::lifecycle::interface::Interface::Web,
        });
        let app = tauri::test::mock_app();
        let updates = Updates {
            updater: Updater::new("1.2.3"),
            args: Vec::new(),
            ready: Mutex::new(Some(Ready::unverified("1.2.4", b"no program".to_vec()))),
        };
        let install = || install(app.handle(), &core, &updates, || panic!("GitGud must stay"));
        let draft = serde_json::json!({ "summary": "half done" });
        core.ui_state_set("gg.draft.C:\\a".into(), draft).unwrap();
        assert_eq!(install(), Err(UNSAVED_TEXT.into()));
        core.ui_state_set("gg.draft.C:\\a".into(), serde_json::Value::Null).unwrap();
        let next = install().unwrap_err();
        assert!(next.starts_with("update: notStarted"), "{next}");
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
