//! Stands for a GitGud program in tests: does what `gitgud.exe` does about
//! further starts, and prints it. Its arguments are those of a start, so how
//! it behaves comes from the environment variable `PROBE`:
//!
//! - `plain`: uses the names of a GitGud without a folder of its own
//! - `late`: is not ready for what waits until it reads "go"
//! - `leaving`: stops taking anything, but goes on until it reads "go". It
//!   still handles its messages, as a program does whose window closes
//! - `asking`: tells before it looks for another GitGud
//! - `message`: only gives another GitGud its message, as if it had been able
//!   to open the mutex
//! - `low`, `low message`: has fewer rights than a program the user starts,
//!   which is then to it what one of an administrator is to the user's
//! - `frozen`: never looks at its messages
//! - `close`: ends a GitGud that does not answer, and tries again
//! - `run`: stands for a run of the native program instead, see `native_run`
//! - `look`: looks after such runs, as every start of GitGud does
//!
//! Started with `/UPDATE` it stands for an installer: it only keeps what the
//! settings folder has at that moment, as `installer-saw.json`, and what it was
//! asked, as `installer-heard.json`.
//!
//! Otherwise it ends with its standard input, and in any case after a minute.

#[cfg(windows)]
fn main() {
    use std::process::exit;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::{sleep, spawn};
    use std::time::Duration;

    use gud_app::lifecycle::instance::{Acquired, Instance};
    use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, PM_REMOVE};

    if std::env::args().any(|arg| arg == "/UPDATE") {
        let folder = gud_store::Settings::dir();
        let heard: Vec<String> = std::env::args().skip(1).collect();
        std::fs::write(folder.join("installer-heard.json"), serde_json::to_vec(&heard).unwrap()).unwrap();
        let kept = std::fs::read(folder.join("ui-state.json")).unwrap_or_default();
        std::fs::write(folder.join("installer-saw.part"), kept).unwrap();
        std::fs::rename(folder.join("installer-saw.part"), folder.join("installer-saw.json")).unwrap();
        return;
    }

    static GO: AtomicBool = AtomicBool::new(false);

    spawn(|| {
        sleep(Duration::from_secs(60));
        exit(9);
    });
    let mode = std::env::var("PROBE").unwrap_or_default();
    match &*mode {
        "run" => return native_run(),
        "look" => return look(),
        _ => {}
    }
    spawn(|| {
        for line in std::io::stdin().lines() {
            GO.store(line.is_ok_and(|line| line == "go"), Ordering::SeqCst);
        }
        exit(0);
    });

    if let Some(mode) = mode.strip_prefix("low") {
        // For windows, the rights a process was started with count.
        give_up_rights();
        let mut again = std::process::Command::new(std::env::current_exe().unwrap());
        again.args(std::env::args_os().skip(1)).env("PROBE", mode.trim_start());
        exit(again.status().unwrap().code().unwrap_or(9));
    }
    if mode == "asking" {
        println!("asking");
    }
    let acquire = || {
        let (args, cwd) = (std::env::args_os().collect(), std::env::current_dir().unwrap_or_default());
        match &*mode {
            "plain" => Instance::acquire_plain(args, cwd),
            "message" => Instance::hand_over(args, cwd).expect("no window to give it to"),
            _ => Instance::acquire(args, cwd),
        }
    };
    let mut acquired = acquire();
    if mode == "close" {
        if let Acquired::Silent(owner) = acquired {
            println!("closed {}", owner.is_some_and(|owner| owner.close()));
            acquired = acquire();
        }
    }
    let instance = match acquired {
        Acquired::First(instance) => instance,
        Acquired::Forwarded => return println!("forwarded"),
        Acquired::Elevated => return println!("elevated"),
        Acquired::Silent(owner) => return println!("silent {}", owner.is_some()),
    };
    println!("first");

    let go = || GO.load(Ordering::SeqCst);
    let run_until = |done: &dyn Fn() -> bool| {
        while !done() {
            let mut message = Default::default();
            // SAFETY: `message` lives as long as the calls.
            while unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
                unsafe { DispatchMessageW(&message) };
            }
            sleep(Duration::from_millis(5));
        }
    };
    match &*mode {
        "frozen" => {
            while !go() {
                sleep(Duration::from_millis(5));
            }
        }
        "late" => run_until(&go),
        _ => {}
    }
    GO.store(false, Ordering::SeqCst);
    instance.on_start(|targets| println!("{}", serde_json::to_string(&targets).unwrap_or_default()));
    if mode == "leaving" {
        instance.leave();
        println!("leaving");
        return run_until(&go);
    }
    run_until(&go);
}

/// A run of the native program: says when it goes on, then does what it reads,
/// and says so. Without an "end" it was a crash.
#[cfg(windows)]
fn native_run() {
    use gud_app::lifecycle::interface::{NativeRun, Stage};

    let run = NativeRun::begin("1.2.3");
    println!("runs");
    for line in std::io::stdin().lines().map_while(Result::ok) {
        match &*line {
            "ready" => run.reached(Stage::Ready),
            "end" => return run.end(),
            _ => run.failed(&line),
        }
        println!("{line}");
    }
    std::process::exit(9);
}

/// Often, to meet the native programs that start or end meanwhile.
#[cfg(windows)]
fn look() {
    use gud_app::lifecycle::interface::{decide_now, Interface};

    for _ in 0..100 {
        decide_now(Some(Interface::Native), std::path::Path::new(""), || false, "1.2.3");
    }
    println!("looked");
}

/// Takes the integrity level "low", as a browser does for its pages.
#[cfg(windows)]
fn give_up_rights() {
    use std::ptr::null_mut;

    use windows_sys::Win32::Security::{
        CreateWellKnownSid, SetTokenInformation, TokenIntegrityLevel, WinLowLabelSid, SID_AND_ATTRIBUTES,
        TOKEN_ADJUST_DEFAULT, TOKEN_MANDATORY_LABEL,
    };
    use windows_sys::Win32::System::SystemServices::SE_GROUP_INTEGRITY;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let (mut token, mut sid, mut size) = (null_mut(), [0u32; 17], 68);
    // SAFETY: `sid` has room for `size` bytes, the most one can have, and all
    // of it lives as long as the calls. The token is closed with the process.
    unsafe {
        assert_ne!(OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_DEFAULT, &mut token), 0);
        let sid = sid.as_mut_ptr().cast();
        assert_ne!(CreateWellKnownSid(WinLowLabelSid, null_mut(), sid, &mut size), 0);
        let attributes = SE_GROUP_INTEGRITY as u32;
        let label = TOKEN_MANDATORY_LABEL { Label: SID_AND_ATTRIBUTES { Sid: sid, Attributes: attributes } };
        let length = std::mem::size_of_val(&label) as u32;
        let done = SetTokenInformation(token, TokenIntegrityLevel, (&raw const label).cast(), length);
        assert_ne!(done, 0, "{}", std::io::Error::last_os_error());
    }
}

#[cfg(not(windows))]
fn main() {}
