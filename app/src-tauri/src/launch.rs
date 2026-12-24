//! `gitgud.exe` is what shortcuts, links and the installer start, so it decides
//! which interface opens.

use std::path::{Path, PathBuf};

use gud_app::lifecycle::interface::{self, Interface};

/// Decides, and says so in the debug output. This version only has the web
/// interface, so that opens in any case.
pub fn interface(forced: Option<Interface>, folder: &Path) {
    let decision = interface::decide_now(forced, folder, webview_profile, env!("CARGO_PKG_VERSION"));
    eprintln!("GitGud: {decision}");
    if decision.interface == Interface::Native {
        eprintln!("GitGud: this version cannot open the native interface yet; web opens instead");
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
