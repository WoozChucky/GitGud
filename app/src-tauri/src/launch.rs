//! `gitgud.exe` is what shortcuts, links and the installer start, so it decides
//! which interface opens.

use std::path::{Path, PathBuf};

use gud_app::lifecycle::handover::{self, exit, Incoming, Ready};
use gud_app::lifecycle::instance::Instance;
use gud_app::lifecycle::interface::{self, Interface};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The program another GitGud started to take over from it, or `None` when the
/// user started this one. The first thing of all.
pub fn incoming() -> Option<Incoming> {
    Incoming::take(VERSION).unwrap_or_else(|_| std::process::exit(exit::OTHER_VERSION))
}

/// Waits until everything belongs to this program. A window with WebView2
/// reads files of the user as soon as it is made, so all it can say before that
/// is that WebView2 is there.
pub fn take_over(incoming: Incoming) -> (Instance, Ready) {
    if let Err(e) = tauri::webview_version() {
        eprintln!("GitGud: WebView2 is not there: {e}");
        std::process::exit(exit::NO_WEBVIEW);
    }
    incoming.able();
    if incoming.released().is_err() {
        std::process::exit(exit::NOT_RELEASED);
    }
    incoming.take_over()
}

/// Decides which interface opens. Returns when that is this one, also because
/// the native one failed; the next look at `interface_state` tells why.
pub fn interface(forced: Option<Interface>, instance: &Instance, folder: &Path, reopened: bool) {
    let decision = interface::decide_now(forced, folder, webview_profile, VERSION);
    eprintln!("GitGud: {decision}");
    if decision.interface == Interface::Native
        && handover::open_native(instance, folder, VERSION, reopened).is_ok()
    {
        std::process::exit(0);
    }
}

/// Whether WebView2 has a profile of this GitGud, where the page kept what it
/// remembers before that moved to a file.
fn webview_profile() -> bool {
    webview_folder().is_some_and(|folder| folder.join("EBWebView").is_dir())
}

fn webview_folder() -> Option<PathBuf> {
    // WebView2 itself puts this one before the folder it is given.
    if let Some(folder) = std::env::var_os("WEBVIEW2_USER_DATA_FOLDER") {
        return Some(folder.into());
    }
    match gud_store::Settings::own_dir() {
        Some(own) => Some(std::path::absolute(own).ok()?.join("webview2")),
        None => Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("dev.gitgud.desktop")),
    }
}
