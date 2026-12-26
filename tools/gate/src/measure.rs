//! What is made of the pictures of the screen.

use std::time::{Duration, Instant};

use serde_json::{json, Value};
use windows::Win32::System::Threading::{
    CreateWaitableTimerExW, SetWaitableTimer, WaitForSingleObject, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
    INFINITE, TIMER_ALL_ACCESS,
};

use crate::program::{round, Program};
use crate::screen::{hole, moved, ms, now, Shown};

/// Of sorted or unsorted numbers the one that `share` of all do not exceed.
pub fn at(values: &[f64], share: f64) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    if sorted.is_empty() {
        return f64::NAN;
    }
    let index = (share * sorted.len() as f64).ceil() as usize;
    sorted[index.clamp(1, sorted.len()) - 1]
}

pub fn spread(values: &[f64]) -> Value {
    json!({ "n": values.len(), "p50": round(at(values, 0.5)), "p90": round(at(values, 0.9)), "p99": round(at(values, 0.99)), "max": round(at(values, 1.)) })
}

/// Calls `each` every `step` milliseconds, for `time` milliseconds. Exact
/// enough that something new has come before every refresh.
pub fn steadily(step: i64, time: u64, mut each: impl FnMut(u32)) {
    let timer = unsafe {
        CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0)
            .expect("Windows has timers")
    };
    let start = Instant::now();
    let mut count = 0;
    while start.elapsed() < Duration::from_millis(time) {
        let next = Duration::from_millis(u64::from(count) * step as u64);
        if let Some(wait) = next.checked_sub(start.elapsed()) {
            let due = -(wait.as_nanos() as i64 / 100).max(1);
            unsafe {
                if SetWaitableTimer(timer, &due, 0, None, None, false).is_ok() {
                    WaitForSingleObject(timer, INFINITE);
                }
            }
        }
        each(count);
        count += 1;
    }
    unsafe {
        let _ = windows::Win32::Foundation::CloseHandle(timer);
    }
}

/// Turns the wheel all the time: `speed` pixels of the page a second, down when
/// it is more than 0. Returns from when to when.
pub fn scroll(program: &Program, (x, y): (i32, i32), speed: i32, time: u64) -> (i64, i64) {
    const STEP: i64 = 4;
    // A notch is 120, and 100 pixels of the history or 50 of a file in both
    // programs. What is left of a step goes to the next.
    let from = now();
    let (mut wanted, mut sent) = (0f64, 0);
    steadily(STEP, time, |_| {
        wanted -= f64::from(speed) * STEP as f64 / 1e3 * 1.2;
        let by = wanted as i32 - sent;
        sent += by;
        program.wheel(x, y, by);
    });
    (from, now())
}

