//! Compares the two interfaces of GitGud from outside. See README.md.

mod check;
mod cover;
mod guard;
mod hands;
mod load;
mod measure;
mod pages;
mod parts;
mod program;
mod samples;
mod scene;
mod screen;
mod shell;
mod summary;

use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};

use program::Kind;
use scene::{Place, Scene};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let (true, Some(folder)) = (args.is_empty(), std::env::var_os("GATE_SHELL")) {
        return shell::run(Path::new(&folder));
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let result = match args.first().map(String::as_str) {
        Some("run") => run(&args[1..]),
        Some("summary") => summary::write(Path::new(&args[1])),
        Some("guard") => guard::guard(&args[1..]),
        Some("check") => check::check(Path::new(&args[1])),
        Some("try") => attempt(&args[1..]),
        Some("known") => {
            cover::known(Path::new(&args[1]), args[2].parse().unwrap(), args[3].parse().unwrap())
                .map_err(|e| e.to_string())
        }
        _ => Err("see README.md".into()),
    };
    if let Err(problem) = result {
        eprintln!("gate: {problem}");
        std::process::exit(1);
    }
}

fn place(world: &str, target: &str, out: &str) -> Place {
    let target = PathBuf::from(target);
    Place {
        world: world.into(),
        out: out.into(),
        web: target.join("gitgud.exe"),
        native: target.join("gitgud-native.exe"),
        marks: target.join("gate-marks.exe"),
    }
}

/// `run WORLD TARGET OUT RUNS IDLE-SECONDS PARTS`
fn run(args: &[String]) -> Result<(), String> {
    let [world, target, out, runs, idle, parts] = args else { return Err("too few arguments".into()) };
    let number = |text: &String| text.parse().map_err(|_| format!("{text} is not a number"));
    // With the script that has started it this ends too, and with this, through
    // their job, all programs.
    if let Some(parent) = std::env::var("GATE_PARENT").ok().and_then(|id| id.parse().ok()) {
        std::thread::spawn(move || {
            guard::wait_for(parent);
            std::process::exit(1);
        });
    }
    // Whichever window has the keyboard. The keys this tool sends are messages
    // and do not show here.
    std::thread::spawn(|| {
        let mut held = 0;
        while held < 10 {
            std::thread::sleep(Duration::from_millis(100));
            let down = unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE.0)) } < 0;
            held = if down { held + 1 } else { 0 };
        }
        eprintln!("gate: ended with Escape");
        std::process::exit(1);
    });
    // Nothing of the caller's may change how WebView2 runs.
    // SAFETY: the threads above do not read the environment.
    unsafe { std::env::remove_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS") };
    let parts = parts.split(',').map(String::from).collect();
    parts::Gate::new(place(world, target, out), number(runs)?, number(idle)? as u64, parts)?.all()?;
    summary::write(Path::new(out))
}

