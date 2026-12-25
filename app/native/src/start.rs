//! From the first moment of the program to its last.

use std::cell::Cell;
use std::ffi::OsString;
use std::rc::Rc;
use std::time::Duration;

use futures::future::select;
use gpui::{
    prelude::*, App, Application, AsyncApp, CursorHideMode, Entity, Global, GraphicalEnvironment, QuitMode,
    WindowingRequest,
};
use gpui_platform_windows::WindowsPlatform;
use gud_app::links;
use gud_app::problems::note;
use gud_app::updating;
use tokio::runtime::Runtime;

use crate::alive;
use crate::app::AppModel;
use crate::bridge::Bridge;
use crate::frame::Frame;
use crate::problems::{self, exit};
use crate::shell::Shell;
use crate::window::MainWindow;
use crate::{shell, spelling, texts, ui, window};

/// How long the end of the program waits for what is still to be saved.
const LAST_WORK: Duration = Duration::from_secs(2);

/// Whether this start is one of a developer.
///
/// THIS IS NOT YET A PROGRAM FOR USERS. Nothing here looks for a GitGud that
/// already runs, and nothing hands the window over from the web interface: that
/// is built elsewhere (`gud_app::lifecycle`) and has to be put in here before
/// the installer may carry this program. Until then two of them would write the
/// same settings, so it starts only with a folder of its own, or as a debug
/// build.
fn may_start(debug: bool, own_folder: Option<OsString>) -> bool {
    debug || own_folder.is_some_and(|folder| !folder.is_empty())
}

/// Runs the program and returns its exit code.
pub fn run() -> i32 {
    problems::watch();
    if !may_start(cfg!(debug_assertions), std::env::var_os("GUD_CONFIG_DIR")) {
        eprintln!("GitGud: this interface is not ready for use. Set GUD_CONFIG_DIR to try it.");
        return exit::USAGE;
    }
    // An argument need not be text; one that is not opens nothing.
    let args: Vec<String> = std::env::args_os().skip(1).map(|arg| arg.to_string_lossy().into()).collect();
    match start(args) {
        Ok(code) => code,
        Err(problem) => {
            note(&problem);
            alive::failed(&problem);
            alive::end();
            1
        }
    }
}

fn start(args: Vec<String>) -> Result<i32, String> {
    let platform = WindowsPlatform::new(false).map_err(|e| format!("Windows does not start: {e:#}"))?;
    let app = Application::with_platform(Rc::new(platform))
        .with_assets(ui::Assets)
        // Without a window at first: asking for one may fail, and then there is
        // an answer to it instead of a crash.
        .with_windowing(WindowingRequest::Headless)
        .with_quit_mode(QuitMode::Explicit);

    #[cfg(debug_assertions)]
    if let Some(page) = crate::gallery::Page::from_args(&args) {
        return Ok(show(app, move |cx| crate::gallery::open(page, cx)));
    }

    alive::begin();
    // Git runs as processes of its own; what is left needs few threads.
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build();
    let runtime = runtime.map_err(|e| format!("the runtime does not start: {e}"))?;
    let bridge = start_core(&runtime, args)?;
    let core = bridge.core().clone();
    let code = show(app, move |cx| {
        let saved = bridge.core().get_settings().ok().and_then(|settings| settings.ui.locale);
        texts::init(saved.as_deref(), cx);
        let model = AppModel::new(bridge.clone(), cx);
        ui::pictures::init(bridge.core().clone(), cx);
        spelling::init(spelling::windows, cx);
        // Windows ends the program when the user signs out, without closing
        // the window first.
        let (ending, last) = (bridge.core().clone(), model.clone());
        cx.on_app_quit(move |cx| {
            last.update(cx, |model, _| model.save_rest());
            ending.shutdown();
            alive::end();
            async {}
        })
        .detach();
        cx.spawn(async move |cx| {
            let content = {
                let model = model.clone();
                move |window: &mut _, cx: &mut gpui::Context<_>| {
                    let shell = cx.new(|cx| Shell::new(&model, window, cx));
                    let root = Frame::root(shell, window, cx);
                    // Before the window can be seen, so that it comes with its
                    // tabs, and after the place for messages is there.
                    model.update(cx, |model, cx| model.start(cx));
                    root
                }
            };
            let window = window::open("GitGud", true, content, cx).await?;
            cx.update(|cx| {
                alive::ready(bridge.core(), cx);
                updating::clear_leftovers();
                model.update(cx, |model, cx| model.watch_for_updates(cx));
            });
            close_with(window, bridge, model, cx);
            Ok(())
        })
    });
    core.shutdown();
    runtime.shutdown_background(); // dropping it would wait for what still runs
    Ok(code)
}