/// How the pictures followed each other while something had to move all the
/// time. Every refresh of the screen should have shown something new.
pub fn frames(shown: &[Shown], (from, to): (i64, i64), refresh: f64, most_empty: usize) -> Value {
    // The first moment belongs to the start of the movement.
    let part: Vec<&Shown> = shown.iter().filter(|one| ms(from, one.at) > 250. && one.at <= to).collect();
    let new: Vec<&&Shown> = part.iter().filter(|one| one.changed).collect();
    // Pictures that Windows has merged for this tool were on the screen, but
    // nobody knows whether they were new. They count as such, for both programs.
    let mut merged = 0;
    let mut gaps = Vec::new();
    // From the picture that was there when the time began: who stands still at
    // the start or the end is as late as in the middle.
    let mut last =
        shown.iter().rfind(|one| one.changed && one.at >= from && ms(from, one.at) <= 250.).map(|one| one.at);
    if last.is_none() {
        last = Some(from);
    }
    for one in &part {
        merged += one.merged;
        if !one.changed {
            continue;
        }
        if let Some(last) = last {
            let gap = ms(last, one.at);
            let pieces = f64::from(merged + 1).min((gap / refresh).round().max(1.));
            gaps.extend(std::iter::repeat_n(gap / pieces, pieces as usize));
        }
        (last, merged) = (Some(one.at), 0);
    }
    let stood = last.map_or(0., |last| ms(last, to));
    if stood > refresh * 2.5 {
        gaps.push(stood);
    }
    let missed: f64 = gaps.iter().map(|gap| ((gap / refresh).round() - 1.).max(0.)).sum();
    let steps: Vec<Option<i32>> =
        new.windows(2).map(|two| moved(&two[0].lines, &two[1].lines, 450)).collect();
    let empty: Vec<usize> = new.iter().map(|one| hole(&one.lines)).collect();
    let mut value = spread(&gaps);
    let more = json!({
        "pictures": new.len(),
        "refreshes": gaps.len() as f64 + missed,
        "refreshes_without_a_new_picture": missed,
        "share_without_percent": round(missed / (gaps.len() as f64 + missed).max(1.) * 100.),
        "late": gaps.iter().filter(|gap| **gap > refresh * 1.5).count(),
        "very_late": gaps.iter().filter(|gap| **gap > refresh * 3.5).count(),
        "pictures_with_a_hole": empty.iter().filter(|lines| **lines > most_empty).count(),
        "stood_at_the_end_ms": round(stood),
        "highest_hole_px": empty.iter().max(),
        "moved_px": steps.iter().flatten().map(|by| i64::from(by.abs())).sum::<i64>(),
        "steps_not_recognised": steps.iter().filter(|by| by.is_none()).count(),
        // How well the tool itself kept up. Merged ones it has not seen.
        "tool_merged": part.iter().map(|one| one.merged).sum::<u32>(),
        "tool_latest_ms": round(part.iter().map(|one| ms(one.at, one.got)).fold(0., f64::max)),
        "steps_px": steps,
        "gaps_ms": gaps.iter().map(|gap| round(*gap)).collect::<Vec<_>>(),
    });
    for (name, content) in more.as_object().into_iter().flatten() {
        value[name] = content.clone();
    }
    value
}

/// Whether the tool itself was too slow to be believed: `check` has shown that it
/// then finds gaps that were not there. Half a refresh is still in time.
pub fn fell_behind(frames: &Value) -> bool {
    frames["tool_merged"].as_u64() > Some(2) || frames["tool_latest_ms"].as_f64() > Some(8.)
}

/// How much two pictures have in common, by lines of pixels.
fn alike(one: &[u64], other: &[u64]) -> f64 {
    let drawn = one.iter().zip(other).filter(|(a, b)| **a != 0 || **b != 0);
    let (same, all) = drawn.fold((0, 0), |(same, all), (a, b)| (same + usize::from(a == b), all + 1));
    if all == 0 {
        1.
    } else {
        same as f64 / all as f64
    }
}

/// For each moment something was asked for: how long until the first change was
/// on the screen, and until it was complete, which is what it looked like when
/// the next one was asked for.
pub fn answers(shown: &[Shown], asked: &[i64], end: i64) -> (Vec<f64>, Vec<f64>, usize) {
    let (mut first, mut complete, mut none) = (Vec::new(), Vec::new(), 0);
    for (index, from) in asked.iter().enumerate() {
        let to = asked.get(index + 1).copied().unwrap_or(end);
        let new: Vec<&Shown> =
            shown.iter().filter(|one| one.changed && one.at > *from && one.at < to).collect();
        let (Some(begin), Some(last)) = (new.first(), new.last()) else {
            none += 1;
            continue;
        };
        first.push(ms(*from, begin.at));
        let done = new.iter().find(|one| alike(&one.lines, &last.lines) >= 0.99).unwrap_or(last);
        complete.push(ms(*from, done.at));
    }
    (first, complete, none)
}

/// When the content of a program that starts was there, compared with what it
/// looked like in the end.
pub fn start(shown: &[Shown], from: i64) -> Result<Value, String> {
    let new: Vec<&Shown> = shown.iter().filter(|one| one.changed && one.at > from).collect();
    let last = new.last().ok_or("nothing was shown")?;
    if last.lines.iter().filter(|line| **line != 0).count() < 100 {
        return Err("there are no commits on the screen".into());
    }
    let when = |share: f64| {
        new.iter().find(|one| alike(&one.lines, &last.lines) >= share).map(|one| round(ms(from, one.at)))
    };
    Ok(
        json!({ "window_ms": round(ms(from, new[0].at)), "commits_ms": when(0.8), "complete_ms": when(0.99), "pictures": new.len() }),
    )
}
