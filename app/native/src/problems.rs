//! What goes wrong inside of GPUI. It only writes that to the log, and goes on
//! as if nothing had happened: its window may then be empty. So errors are
//! counted, and what cannot be repaired ends the program.

use std::sync::atomic::{AtomicUsize, Ordering};

use gud_app::lifecycle::handover;
use gud_app::problems;

use crate::alive;

/// Exit codes, for whoever started the program.
pub mod exit {
    /// The program must not be started like this.
    pub const USAGE: i32 = 64;
    /// The graphics device is gone and did not come back.
    pub const DEVICE_LOST: i32 = 70;
    /// A panic left GPUI in a state in which it draws nothing any more.
    pub const STUCK: i32 = 71;
    /// Nothing can be drawn on this computer.
    pub const CANNOT_DRAW: i32 = 73;
}

static DRAWING_ERRORS: AtomicUsize = AtomicUsize::new(0);

/// How many errors there were while drawing. If it did not change, what was
/// drawn meanwhile is on the screen.
pub fn drawing_errors() -> usize {
    DRAWING_ERRORS.load(Ordering::Relaxed)
}

struct Log;

/// GPUI's errors have no target when it comes from crates.io, only the file
/// they were written in.
fn is_from(record: &log::Record, places: &[&str]) -> bool {
    let from = [record.file().unwrap_or_default(), record.target()];
    places.iter().any(|place| from.iter().any(|from| from.contains(place)))
}

impl log::Log for Log {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) || !is_from(record, &["gpui"]) {
            return;
        }
        let text = record.args().to_string();
        // The kit asks for a font that nobody has, to learn which one comes
        // instead.
        if text.contains("gpui-kit-font-that-is-not-installed") {
            return;
        }
        if record.level() == log::Level::Error {
            if is_from(record, &["gpui_platform_windows", "gpui_renderer_d3d11"]) {
                DRAWING_ERRORS.fetch_add(1, Ordering::Relaxed);
            }
            problems::note(&format!("window: {text}"));
        } else {
            eprintln!("GitGud: {text}");
        }
    }

    fn flush(&self) {}
}

/// Before anything else, so that nothing goes unnoticed.
pub fn watch() {
    problems::note_panics();
    let note = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        note(info);
        let thread = std::thread::current();
        let text = info.payload().downcast_ref::<String>().cloned().unwrap_or_default();
        if ends_drawing(thread.name(), &text) {
            // The window would stay as it is for ever.
            alive::failed("the graphics device is gone");
            if alive::reopens() {
                if let Err(e) = handover::reopen(&crate::start::folder()) {
                    problems::note(&format!("GitGud does not open again: {e}"));
                }
            }
            std::process::exit(exit::DEVICE_LOST);
        }
    }));
    if log::set_logger(&Log).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
}

/// Whether nothing is drawn any more after this panic: the thread that asks for
/// every frame is GPUI's, and it panics when it cannot get the device back.
fn ends_drawing(thread: Option<&str>, text: &str) -> bool {
    thread == Some("VSyncProvider") || text.starts_with("Device lost")
}

#[cfg(test)]
mod tests {
    use log::{Level, Log as _, Record};

    use super::*;

    #[test]
    fn errors_are_counted_by_the_file_they_come_from() {
        let folder = tempfile::tempdir().unwrap();
        std::env::set_var("GUD_CONFIG_DIR", folder.path());
        let say = |level, file, text: &str| {
            let before = drawing_errors();
            let args = format_args!("{text}");
            Log.log(&Record::builder().level(level).file(Some(file)).target("").args(args).build());
            drawing_errors() - before
        };
        let renderer = "registry/src/gpui_renderer_d3d11-0.3.0/src/renderer.rs";
        assert_eq!(say(Level::Error, renderer, "Presenting swap chain failed"), 1);
        assert_eq!(say(Level::Warn, renderer, "slow"), 0);
        assert_eq!(say(Level::Error, "registry/src/gpui-0.3.0/src/window.rs", "a view is gone"), 0);
        assert_eq!(say(Level::Error, "somewhere/else.rs", "no"), 0);
    }

    #[test]
    fn some_panics_leave_a_window_that_is_never_drawn_again() {
        assert!(ends_drawing(Some("VSyncProvider"), "any"));
        assert!(ends_drawing(Some("main"), "Device lost: Failed to recover"));
        assert!(!ends_drawing(Some("main"), "index out of bounds"));
        assert!(!ends_drawing(None, ""));
    }
}
