//! The program itself, as `gitgud.exe` finds it beside itself.

use std::path::Path;
use std::sync::Arc;

use gud_app::lifecycle::interface::{Interface, InterfaceState, OfferAnswer};
use gud_app::{Core, CoreOptions, Event, EventSink};
use tokio::runtime::Handle;

const PROGRAM: &str = env!("CARGO_BIN_EXE_gitgud-native");
const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Nobody;

impl EventSink for Nobody {
    fn send(&self, _: Event) {}
}

/// The web interface of `version`, which looks around in `folder`.
fn web(folder: &Path, version: &'static str) -> Core {
    Core::new(CoreOptions {
        events: Arc::new(Nobody),
        runtime: Handle::current(),
        helpers: folder.into(),
        version,
        interface: Interface::Web,
        opened: Vec::new(),
    })
}

async fn state(folder: &Path, version: &'static str) -> InterfaceState {
    web(folder, version).interface_state().await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_native_program_is_offered_when_it_fits() {
    let (config, folder) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::env::set_var("GUD_CONFIG_DIR", config.path());
    let (folder, file) = (folder.path(), folder.path().join("gitgud-native.exe"));
    assert!(!state(folder, VERSION).await.installed);

    let whole = std::fs::read(PROGRAM).unwrap();
    std::fs::write(&file, &whole).unwrap();
    let now = state(folder, VERSION).await;
    assert!(now.installed && now.offer, "{now:?}");
    assert!(!state(folder, "0.0.1").await.installed, "it is of another version");

    std::fs::write(&file, &whole[..whole.len() - 1]).unwrap();
    assert!(!state(folder, VERSION).await.installed, "its end is missing");
    std::fs::write(&file, &whole).unwrap();

    // The answer holds, also for the next start.
    let core = web(folder, VERSION);
    core.answer_offer(OfferAnswer::Declined).unwrap();
    assert!(!core.interface_state().await.unwrap().offer);
    core.save_ui_state().unwrap();
    assert!(!state(folder, VERSION).await.offer);
}
