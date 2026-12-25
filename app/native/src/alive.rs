//! What this run leaves behind for the next start, which has to know whether the
//! program crashed. There is one run, so it is one for the whole program.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use gpui::App;
use gud_app::lifecycle::interface::{NativeRun, OfferAnswer, Stage};
use gud_app::lifecycle::lock_soon;
use gud_app::Core;

/// Whoever is still there by then does not crash at every start.
const STABLE: Duration = Duration::from_secs(60);

static RUN: Mutex<Option<NativeRun>> = Mutex::new(None);

fn run() -> MutexGuard<'static, Option<NativeRun>> {
    RUN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn reached(stage: Stage) {
    if let Some(run) = &*run() {
        run.reached(stage);
    }
}

/// Whether GitGud opens again when the graphics card is lost.
static REOPENS: AtomicBool = AtomicBool::new(false);
static WAS_REOPENED: AtomicBool = AtomicBool::new(false);

/// Before anything that can crash. `is_reopened` when it is here because the
/// graphics card was lost: a second time in a row nothing opens by itself.
pub fn begin(is_reopened: bool) {
    WAS_REOPENED.store(is_reopened, Ordering::SeqCst);
    *run() = Some(NativeRun::begin(env!("CARGO_PKG_VERSION")));
}

/// Once: whether to open GitGud again. Until the window could be seen that is
/// up to whoever started the program.
pub fn reopens() -> bool {
    REOPENS.swap(false, Ordering::SeqCst)
}

/// The window can be seen.
pub fn ready(core: &Core, cx: &App) {
    // Whoever has seen it need not be asked to try it.
    if let Err(e) = core.answer_offer(OfferAnswer::Tried) {
        eprintln!("GitGud: {e}");
    }
    REOPENS.store(!WAS_REOPENED.load(Ordering::SeqCst), Ordering::SeqCst);
    let timer = cx.background_executor().timer(STABLE);
    cx.background_executor()
        .spawn(async move {
            reached(Stage::Ready);
            timer.await;
            reached(Stage::Stable);
            REOPENS.store(true, Ordering::SeqCst);
        })
        .detach();
}

/// The program is about to end because of `reason`. For a hook that hears of
/// panics as well.
pub fn failed(reason: &str) {
    if let Some(run) = lock_soon(&RUN) {
        run.iter().for_each(|run| run.failed(reason));
    }
}

/// A normal end, unless something [`failed`] before.
pub fn end() {
    if let Some(run) = run().take() {
        run.end();
    }
}
