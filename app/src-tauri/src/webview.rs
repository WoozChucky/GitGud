//! The window with WebView2 in it, which shows the page.

use std::path::PathBuf;

use gud_store::Settings;
use tauri::{AppHandle, WebviewWindow, WebviewWindowBuilder};

/// Makes the window of `tauri.conf.json`, still hidden.
pub fn open(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let config = app.config().app.windows.first().ok_or(tauri::Error::WindowNotFound)?;
    let window = WebviewWindowBuilder::from_config(app, config)?;
    match own_folder() {
        Some(folder) => window.data_directory(folder).build(),
        None => window.build(),
    }
}

/// Where WebView2 keeps the page's data when GitGud has a config folder of its
/// own (`GUD_CONFIG_DIR`). Such a copy must not see or change what belongs to
/// the usual one.
fn own_folder() -> Option<PathBuf> {
    // WebView2 would take a relative path from the program's folder.
    std::path::absolute(Settings::own_dir()?).ok().map(|folder| folder.join("webview2"))
}

/// Notes when one of the processes behind the window dies. WebView2 restarts
/// most of them by itself, but not the one that runs the page. `page_gone` is
/// called when that one died, whether it is started again or not.
#[cfg(windows)]
pub fn watch(window: &WebviewWindow, page_gone: impl Fn() + Send + 'static) {
    let watched = window.with_webview(move |webview| {
        if let Err(e) = processes::watch(&webview.controller(), page_gone) {
            eprintln!("GitGud: WebView2 is not watched: {e}");
        }
    });
    if let Err(e) = watched {
        eprintln!("GitGud: WebView2 is not watched: {e}");
    }
}

#[cfg(not(windows))]
pub fn watch(_: &WebviewWindow, _: impl Fn() + Send + 'static) {}

#[cfg(windows)]
mod processes {
    use std::cell::Cell;

    use gud_app::problems;
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::{take_pwstr, ProcessFailedEventHandler};
    use windows_core::{Interface, PWSTR};

    /// A page that keeps crashing is not started again for ever.
    const RELOADS: u32 = 3;

    pub fn watch(
        controller: &ICoreWebView2Controller,
        page_gone: impl Fn() + 'static,
    ) -> windows_core::Result<()> {
        let reloads = Cell::new(0);
        let handler = ProcessFailedEventHandler::create(Box::new(move |webview, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            // SAFETY: out-parameters that live as long as the calls.
            unsafe { args.ProcessFailedKind(&mut kind)? };
            problems::note(&format!("{}{}", name(kind), details(&args).unwrap_or_default()));
            // The page goes down with the whole of WebView2, too.
            let exited = [
                COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
                COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
            ];
            if exited.contains(&kind) {
                page_gone();
            }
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
