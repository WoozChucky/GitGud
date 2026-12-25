//! From the first moment of the program to its last.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use futures::channel::mpsc;
use futures::future::{select, Either};
use futures::StreamExt as _;
use gpui::{
    prelude::*, App, Application, AsyncApp, CursorHideMode, Entity, Global, GraphicalEnvironment, QuitMode,
    WindowingRequest,
};
use gpui_platform_windows::WindowsPlatform;
use gud_app::lifecycle::handover::{self, Incoming};
use gud_app::lifecycle::instance::Instance;
use gud_app::lifecycle::interface::{self, Interface};
use gud_app::problems::note;
use gud_app::{lifecycle, updating, Core};

use crate::app::AppModel;
use crate::bridge::Bridge;
use crate::frame::Frame;
use crate::problems::{self, exit};
use crate::shell::Shell;
use crate::window::MainWindow;
use crate::{alive, fail, shell, spelling, switch, texts, ui, window};

/// How long the end of the program waits for what is still to be saved.
const LAST_WORK: Duration = Duration::from_secs(2);
/// The same before an update or the other interface, while GitGud is still in
/// sight.
const PATIENCE: Duration = Duration::from_secs(10);

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Who had the place of this program before.
enum Before {
    /// Nobody. For developers and tests, who start it with `--interface native`.
    Nobody(Instance),
    /// `gitgud.exe`: at a start, or with the web interface.
    Other(Incoming),
}

/// Runs the program and returns its exit code.
pub fn run() -> i32 {
    problems::watch();
    let Ok(incoming) = Incoming::take(VERSION) else { return handover::exit::OTHER_VERSION };
    let is_reopened = handover::is_reopened();
    let mut args = std::env::args_os().collect();
    let forced = interface::take_forced(&mut args);

    #[cfg(debug_assertions)]
    {
        let args: Vec<_> = args.iter().skip(1).map(|arg| arg.to_string_lossy().into_owned()).collect();
        if let Some(page) = crate::gallery::Page::from_args(&args) {
            let shown = platform().map(|app| show(app, move |cx| crate::gallery::open(page, cx)));
            return shown.unwrap_or_else(|problem| failed(&problem));
        }
    }

    let folder = folder();
    let before = match incoming {
        Some(incoming) => Before::Other(incoming),
        None if forced == Some(Interface::Native) => {
            match lifecycle::only_one(args, std::env::current_dir().unwrap_or_default()) {
                Ok(instance) => Before::Nobody(instance),
                Err(code) => return code,
            }
        }
        None => return start_main(&folder, args, forced),
    };
    lifecycle::name_for_the_taskbar(&folder);
    // Before anything that can crash.
    alive::begin(is_reopened);
    start(before).unwrap_or_else(|problem| failed(&problem))
}

fn failed(problem: &str) -> i32 {
    note(problem);
    alive::failed(problem);
    alive::end();
    1
}

/// Where the program is; empty when Windows does not say.
pub fn folder() -> PathBuf {
    let program = std::env::current_exe().ok();
    program.and_then(|program| Some(program.parent()?.to_owned())).unwrap_or_default()
}

/// The user started this program and not `gitgud.exe`, perhaps from the taskbar.
/// That one looks for a GitGud that runs, and opens web when this one fails.
fn start_main(folder: &Path, args: Vec<OsString>, forced: Option<Interface>) -> i32 {
    let mut args: Vec<OsString> = args.into_iter().skip(1).collect();
    if forced == Some(Interface::Web) {
        args.extend(["--interface".into(), "web".into()]);
    }
    match handover::start_main(folder, &args) {
        Ok(()) => 0,
        Err(e) => {
            note(&format!("gitgud.exe does not start: {e}"));
            exit::USAGE
        }
    }
}

fn platform() -> Result<Application, String> {
    if fail::at("platform") {
        return Err("Windows fails on purpose".into());
    }
    let platform = WindowsPlatform::new(false).map_err(|e| format!("Windows does not start: {e:#}"))?;
    Ok(Application::with_platform(Rc::new(platform))
        .with_assets(ui::Assets)
        // Without a window at first: asking for one may fail, and then there is
        // an answer to it instead of a crash.
        .with_windowing(WindowingRequest::Headless)
        .with_quit_mode(QuitMode::Explicit))
}

/// What a change to the other interface needs.
#[derive(Clone)]
pub(crate) struct Program {
    pub window: MainWindow,
    pub instance: Rc<Instance>,
    pub model: Entity<AppModel>,
}

impl Global for Program {}

/// Waits until the settings and tabs that were changed are saved, but not for
/// ever: a disk that does not answer must not keep anybody in here.
pub(crate) async fn saved(core: &Core, cx: &AsyncApp) {
    saved_within(PATIENCE, core, cx).await;
}

async fn saved_within(limit: Duration, core: &Core, cx: &AsyncApp) {
    // They are saved one after the other, and this is behind them.
    let last = core.run_ordered(|_| Ok(()));
    let first = select(last, Box::pin(cx.background_executor().timer(limit))).await;
    core.is_not_awaited(matches!(first, Either::Right(_)));
}

