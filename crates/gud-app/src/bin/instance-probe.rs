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
//! - `relay N`: is a whole GitGud without a window, which changes to another one
//!   N times, see `relay`
//! - `launch`: opens such a one, as `gitgud.exe` does with the native program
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
        "launch" => return launch(),
        _ => {}
    }
    if let Some(times) = mode.strip_prefix("relay ") {
        return relay(times.parse().unwrap());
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
            handle_messages();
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

/// Of the windows of this thread, as far as there are any now.
#[cfg(windows)]
fn handle_messages() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, PM_REMOVE};

    let mut message = Default::default();
    // SAFETY: `message` lives as long as the calls.
    while unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
        unsafe { DispatchMessageW(&message) };
    }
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

#[cfg(windows)]
const VERSION: &str = "1.2.3";
/// It ends by itself before that is over.
#[cfg(windows)]
const FOR_EVER: std::time::Duration = std::time::Duration::from_secs(600);

/// Short, for a new program that never answers.
#[cfg(windows)]
fn limits() -> gud_app::lifecycle::handover::Limits {
    use std::time::Duration;

    let short = std::env::var_os("HEIR").is_some_and(|heir| heir == "silent" || heir == "mute");
    let limit = Duration::from_secs(if short { 2 } else { 50 });
    gud_app::lifecycle::handover::Limits { able: limit, ready: limit }
}

