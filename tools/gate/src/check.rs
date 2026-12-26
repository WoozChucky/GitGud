//! Whether the yardstick is right: it measures a window of which everything is
//! known, and compares.

use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use crate::measure::{answers, fell_behind, frames};
use crate::program::{own_exe, to_front, Kind, Program};
use crate::screen::{ms, refresh_ms, Watch};

pub fn check(out: &Path) -> Result<(), String> {
    crate::hands::check()?;
    let refresh = refresh_ms();
    println!("the screen shows a picture every {refresh:.3} ms");
    let (mut wrong, mut tries) = (0, 0);
    let mut rounds = vec![(1500, 100), (500, 50), (0, 0)];
    while let Some((late, answer)) = rounds.pop() {
        tries += 1;
        if tries > 9 {
            return Err("the computer is too busy: the tool does not keep up".into());
        }
        let file = out.join("known.json");
        let _ = std::fs::remove_file(&file);
        let area = windows::Win32::Foundation::RECT { left: 400, top: 200, right: 1000, bottom: 900 };
        let watch = Watch::start(area)?;
        std::thread::sleep(Duration::from_millis(100));
        let arguments = format!("known \"{}\" {late} {answer}", file.display());
        let mut program = Program::start_with(Kind::Native, &own_exe(), &arguments, out, &[])?;
        program.find_window()?;
        program.keep_on_top();
        to_front(program.window);
        std::thread::sleep(Duration::from_millis(500));
        let asked = program.key(0x41);
        std::thread::sleep(Duration::from_millis(9500));
        let mut keys = Vec::new();
        for _ in 0..12 {
            keys.push(program.key(0x41));
            std::thread::sleep(Duration::from_millis(217));
        }
        let shown = watch.end()?;
        let truth: Value = serde_json::from_str(&std::fs::read_to_string(&file).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        program.close()?;

        // Its own clock says when it showed itself; the screen shows it after.
        let first = shown
            .iter()
            .find(|one| one.changed && one.at > program_start(&truth))
            .map(|one| ms(program_start(&truth), one.at));
        println!("start, {late} ms late on purpose: on the screen {first:.1?} ms after it was handed over");

        let moved: Vec<i64> =
            truth["moved"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
        let end = *moved.last().ok_or("the window has not moved")?;
        let seen = frames(&shown, (asked, end), refresh, 1000);
        let expected: Vec<u64> =
            truth["repeats"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
        let found: Vec<u64> = seen["gaps_ms"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_f64)
            .map(|gap| ((gap / refresh).round() as u64).saturating_sub(1))
            .filter(|missed| *missed > 0)
            .collect();
        // Its own notes, which also say when it was late against its will. As in
        // `frames` without the first moment.
        let later: Vec<i64> = moved.iter().copied().filter(|at| ms(asked, *at) > 250.).collect();
        let notes: Vec<u64> = later
            .windows(2)
            .map(|two| ((ms(two[0], two[1]) / refresh).round() as u64).saturating_sub(1))
            .filter(|missed| *missed > 0)
            .collect();
        println!(
            "pictures left out on purpose: {expected:?}; found: {found:?}; {} pictures; gaps p50 {} ms, p99 {} ms; moved {} px, right are {}; merged {}, the tool was at most {} ms behind; its own notes: {notes:?}",
            seen["pictures"], seen["p50"], seen["p99"], seen["moved_px"], (moved.len() as i64 - 15) * 10, seen["tool_merged"], seen["tool_latest_ms"],
        );
        if fell_behind(&seen) {
            println!("The tool fell behind, for which a run would be marked as disturbed. Once more.");
            rounds.push((late, answer));
            continue;
        }
        wrong += usize::from(found != expected && found != notes);
        let (first, _, none) = answers(&shown, &keys, keys[11] + (keys[11] - keys[10]));
        let shortest = first.iter().copied().fold(f64::MAX, f64::min);
        println!("keys answered {answer} ms late on purpose: seen after {first:.1?} ms, {none} not at all");
        wrong += usize::from(none > 0 || shortest < answer as f64 || shortest > answer as f64 + 3. * refresh);
    }
    if wrong > 0 {
        return Err(format!("{wrong} of 6 do not fit"));
    }
    println!("everything fits");
    Ok(())
}

fn program_start(truth: &Value) -> i64 {
    truth["shown_at"].as_i64().unwrap_or(0)
}