fn start_core(runtime: &Runtime, args: Vec<String>) -> Result<Bridge, String> {
    let bridge = Bridge::new(runtime.handle().clone());
    let core = bridge.core();
    core.open(links::open_targets(args, &std::env::current_dir().unwrap_or_default()));
    runtime.block_on(core.start(core.handler()))?;
    Ok(bridge)
}

/// In the place of the end of the program, for a test of what leads to it.
pub struct Quit(pub fn(&mut App));

impl Global for Quit {}

/// Ends the program, after everything that `on_app_quit` was told.
pub fn quit(cx: &mut App) {
    match cx.try_global::<Quit>().map(|quit| quit.0) {
        Some(instead) => instead(cx),
        None => cx.quit(),
    }
}

/// Runs the application until it quits. `open` opens its window.
fn show(app: Application, open: impl FnOnce(&mut App) -> gpui::Task<Result<(), String>> + 'static) -> i32 {
    let code = Rc::new(Cell::new(0));
    let failed = code.clone();
    app.run(move |cx| {
        ui::init(cx);
        shell::init(cx);
        cx.set_cursor_hide_mode(CursorHideMode::OnTyping);
        cx.spawn(async move |cx| {
            let windows = WindowingRequest::Windowed(GraphicalEnvironment::detect());
            let ready = cx.update(|cx| cx.request_windowing(windows)).await;
            let opened = match ready {
                Ok(()) => cx.update(open).await,
                Err(e) => Err(format!("no windows: {e:#}")),
            };
            if let Err(problem) = opened {
                note(&format!("the window is not shown: {problem}"));
                alive::failed(&problem);
                failed.set(exit::CANNOT_DRAW);
                cx.update(quit);
            }
        })
        .detach();
    });
    code.get()
}

/// The end: the window goes at once, and the program after what was still to
/// be saved.
fn close_with(window: MainWindow, bridge: Bridge, model: Entity<AppModel>, cx: &mut AsyncApp) {
    let closing = Rc::new(Cell::new(false));
    let at_end = window.clone();
    cx.update(|cx| {
        cx.on_app_quit(move |_| {
            at_end.save_place();
            async {}
        })
        .detach();
    });
    let _ = window.handle.clone().update(cx, |_, root, cx| {
        root.on_window_should_close(cx, move |_, cx| {
            if !closing.replace(true) {
                let (window, core) = (window.clone(), bridge.core().clone());
                model.update(cx, |model, _| model.save_rest());
                cx.spawn(async move |cx| {
                    window.save_place();
                    window.hide();
                    let last = core.run_ordered(|_| Ok(()));
                    let timer = cx.background_executor().timer(LAST_WORK);
                    select(last, Box::pin(timer)).await;
                    core.shutdown();
                    cx.update(quit);
                })
                .detach();
            }
            false // the lines above end it
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_developers_start_it() {
        assert!(may_start(true, None));
        assert!(may_start(false, Some("C:/somewhere".into())));
        assert!(!may_start(false, Some("".into())));
        assert!(!may_start(false, None));
    }
}
