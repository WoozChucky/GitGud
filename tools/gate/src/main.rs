//! Compares the two interfaces of GitGud from outside. See README.md.

mod check;
mod cover;
mod guard;
mod load;
mod measure;
mod parts;
mod program;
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
/// `wait:500`, `click:x,y`, `move:x,y`, `wheel:x,y,delta,times`, `key:65`,
/// `scroll:x,y,speed,ms,left,top,right,bottom` (watches that region),
/// `keys:left,top,right,bottom` (forty letters, how long until each is seen), `text:abc`, `shot:name`, `memory`, `windows`, `flood:1`.
fn attempt(args: &[String]) -> Result<(), String> {
    let [world, target, out, kind, name, repos, steps @ ..] = args else {
        return Err("too few arguments".into());
    };
    let place = place(world, target, out);
    let kind = if kind == "web" { Kind::Web } else { Kind::Native };
    let repos: Vec<&str> = repos.split(',').collect();
    let scene = Scene { place: &place, kind, name, repos: &repos, marks: false, vars: Vec::new() };
    let program = scene.open()?;
    println!("window {:?} client {:?}", program.window, program.client());
    for step in steps {
        let (what, with) = step.split_once(':').unwrap_or((step, ""));
        let numbers: Vec<i32> = with.split(',').filter_map(|n| n.parse().ok()).collect();
        match what {
            "wait" => std::thread::sleep(Duration::from_millis(numbers[0] as u64)),
            "click" => drop(program.click(numbers[0], numbers[1])),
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
                let seen = parts::keys(&program, [numbers[0], numbers[1], numbers[2], numbers[3]])?;
                println!("keys {}", seen["all_first_ms"]);
            }
            "flood" => drop(std::fs::write(scene.shell().join("flood"), "")),
            _ => return Err(format!("no step {what}")),
        }
    }
    let left = program.close()?;
    println!("ended, {left} had to be stopped");
    Ok(())
}