#[cfg(windows)]
fn launch() {
    use gud_app::lifecycle::handover::open_with;
    use gud_app::lifecycle::instance::{Acquired, Instance};

    let (args, cwd) = (std::env::args_os().collect(), std::env::current_dir().unwrap());
    let Acquired::First(instance) = Instance::acquire(args, cwd) else { panic!("there is another one") };
    std::env::set_var("PROBE", "relay 0");
    match open_with(&instance, &std::env::current_exe().unwrap(), VERSION, limits()) {
        Ok(()) => println!("opened it"),
        Err(e) => {
            println!("failed: {e}, left with {:?}", instance.targets());
            // The web interface would open now.
            instance.on_start(|targets| println!("asked for {targets:?}"));
            while !gud_store::Settings::dir().join("stop").exists() {
                handle_messages();
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }
}

/// What the main thread has to do for the one that changes the interface.
#[cfg(windows)]
type Job = Box<dyn FnOnce(&gud_app::lifecycle::instance::Instance) + Send>;

#[cfg(windows)]
struct Leaving(std::sync::mpsc::Sender<Job>);

#[cfg(windows)]
impl Leaving {
    fn run(&self, job: impl FnOnce(&gud_app::lifecycle::instance::Instance) + Send + 'static) {
        let (done, is_done) = std::sync::mpsc::channel();
        let job: Job = Box::new(move |instance| {
            job(instance);
            let _ = done.send(());
        });
        self.0.send(job).unwrap();
        is_done.recv().unwrap();
    }
}

#[cfg(windows)]
impl gud_app::lifecycle::handover::Leaving for Leaving {
    fn hold(&self) {
        self.run(|_| ());
    }

    fn leave(&self) {
        self.run(|instance| instance.leave());
        if std::env::var_os("HEIR").is_some_and(|heir| heir == "orphan") {
            // Everything is released by whoever is gone.
            std::process::exit(4);
        }
    }

    fn go_on(&self) {
        self.run(|instance| instance.come_back());
    }
}

/// Says what it opens. Ends when the file `stop` is in the settings folder. It
/// leaves a draft and a tab before it changes, and says what it finds of them.
/// How it takes over comes from the variable `HEIR`:
///
/// - `early`, `late`, `last`: ends before it is able, after everything is its
///   own, or a second after it wrote the file `waits`, right before it is ready
/// - `marks`: leaves the mark of a run that did not end, as the native program
/// - `silent`, `mute`: does not say that it is able, or that it is ready
/// - `slow`: writes the file `waits`, and is able once there is a file `go`
/// - `other`: is of another version
/// - `stuck`: the old one waits for a disk that never answers, with the settings
/// - `orphan`: the old one ends as soon as nothing is its own any more
#[cfg(windows)]
fn relay(times: u32) {
    use std::process::exit;
    use std::sync::{mpsc, Arc};
    use std::thread::{sleep, spawn};
    use std::time::Duration;

    use gud_app::lifecycle::handover::{exit as codes, switch_with, Incoming};
    use gud_app::lifecycle::instance::{Acquired, Instance};
    use gud_app::lifecycle::interface::{Interface, NativeRun};
    use gud_app::{Core, CoreOptions, Event, EventSink};
    use gud_store::{Session, SessionTab};

    struct Said;

    impl EventSink for Said {
        fn send(&self, event: Event) {
            if let Event::OpenRepo { path } = event {
                println!("opened {path}");
            }
        }
    }

    let heir = std::env::var("HEIR").unwrap_or_default();
    let is_new = std::env::var_os("GITGUD_HANDOVER").is_some();
    let version = if is_new && heir == "other" { "1.2.4" } else { VERSION };
    let Ok(incoming) = Incoming::take(version) else { exit(codes::OTHER_VERSION) };
    let environment = std::process::Command::new("cmd").args(["/c", "set"]).output().unwrap();
    assert!(!String::from_utf8_lossy(&environment.stdout).contains("GITGUD_HANDOVER"), "it is passed on");
    // As the native program does before it is able.
    let _run = (is_new && heir == "marks").then(|| NativeRun::begin(VERSION));
    let (instance, ready) = match incoming {
        Some(incoming) => {
            match &*heir {
                "early" => exit(5),
                "silent" => sleep(FOR_EVER),
                "slow" => {
                    let file = |name| gud_store::Settings::dir().join(name);
                    std::fs::write(file("waits"), "").unwrap();
                    while !file("go").exists() {
                        sleep(Duration::from_millis(5));
                    }
                    incoming.able();
                }
                _ => incoming.able(),
            }
            incoming.released().unwrap();
            if heir == "late" {
                // Whoever looks for a GitGud must not find the one that goes.
                exit(if gud_ipc::portfile::read().is_none() { 6 } else { 7 });
            }
            let (instance, ready) = incoming.take_over();
            (instance, Some(ready))
        }
        None => {
            let (args, cwd) = (std::env::args_os().collect(), std::env::current_dir().unwrap());
            let Acquired::First(instance) = Instance::acquire(args, cwd) else { panic!("not the first") };
            (instance, None)
        }
    };
    if ready.is_some() && heir == "mute" {
        sleep(FOR_EVER);
    }

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let core = Core::new(CoreOptions {
        events: Arc::new(Said),
        runtime: runtime.handle().clone(),
        helpers: Default::default(),
        version: VERSION,
        interface: Interface::Web,
        opened: Vec::new(),
    });
    runtime.block_on(core.start(core.handler())).unwrap();
    let opening = core.clone();
    instance.on_start(move |targets| opening.open(targets));
    let draft = || core.ui_state_all().unwrap().values.get("gg.draft.a").cloned();
    let tabs = || core.get_settings().unwrap().session.unwrap_or_default().tabs;
    if ready.is_some() {
        let tabs: Vec<_> = tabs().into_iter().map(|tab| tab.path).collect();
        println!("found {} {}", draft().unwrap_or_default(), tabs.join(","));
    }
    if let Some(ready) = ready {
        if heir == "last" {
            std::fs::write(gud_store::Settings::dir().join("waits"), "").unwrap();
            // It would hear of a start, if that came here.
            for _ in 0..200 {
                handle_messages();
                sleep(Duration::from_millis(5));
            }
            exit(6);
        }
        ready.tell(&instance);
    }
    for path in core.take_pending_open() {
        println!("opened {path}");
    }
    println!("ready");

    let (jobs, to_do) = mpsc::channel();
    let (end, has_ended) = mpsc::channel();
    if times > 0 {
        let core = core.clone();
        std::env::set_var("PROBE", format!("relay {}", times - 1));
        let text = serde_json::json!({ "title": format!("half {times}") });
        core.ui_state_set("gg.draft.a".into(), text).unwrap();
        let tab = SessionTab { path: format!("C:/tab{times}"), ..SessionTab::default() };
        core.set_session(Session { tabs: vec![tab], active: None }, "default".into()).unwrap();
        if heir == "stuck" {
            let (core, (has, waits)) = (core.clone(), mpsc::channel());
            spawn(move || {
                core.update_settings("default", |_| {
                    has.send(()).unwrap();
                    sleep(Duration::from_secs(600));
                })
            });
            waits.recv().unwrap();
        }
        spawn(move || {
            let program = std::env::current_exe().unwrap();
            match switch_with(&core, &program, Interface::Native, &Leaving(jobs), limits()) {
                Ok(()) => end.send(()).unwrap(),
                Err(e) => println!("failed: {e}"),
            }
        });
    }
    let stop = gud_store::Settings::dir().join("stop");
    while !stop.exists() && has_ended.try_recv().is_err() {
        to_do.try_iter().for_each(|job| job(&instance));
        handle_messages();
        sleep(Duration::from_millis(1));
    }
    // An old one must not write over what the new one has by now.
    core.ui_state_set("gg.draft.a".into(), "too late".into()).unwrap();
    let tab = SessionTab { path: "C:/too-late".into(), ..SessionTab::default() };
    if heir != "stuck" {
        let _ = core.set_session(Session { tabs: vec![tab], active: None }, "default".into());
    }
    core.shutdown();
    exit(0);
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