/// Before the program ends: further starts wait until it has, and it will have
/// been no crash.
pub(crate) fn leave(cx: &App) {
    if let Some(program) = cx.try_global::<Program>() {
        program.instance.leave();
    }
    alive::end();
}

/// What is there until the program is gone.
struct Last {
    core: Core,
    /// Goes after the core has written everything: the next GitGud then begins.
    _instance: Rc<Instance>,
}

fn start(before: Before) -> Result<i32, String> {
    let app = platform()?;
    // Git runs as processes of its own; what is left needs few threads.
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build();
    let runtime = runtime.map_err(|e| format!("the runtime does not start: {e}"))?;
    let handle = runtime.handle().clone();
    let last: Rc<RefCell<Option<Last>>> = Rc::default();
    let kept = last.clone();
    let code = show(app, move |cx| {
        cx.spawn(async move |cx| {
            // Nothing of the user is read before this can be drawn and everything
            // is its own.
            let window = window::prepare("GitGud", cx).await?;
            let (instance, ready) = match before {
                Before::Nobody(instance) => (instance, None),
                Before::Other(incoming) => {
                    let (instance, ready) = released(incoming, cx).await?.take_over();
                    (instance, Some(ready))
                }
            };
            if fail::at("crash") {
                std::process::abort();
            }
            let instance = Rc::new(instance);
            let bridge = Bridge::new(handle.clone());
            let core = bridge.core().clone();
            *kept.borrow_mut() = Some(Last { core: core.clone(), _instance: instance.clone() });
            let (come, comes) = mpsc::unbounded();
            let opening = core.clone();
            // It may be called while GPUI is updated, so it only says so.
            instance.on_start(move |targets| {
                opening.open(targets);
                let _ = come.unbounded_send(());
            });
            handle.block_on(core.start(core.handler()))?;

            let model = cx.update(|cx| start_model(&bridge, cx));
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
            let window = window.show(true, content, cx).await?;
            ready.into_iter().for_each(|ready| ready.tell(&instance));
            cx.update(|cx| {
                alive::ready(&core, cx);
                updating::clear_leftovers();
                model.update(cx, |model, cx| model.watch_for_updates(cx));
                cx.set_global(Program { window: window.clone(), instance, model: model.clone() });
            });
            come_again(window.clone(), comes, cx);
            close_with(window, bridge, model, cx);
            fail_later(cx);
            Ok(())
        })
    });
    if let Some(last) = last.take() {
        last.core.shutdown();
    }
    runtime.shutdown_background(); // dropping it would wait for what still runs
    Ok(code)
}

fn start_model(bridge: &Bridge, cx: &mut App) -> Entity<AppModel> {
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
        leave(cx);
        async {}
    })
    .detach();
    model
}

/// Tells the GitGud that started this one that it works, and waits until that
/// one has let go of everything.
async fn released(incoming: Incoming, cx: &mut AsyncApp) -> Result<Incoming, String> {
    let released = cx.background_executor().spawn(async move {
        incoming.able();
        incoming.released().map(|()| incoming)
    });
    released.await.map_err(|_| "the GitGud that started it never let go".into())
}

/// Whoever starts GitGud again wants to see it.
fn come_again(window: MainWindow, mut starts: mpsc::UnboundedReceiver<()>, cx: &mut AsyncApp) {
    // What came until now is what the window has just come for.
    while starts.try_recv().is_ok() {}
    cx.spawn(async move |_| {
        while starts.next().await.is_some() {
            window.come_to_the_front();
        }
    })
    .detach();
}

/// The faults that only a program that runs can have.
fn fail_later(cx: &mut AsyncApp) {
    if fail::at("device") {
        // As GPUI's own thread does when the graphics card does not come back.
        let thread = std::thread::Builder::new().name("VSyncProvider".into());
        let _ = thread.spawn(|| fail::panics());
    }
    if fail::at("back") {
        cx.spawn(async move |cx| {
            let back = cx.update(switch::to_web);
            if let Err(error) = back.await {
                note(&format!("the web interface does not open: {error}"));
            }
        })
        .detach();
    }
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
        root.on_window_should_close(cx, move |native, cx| {
            if !closing.replace(true) {
                let (window, core) = (window.clone(), bridge.core().clone());
                let (model, closing) = (model.clone(), closing.clone());
                let may_end = crate::merge::may_end(native, cx);
                cx.spawn(async move |cx| {
                    if let Some(may_end) = may_end {
                        if !may_end.await {
                            closing.set(false);
                            return;
                        }
                    }
                    cx.update(|cx| {
                        if let Some(program) = cx.try_global::<Program>() {
                            program.instance.leave(); // nobody would see what others ask for
                        }
                        model.update(cx, |model, _| model.save_rest());
                    });
                    window.save_place();
                    window.hide();
                    saved_within(LAST_WORK, &core, cx).await;
                    core.shutdown();
                    cx.update(quit);
                })
                .detach();
            }
            false // the lines above end it
        });
    });
}
