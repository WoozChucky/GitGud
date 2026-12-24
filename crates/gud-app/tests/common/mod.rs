//! A core to test with: settings in a folder of their own, secrets in memory,
//! and events that can be looked at.
#![allow(dead_code)] // no test file needs all of it

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once};

use gud_app::{Core, CoreOptions, Event, EventSink};

/// Keeps what it is sent.
#[derive(Default)]
pub struct Events(pub Mutex<Vec<Event>>);

impl EventSink for Events {
    fn send(&self, event: Event) {
        self.0.lock().unwrap().push(event);
    }
}

/// The settings folder all tests of one file share. Empty at the start. Call
/// it before anything that reads settings; `core` does.
pub fn config() -> PathBuf {
    static START: Once = Once::new();
    // `state::common` for tests/state.rs
    let name = module_path!().split("::").next().unwrap();
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("gud-app-{name}"));
    START.call_once(|| {
        gud_store::credentials::use_memory();
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::env::set_var("GUD_CONFIG_DIR", &folder);
    });
    folder
}

/// Starts from the settings that are in `config` by now. Has no helpers, so
/// Git cannot ask for anything. Needs a tokio runtime.
pub fn core() -> (Core, Arc<Events>) {
    core_on(tokio::runtime::Handle::current(), PathBuf::new())
}

/// The same, on a runtime of its own and with a folder for helpers.
pub fn core_on(runtime: tokio::runtime::Handle, helpers: PathBuf) -> (Core, Arc<Events>) {
    config();
    let events = Arc::new(Events::default());
    let core = Core::new(CoreOptions { events: events.clone(), runtime, helpers, version: "1.2.3" });
    (core, events)
}
