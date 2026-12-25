//! What this run leaves behind for the next start, which has to know whether the
//! program crashed. There is one run, so it is one for the whole program.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use gpui::App;
use gud_app::lifecycle::interface::{NativeRun, OfferAnswer, Stage};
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

/// Before anything that can crash.
pub fn begin() {
    *run() = Some(NativeRun::begin(env!("CARGO_PKG_VERSION")));
}

/// The window can be seen.
pub fn ready(core: &Core, cx: &App) {
    // Whoever has seen it need not be asked to try it.
    if let Err(e) = core.answer_offer(OfferAnswer::Tried) {
        eprintln!("GitGud: {e}");
    }
    let timer = cx.background_executor().timer(STABLE);
    cx.background_executor()
        .spawn(async move {
            reached(Stage::Ready);
            timer.await;
            reached(Stage::Stable);
        })
        .detach();
}

/// The program is about to end because of `reason`. For a hook that hears of
/// panics as well, so it does not wait.
pub fn failed(reason: &str) {
    if let Ok(run) = RUN.try_lock() {
        run.iter().for_each(|run| run.failed(reason));
    }
}

/// A normal end, unless something [`failed`] before.
pub fn end() {
    if let Some(run) = run().take() {
        run.end();
    }
}
