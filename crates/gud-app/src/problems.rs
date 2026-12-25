//! Notes crashes and freezes in a file on this computer, so that they can be
//! looked up and added to a bug report. Nothing is sent from here.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::Core;

/// Beyond this the older half goes.
const LIMIT: usize = 64 * 1024;
/// One problem can report itself over and over; that is noted once.
const REPEAT: Duration = Duration::from_secs(60);

static LAST: Mutex<Option<(String, Instant)>> = Mutex::new(None);

pub fn folder() -> PathBuf {
    gud_store::Settings::dir().join("logs")
}

pub fn note(text: &str) {
    note_in(&gud_store::Settings::dir(), text);
}

/// For a folder of settings that is not the usual one, as in tests.
pub(crate) fn note_in(settings: &Path, text: &str) {
    // Not `lock`: this also runs while something else is crashing.
    if let Ok(mut last) = LAST.try_lock() {
        if last.as_ref().is_some_and(|(before, at)| before == text && at.elapsed() < REPEAT) {
            return;
        }
        *last = Some((text.to_string(), Instant::now()));
    }
    eprintln!("GitGud: {text}");
    let text = match std::env::var("USERPROFILE") {
        Ok(home) => hide_home(text, &home),
        Err(_) => text.to_string(),
    };
    let entry = format!("{} GitGud {}: {}\n", now(), env!("CARGO_PKG_VERSION"), text.trim());
    let _ = append(&settings.join("logs").join("problems.log"), &entry);
}

fn append(file: &Path, entry: &str) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    if std::fs::metadata(file).is_ok_and(|meta| meta.len() > LIMIT as u64) {
        let all = String::from_utf8_lossy(&std::fs::read(file)?).into_owned();
        std::fs::write(file, newest(&all, LIMIT / 2))?;
    }
    std::fs::OpenOptions::new().create(true).append(true).open(file)?.write_all(entry.as_bytes())
}

/// The latest notes, at most `limit` bytes, starting with a whole line.
pub fn recent(limit: usize) -> String {
    let all = std::fs::read(folder().join("problems.log")).unwrap_or_default();
    newest(&String::from_utf8_lossy(&all), limit).to_string()
}

fn newest(all: &str, limit: usize) -> &str {
    if all.len() <= limit {
        return all;
    }
    let from = all.len() - limit;
    match all.as_bytes()[from..].iter().position(|&byte| byte == b'\n') {
        Some(end) => &all[from + end + 1..],
        None => "",
    }
}

/// The path of the home folder usually contains the user's name.
fn hide_home(text: &str, home: &str) -> String {
    let mut text = text.to_string();
    if home.len() < 4 {
        return text;
    }
    for shape in [home.replace('\\', "\\\\"), home.to_string(), home.replace('\\', "/")] {
        let shape = shape.to_ascii_lowercase();
        while let Some(at) = text.to_ascii_lowercase().find(&shape) {
            text.replace_range(at..at + shape.len(), "~");
        }
    }
    text
}

#[cfg(windows)]
fn now() -> String {
    // SAFETY: plain out-parameter of a call that cannot fail.
    let time = unsafe {
        let mut time = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut time);
        time
    };
    format!(
        "{}-{:02}-{:02} {:02}:{:02}:{:02}",
        time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond
    )
}

#[cfg(not(windows))]
fn now() -> String {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map(|time| time.as_secs()).unwrap_or(0).to_string()
}

/// Notes a problem the page noticed.
pub fn note_problem(text: String) {
    note(&text.chars().take(2000).collect::<String>());
}

/// The latest noted problems, for a bug report.
pub fn recent_problems() -> String {
    recent(4000)
}

pub fn open_problem_log() -> Result<(), String> {
    let folder = folder();
    // A test shows nobody a window.
    let open: fn(&Path) -> std::io::Result<()> =
        if cfg!(feature = "test-hosts") { |_| Ok(()) } else { gud_terminal::open_folder };
    std::fs::create_dir_all(&folder)
        .and_then(|()| open(&folder))
        .map_err(|e| format!("cannot open {}: {e}", folder.display()))
}

pub fn note_panics() {
    std::panic::set_hook(Box::new(|info| {
        let payload = info.payload();
        let what = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("no message");
        let place = info.location().map(ToString::to_string).unwrap_or_default();
        note(&format!("crash at {place}: {what}"));
    }));
}

/// What a bug report should say about this computer.
#[derive(Serialize)]
pub struct About {
    pub version: &'static str,
    /// Such as `Windows 11 24H2 (26100), Git 2.56.1.windows.2`.
    pub system: String,
}

async fn about(git: &gud_git::GitExecutor, version: &'static str) -> About {
    let answer = git.run(&std::env::temp_dir(), &["--version"]).await.ok();
    let git = answer.as_ref().and_then(|run| run.stdout.trim().strip_prefix("git version "));
    let parts = [windows_version(), git.map(|version| format!("Git {version}"))];
    About { version, system: parts.into_iter().flatten().collect::<Vec<_>>().join(", ") }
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

impl Core {
    pub async fn about(&self) -> Result<About, String> {
        Ok(about(self.executor(), self.version()).await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_home_folder_is_hidden_in_every_spelling() {
        let text = r#"C:\Users\Ann\src and c:/users/ann/x and "C:\\Users\\Ann\\y", not C:\Users\Bob"#;
        assert_eq!(hide_home(text, r"C:\Users\Ann"), r#"~\src and ~/x and "~\\y", not C:\Users\Bob"#);
        assert_eq!(hide_home("a/b", ""), "a/b");
    }

    #[test]
    fn a_long_log_loses_its_oldest_lines() {
        assert_eq!(newest("one\ntwo\nthree\n", 100), "one\ntwo\nthree\n");
        assert_eq!(newest("one\ntwo\nthree\n", 9), "three\n");
        assert_eq!(newest("é\né\né\n", 5), "é\n");
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("logs/problems.log");
        for n in 0..3000 {
            append(&file, &format!("{n} something went wrong somewhere\n")).unwrap();
        }
        let log = std::fs::read_to_string(&file).unwrap();
        assert!(log.len() <= LIMIT + 100 && log.ends_with("2999 something went wrong somewhere\n"));
        assert!(log.lines().all(|line| line.ends_with(" something went wrong somewhere")));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn about_names_windows_and_git() {
        let about = about(&gud_git::GitExecutor::system(), "1.2.3").await;
        assert!(about.system.starts_with("Windows 1"), "{}", about.system);
        assert!(about.system.contains("), Git 2."), "{}", about.system);
    }
}
