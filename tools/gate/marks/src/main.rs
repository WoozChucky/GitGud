//! Writes one line for each frame to the file `GATE_MARKS`: `draw` or `present`,
//! when it began on the clock of the measurement, and how long it took in
//! milliseconds.
#![windows_subsystem = "windows"]

use std::io::Write;
use std::time::{Duration, Instant};

use gpui::profiler::{set_trace_enabled, FrameEvent, FrameTimingCollector};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

fn main() {
    if let Some(file) = std::env::var_os("GATE_MARKS") {
        set_trace_enabled(true);
        let mut frames = FrameTimingCollector::new();
        std::thread::spawn(move || {
            let Ok(mut out) = std::fs::File::create(file) else { return };
            let (start, (count, each)) = (Instant::now(), clock());
            let at =
                |time: Instant| count + (time.saturating_duration_since(start).as_secs_f64() * each) as i64;
            let ms = |time: Duration| time.as_secs_f64() * 1e3;
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let mut text = String::new();
                for frame in frames.collect_unseen() {
                    text += &match frame {
                        FrameEvent::Draw(draw) => {
                            format!("draw {} {:.3}\n", at(draw.draw_start), ms(draw.draw_duration()))
                        }
                        FrameEvent::Present(done) => {
                            format!("present {} {:.3}\n", at(done.present_start), ms(done.present_duration()))
                        }
                    };
                }
                let _ = out.write_all(text.as_bytes());
            }
        });
    }
    std::process::exit(gitgud_native::start::run());
}

fn clock() -> (i64, f64) {
    let (mut count, mut each) = (0, 0);
    // SAFETY: two numbers that live as long as the calls.
    unsafe { (QueryPerformanceCounter(&mut count), QueryPerformanceFrequency(&mut each)) };
    (count, each as f64)
}