/// `try WORLD TARGET OUT web|native SCENE REPOS STEPS...` starts one program and
/// does what the steps say, to see what the places of a scene are:
/// `wait:500`, `click:x,y`, `right:x,y`, `move:x,y`, `wheel:x,y,delta,times`, `key:65`,
/// `scroll:x,y,speed,ms,left,top,right,bottom` (watches that region),
/// `keys:left,top,right,bottom` (forty letters, how long until each is seen),
/// `clicks:12` (on so many commits of the history, how long until the details of
/// each are there), `letters:2000,2,1` (so many, one every so many milliseconds,
/// 1 while a branch comes and goes; what that costs others), `still:2000,2,1` (the
/// same without the letters), `minimise`, `threads:seconds` (what each thread of the program does),
/// `samples:seconds` (where the main thread is when it is not waiting),
/// `text:abc`, `shot:name`, `memory`, `windows`, `flood:1`, `do:git add a.txt` (runs
/// that in the last repository), `count:name` (how many processes the program has
/// started since the last count, and when that was; with `GIT_TRACE2_EVENT` set to a
/// folder, Git writes there which they were).
fn attempt(args: &[String]) -> Result<(), String> {
    let [world, target, out, kind, name, repos, steps @ ..] = args else {
        return Err("too few arguments".into());
    };
    let place = place(world, target, out);
    let kind = if kind == "web" { Kind::Web } else { Kind::Native };
    let repos: Vec<&str> = repos.split(',').collect();
    // With the marks of GPUI, `keys` also says where the time goes.
    let marks = std::env::var("GATE_MARKS").ok().filter(|_| kind == Kind::Native);
    let scene = Scene {
        place: &place,
        kind,
        name,
        repos: &repos,
        marks: marks.is_some(),
        vars: Vec::new(),
        settings: "",
    };
    let program = scene.open()?;
    println!("window {:?} client {:?}", program.window, program.client());
    let mut counted = 0;
    for step in steps {
        let (what, with) = step.split_once(':').unwrap_or((step, ""));
        let numbers: Vec<i32> = with.split(',').filter_map(|n| n.parse().ok()).collect();
        match what {
            "wait" => std::thread::sleep(Duration::from_millis(numbers[0] as u64)),
            "click" => drop(program.click(numbers[0], numbers[1])),
            "right" => program.right_click(numbers[0], numbers[1]),
            "move" => program.mouse_to(numbers[0], numbers[1]),
            "wheel" => {
                for _ in 0..numbers[3] {
                    program.wheel(numbers[0], numbers[1], numbers[2]);
                    std::thread::sleep(Duration::from_millis(8));
                }
            }
            "key" => drop(program.key(numbers[0] as u16)),
            "text" => {
                for letter in with.to_uppercase().bytes() {
                    program.key(u16::from(letter));
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            "shot" => scene::picture(&program, &place.out.join(format!("{with}.png")))?,
            "memory" => println!("{:#}", program.memory()),
            "windows" => println!("{:#?}", program::child_windows(program.window)),
            "scroll" => {
                let area = scene::on_screen(&program, [numbers[4], numbers[5], numbers[6], numbers[7]]);
                let watch = screen::Watch::start(area)?;
                std::thread::sleep(Duration::from_millis(100));
                let times =
                    measure::scroll(&program, (numbers[0], numbers[1]), numbers[2], numbers[3] as u64);
                let mut seen = measure::frames(&watch.end()?, times, screen::refresh_ms(), usize::MAX);
                (seen["from"], seen["to"]) = (times.0.into(), times.1.into());
                println!("seen {seen}");
            }
            "keys" => {
                let (seen, asked) =
                    parts::keys_and_when(&program, [numbers[0], numbers[1], numbers[2], numbers[3]])?;
                println!("keys {} median {}", seen["all_first_ms"], seen["first_ms"]["p50"]);
                if let Some(marks) = &marks {
                    std::thread::sleep(Duration::from_millis(700));
                    way(&std::fs::read_to_string(marks).unwrap_or_default(), &asked, &seen);
                }
            }
            "letters" | "still" => {
                let text = |index: i32| {
                    if what == "still" {
                        '\0'
                    } else {
                        char::from(b'a' + (index * 7 % 26) as u8)
                    }
                };
                let text: String = (0..numbers[0]).map(text).collect();
                letters(&place, &program, &text, numbers[1] as u64, numbers[2] == 1)?;
            }
            "clicks" => println!("clicks {}", parts::clicks(&program, numbers[0])?),
            "minimise" => parts::minimise(&program),
            "samples" => {
                let id = program.processes()[0];
                let of = load::threads(id).into_keys().find(|thread| load::thread_name(*thread) == "main");
                samples::take(id, of.unwrap_or(0), numbers[0] as u64);
            }
            "threads" => threads(&program, numbers[0] as u64),
            "do" => {
                let mut run = std::process::Command::new("cmd");
                run.args(["/c", with]).current_dir(place.repo(repos.last().unwrap_or(&"shop")));
                run.env("GIT_CONFIG_GLOBAL", place.world.join("gitconfig")).env_remove("GIT_TRACE2_EVENT");
                let ended = run.status().map_err(|e| e.to_string())?;
                if !ended.success() {
                    return Err(format!("{with}: {ended}"));
                }
            }
            "count" => {
                let all = program.processor().1;
                let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
                let at = at.unwrap_or_default().as_millis();
                println!(
                    "count {}",
                    serde_json::json!({ "name": with, "started": all - counted, "at": at as u64 })
                );
                counted = all;
            }
            "flood" => drop(std::fs::write(scene.shell().join("flood"), "")),
            _ => return Err(format!("no step {what}")),
        }
    }
    let left = program.close()?;
    println!("ended, {left} had to be stopped");
    Ok(())
}

/// Where the time from a key to its picture goes, with the marks of GPUI: until
/// drawing begins, until the picture is handed over, until it is shown.
fn way(marks: &str, asked: &[i64], seen: &serde_json::Value) {
    let line = |what: &str| -> Vec<(i64, f64)> {
        let of = marks.lines().filter_map(|line| line.strip_prefix(what)?.trim().split_once(' '));
        of.filter_map(|(at, took)| Some((at.parse().ok()?, took.parse().ok()?))).collect()
    };
    let (draws, presents) = (line("draw"), line("present"));
    let shown = seen["all_first_ms"].as_array().cloned().unwrap_or_default();
    let mut parts = [Vec::new(), Vec::new(), Vec::new()];
    for (index, at) in asked.iter().enumerate() {
        let Some((draw, _)) = draws.iter().find(|(draw, _)| draw > at) else { continue };
        let Some((present, took)) = presents.iter().find(|(present, _)| present >= draw) else { continue };
        let done = screen::ms(*at, *present) + took;
        parts[0].push(screen::ms(*at, *draw));
        parts[1].push(done - screen::ms(*at, *draw));
        parts[2].push(shown.get(index).and_then(serde_json::Value::as_f64).unwrap_or(0.) - done);
    }
    for (name, times) in
        ["key until drawing", "drawing and handing over", "until it is shown"].iter().zip(&parts)
    {
        println!("{name}: {}", measure::spread(times));
    }
}

/// What typing costs the program with all it starts, and Windows Defender, which
/// looks at every file that is written and every program that starts.
fn letters(
    place: &Place,
    program: &program::Program,
    text: &str,
    every: u64,
    branches: bool,
) -> Result<(), String> {
    let (used, started) = program.processor();
    let load = load::Load::start();
    let clock = screen::now();
    let (changes, _) = parts::type_all(place, program, text, every, branches)?;
    // The last change is read half a second later.
    std::thread::sleep(Duration::from_millis(2500));
    let took = screen::ms(clock, screen::now());
    let load = load.end();
    let (used_after, started_after) = program.processor();
    let of = |name: &str| load["busiest_percent_of_a_core"][name].as_f64().unwrap_or(0.) * took / 1e5;
    println!(
        "letters {}",
        serde_json::json!({ "letters": text.trim_matches('\0').len(), "every_ms": every, "seconds": program::round(took / 1e3),
            "branch_changes": changes, "processes_started": started_after - started,
            "program_seconds": program::round((used_after - used) / 1e3),
            "defender_seconds": program::round(of("MsMpEng.exe")),
            "others_percent": load["others_percent"] })
    );
    Ok(())
}

/// What the threads of the program itself do while nothing happens.
fn threads(program: &program::Program, seconds: u64) {
    let id = program.processes()[0];
    let (before, (all_before, started)) = (load::threads(id), program.processor());
    std::thread::sleep(Duration::from_secs(seconds));
    let time = seconds as f64;
    let (all_after, ended) = program.processor();
    let mut all = Vec::new();
    for (thread, now) in load::threads(id) {
        let old = before.get(&thread).copied().unwrap_or(load::Thread { used: 0., woken: 0 });
        all.push((now.used - old.used, now.woken.wrapping_sub(old.woken), load::thread_name(thread)));
    }
    let sum: f64 = all.iter().map(|one| one.0).sum();
    println!(
        "threads: {:.3} % of a core, with all other processes {:.1} %, {} processes started",
        sum / time / 10.,
        (all_after - all_before) / time / 10.,
        ended - started
    );
    all.sort_by_key(|one| std::cmp::Reverse(one.1));
    for (used, woken, name) in all.iter().filter(|one| one.1 > 0) {
        println!("  {:>7.3} %  {:>7.1} times a second  {name}", used / time / 10., f64::from(*woken) / time);
    }
}
