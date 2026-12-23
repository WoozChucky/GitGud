//! Notes crashes and freezes in a file on this computer, so that they can be
//! looked up and added to a bug report. Nothing is sent from here.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Beyond this the older half goes.
const LIMIT: usize = 64 * 1024;
/// One problem can report itself over and over; that is noted once.
const REPEAT: Duration = Duration::from_secs(60);

static LAST: Mutex<Option<(String, Instant)>> = Mutex::new(None);

pub fn folder() -> PathBuf {
    gud_store::Settings::dir().join("logs")
}

pub fn note(text: &str) {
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
    let _ = append(&folder().join("problems.log"), &entry);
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

/// Notes when one of the processes behind the window dies. WebView2 restarts
/// most of them by itself, but not the one that runs the page.
#[cfg(windows)]
pub fn watch(window: &tauri::WebviewWindow) {
    let watched = window.with_webview(|webview| {
        if let Err(e) = processes::watch(&webview.controller()) {
            eprintln!("GitGud: WebView2 is not watched: {e}");
        }
    });
    if let Err(e) = watched {
        eprintln!("GitGud: WebView2 is not watched: {e}");
    }
}

#[cfg(not(windows))]
pub fn watch(_: &tauri::WebviewWindow) {}

#[cfg(windows)]
mod processes {
    use std::cell::Cell;

    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::{take_pwstr, ProcessFailedEventHandler};
    use windows_core::{Interface, PWSTR};

    /// A page that keeps crashing is not started again for ever.
    const RELOADS: u32 = 3;

    pub fn watch(controller: &ICoreWebView2Controller) -> windows_core::Result<()> {
        let reloads = Cell::new(0);
        let handler = ProcessFailedEventHandler::create(Box::new(move |webview, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            // SAFETY: out-parameters that live as long as the calls.
            unsafe { args.ProcessFailedKind(&mut kind)? };
            super::note(&format!("{}{}", name(kind), details(&args).unwrap_or_default()));
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED && reloads.get() < RELOADS {
                reloads.set(reloads.get() + 1);
                if let Some(webview) = webview {
                    // SAFETY: called on the window's own thread, by WebView2.
                    unsafe { webview.Reload()? };
                }
            }
            Ok(())
        }));
        let mut token = 0;
        // SAFETY: `with_webview` runs this on the window's own thread.
        unsafe { controller.CoreWebView2()?.add_ProcessFailed(&handler, &mut token) }
    }

    fn name(kind: COREWEBVIEW2_PROCESS_FAILED_KIND) -> String {
        match kind {
            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => "WebView2 stopped".into(),
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => "the page's process stopped".into(),
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE => "the page does not react".into(),
            COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED => "the graphics process stopped".into(),
            other => format!("a WebView2 process stopped (kind {})", other.0),
        }
    }

    fn details(args: &ICoreWebView2ProcessFailedEventArgs) -> windows_core::Result<String> {
        let args: ICoreWebView2ProcessFailedEventArgs2 = args.cast()?;
        let (mut reason, mut code, mut process) =
            (COREWEBVIEW2_PROCESS_FAILED_REASON::default(), 0, PWSTR::null());
        // SAFETY: out-parameters; the text is freed by `take_pwstr`.
        let process = unsafe {
            args.Reason(&mut reason)?;
            args.ExitCode(&mut code)?;
            args.ProcessDescription(&mut process)?;
            take_pwstr(process)
        };
        let reason = match reason {
            COREWEBVIEW2_PROCESS_FAILED_REASON_UNEXPECTED => "unexpected",
            COREWEBVIEW2_PROCESS_FAILED_REASON_UNRESPONSIVE => "unresponsive",
            COREWEBVIEW2_PROCESS_FAILED_REASON_TERMINATED => "ended from outside",
            COREWEBVIEW2_PROCESS_FAILED_REASON_CRASHED => "crashed",
            COREWEBVIEW2_PROCESS_FAILED_REASON_LAUNCH_FAILED => "could not start",
            COREWEBVIEW2_PROCESS_FAILED_REASON_OUT_OF_MEMORY => "out of memory",
            _ => "other reason",
        };
        let process = if process.is_empty() { process } else { format!(", {process}") };
        Ok(format!(": {reason}, code {code:#x}{process}"))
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
}
