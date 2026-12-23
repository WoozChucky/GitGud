//! Updates from GitHub Releases, and local crash reports.
//!
//! The release workflow signs every installer; the public key is in
//! `tauri.conf.json`, and nothing that fails that check is run. Crash reports
//! are opt-in plain files under `%APPDATA%/GitGud/crash-reports`: nothing is
//! uploaded.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Runtime};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

const RELEASES: &str = "https://github.com/WoozChucky/GitGud/releases";

/// A downloaded and verified update that waits for the user's go.
#[derive(Default)]
pub struct Ready(Mutex<Option<(Update, Vec<u8>)>>);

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

#[derive(Clone, Serialize)]
struct Progress {
    received: u64,
    total: Option<u64>,
}

fn release_page(version: &str) -> String {
    format!("{RELEASES}/tag/v{version}")
}

/// The installer leaves its uninstaller next to the program.
fn is_installed() -> bool {
    std::env::current_exe().is_ok_and(|exe| exe.with_file_name("uninstall.exe").is_file())
}

fn explain(error: Error) -> String {
    match error {
        Error::ReleaseNotFound => "No GitGud release with updates has been published yet.".into(),
        Error::Minisign(_) | Error::SignedVersionMismatch { .. } | Error::MissingSignedVersion => {
            format!("The update was refused, because its signature is not valid: {error}")
        }
        error => format!("The update server could not be reached: {error}"),
    }
}

/// What a bug report should say about this computer.
#[derive(Serialize)]
pub struct About {
    pub version: &'static str,
    /// Such as `Windows 11 24H2 (26100), Git 2.56.1.windows.2`.
    pub system: String,
}

pub async fn about(git: &gud_git::GitExecutor) -> About {
    let answer = git.run(&std::env::temp_dir(), &["--version"]).await.ok();
    let git = answer.as_ref().and_then(|run| run.stdout.trim().strip_prefix("git version "));
    let parts = [windows_version(), git.map(|version| format!("Git {version}"))];
    About {
        version: env!("CARGO_PKG_VERSION"),
        system: parts.into_iter().flatten().collect::<Vec<_>>().join(", "),
    }
}

/// The registry still calls Windows 11 "Windows 10"; the build tells.
#[cfg(windows)]
fn windows_version() -> Option<String> {
    let key = winreg::HKLM.open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").ok()?;
    let build: String = key.get_value("CurrentBuild").ok()?;
    let release: String = key.get_value("DisplayVersion").unwrap_or_default();
    let name = if build.parse::<u32>().ok()? >= 22000 { "Windows 11" } else { "Windows 10" };
    Some(format!("{name} {release} ({build})").replace("  ", " "))
}

#[cfg(not(windows))]
fn windows_version() -> Option<String> {
    None
}

async fn find<R: Runtime>(app: &AppHandle<R>) -> Result<Option<Update>, String> {
    let updater = app.updater_builder().timeout(Duration::from_secs(15)).build().map_err(explain)?;
    updater.check().await.map_err(explain)
}

pub async fn check<R: Runtime>(app: &AppHandle<R>) -> Result<UpdateInfo, String> {
    let update = find(app).await?;
    Ok(UpdateInfo {
        current: env!("CARGO_PKG_VERSION").to_string(),
        url: update.as_ref().map(|update| release_page(&update.version)),
        latest: update.map(|update| update.version),
        installable: is_installed(),
    })
}

/// Downloads the newest version and keeps it for [`install`]. Reports
/// `update-progress` on the way and returns the version.
pub async fn download<R: Runtime>(app: &AppHandle<R>, ready: &Ready) -> Result<String, String> {
    let mut update = find(app).await?.ok_or("GitGud is up to date already.")?;
    // The time limit of the check would apply to the whole download.
    update.timeout = None;
    let (mut received, mut told) = (0u64, 0u64);
    let bytes = update
        .download(
            |chunk, total| {
                received += chunk as u64;
                // A step of one percent is as fine as anybody sees.
                if received - told >= total.unwrap_or(0) / 100 {
                    told = received;
                    let _ = app.emit("update-progress", Progress { received, total });
                }
            },
            || {},
        )
        .await
        .map_err(explain)?;
    let version = update.version.clone();
    *ready.0.lock().map_err(|e| e.to_string())? = Some((update, bytes));
    Ok(version)
}

/// Starts the installer, which closes this process and opens the new version.
pub fn install(ready: &Ready) -> Result<(), String> {
    let ready = ready.0.lock().map_err(|e| e.to_string())?;
    let (update, bytes) = ready.as_ref().ok_or("The update has not been downloaded yet.")?;
    update.install(bytes).map_err(|e| format!("The installer could not be started: {e}"))
}

// ---- crash reporting (local, opt-in) ----

/// `%APPDATA%/GitGud/crash-reports` (created on demand).
pub fn crash_dir() -> PathBuf {
    gud_store::Settings::dir().join("crash-reports")
}

/// Install the panic hook when `enabled` (read once at setup — toggling
/// applies from the next launch). Best-effort write:
/// a broken reporter must never mask the panic itself.
pub fn install_panic_hook(enabled: bool) {
    if !enabled {
        return;
    }
    std::panic::set_hook(Box::new(|info| {
        let dir = crash_dir();
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_string());
        let backtrace = std::backtrace::Backtrace::capture();
        let body = format!(
            "GitGud {v} crashed\n\
             when:   {epoch} (unix)\n\
             where:  {location}\n\
             what:   {payload}\n\
             \n\
             {backtrace}\n",
            v = env!("CARGO_PKG_VERSION"),
        );
        let _ = std::fs::write(dir.join(format!("crash-{epoch}.txt")), body);
        // Still show the panic on stderr (console builds / log tailing).
        eprintln!("GitGud: {info}");
    }));
}

/// How many crash reports are on disk (frontend boot toast + button gate).
pub fn count_crash_reports() -> usize {
    std::fs::read_dir(crash_dir())
        .map(|rd| {
            rd.filter_map(Result::ok).filter(|e| e.path().extension().is_some_and(|x| x == "txt")).count()
        })
        .unwrap_or(0)
}

/// Create + open the crash-reports folder in Explorer.
pub fn open_crash_dir() -> Result<(), String> {
    let dir = crash_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot open crash-reports: {e}"))?;
    gud_terminal::open_folder(&dir).map_err(|e| format!("cannot open crash-reports: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_pages_are_named_after_the_tag() {
        assert_eq!(release_page("1.2.3"), "https://github.com/WoozChucky/GitGud/releases/tag/v1.2.3");
    }

    #[test]
    fn a_build_from_source_does_not_count_as_installed() {
        assert!(!is_installed());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn about_names_windows_and_git() {
        let about = about(&gud_git::GitExecutor::system()).await;
        assert!(about.system.starts_with("Windows 1"), "{}", about.system);
        assert!(about.system.contains("), Git 2."), "{}", about.system);
    }

    /// The updater compares these, and the release workflow checks the tag.
    #[test]
    fn the_version_is_a_plain_one() {
        let parts: Vec<_> = env!("CARGO_PKG_VERSION").split('.').map(str::parse::<u64>).collect();
        assert!(parts.len() == 3 && parts.iter().all(Result::is_ok));
    }

    #[test]
    fn a_refused_signature_is_not_called_a_network_problem() {
        assert!(explain(Error::MissingSignedVersion).contains("signature"));
        assert!(explain(Error::ReleaseNotFound).contains("published"));
    }
}
