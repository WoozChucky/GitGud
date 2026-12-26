//! One GitGud hands over to another. `instance-probe` stands for both programs;
//! the real ones are started by `tools/test-switch.ps1`.
#![cfg(windows)]

mod common;

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use common::SlowPush;
use gud_app::lifecycle::handover::{switch, switch_with, Leaving, Limits, Refused, SwitchError};
use gud_app::lifecycle::interface::{Interface, Stage};
use gud_app::terminals::{TerminalEvent, TerminalOptions};
use gud_app::{Core, RunningKind};
use gud_store::UiSettings;
use serde_json::json;
use tempfile::TempDir;

const PROBE: &str = env!("CARGO_BIN_EXE_instance-probe");
const LIMIT: Duration = Duration::from_secs(60);

/// A GitGud for itself, and all programs that take over from it. Each says what
/// it does in the same place.
struct Relay {
    folder: TempDir,
    first: Child,
    lines: Receiver<String>,
}

impl Relay {
    /// Changes that many times; `heir` says how the new ones behave.
    fn start(times: u32, heir: &str) -> Self {
        Self::start_as(&format!("relay {times}"), heir, &[])
    }

    fn start_as(mode: &str, heir: &str, args: &[&str]) -> Self {
        let folder = TempDir::new().unwrap();
        let mut first = probe(folder.path(), mode)
            .args(args)
            .env("HEIR", heir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (sender, lines) = channel();
        let output = BufReader::new(first.stdout.take().unwrap());
        thread::spawn(move || output.lines().map_while(Result::ok).try_for_each(|line| sender.send(line)));
        Self { folder, first, lines }
    }

    fn says(&self) -> String {
        self.lines.recv_timeout(LIMIT).expect("nobody says anything")
    }

    fn says_all<const N: usize>(&self, expected: [&str; N]) {
        assert_eq!(expected.map(|_| self.says()), expected);
    }

    /// Everybody ends, and says the rest. One that goes on would be heard of
    /// too: they all write to the same place, which closes with the last one.
    /// The limit is shorter than the minute after which each ends by itself.
    fn end(&self) -> Vec<String> {
        std::fs::write(self.folder.path().join("stop"), "").unwrap();
        let mut rest = Vec::new();
        loop {
            match self.lines.recv_timeout(LIMIT / 3) {
                Ok(line) => rest.push(line),
                Err(RecvTimeoutError::Disconnected) => return rest,
                Err(RecvTimeoutError::Timeout) if thread::panicking() => return rest,
                Err(RecvTimeoutError::Timeout) => panic!("somebody goes on; said so far: {rest:?}"),
            }
        }
    }

    fn file(&self, name: &str) -> serde_json::Value {
        let file = std::fs::read(self.folder.path().join(name)).unwrap_or_default();
        serde_json::from_slice(&file).unwrap_or_default()
    }

    fn start_again(&self, folder: &str) -> String {
        start_again(self.folder.path(), folder)
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = self.end();
        let _ = self.first.wait();
    }
}

/// What another start of GitGud comes to.
fn start_again(config: &Path, folder: &str) -> String {
    let mut start =
        probe(config, "").arg(link(folder)).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut line = String::new();
    BufReader::new(start.stdout.take().unwrap()).read_line(&mut line).unwrap();
    drop(start.stdin.take()); // should it be the first, it ends
    start.wait().unwrap();
    line.trim().to_owned()
}

fn probe(config: &Path, mode: &str) -> Command {
    let mut probe = Command::new(PROBE);
    probe.env("GUD_CONFIG_DIR", config).env("PROBE", mode);
    probe
}

/// It is asked for whether or not it is there.
fn link(folder: &str) -> String {
    format!("gitgud://repo/C:/{folder}")
}

#[test]
fn fifty_switches_lose_no_folder() {
    let relay = Relay::start(50, "");
    assert_eq!(relay.says(), "ready");
    let is_over = AtomicBool::new(false);
    let (mut opened, mut ready) = (Vec::new(), 0);
    let config = relay.folder.path().to_owned();
    let asked = thread::scope(|scope| {
        let starts = scope.spawn(|| {
            let mut count = 0;
            while !is_over.load(Ordering::SeqCst) {
                assert_eq!(start_again(&config, &format!("n {count}")), "forwarded");
                count += 1;
            }
            count
        });
        while ready < 50 {
            let line = relay.lines.recv_timeout(LIMIT);
            let Ok(line) = line else {
                is_over.store(true, Ordering::SeqCst);
                panic!("it stopped after {ready} switches");
            };
            match line.strip_prefix(r"opened C:\n ") {
                Some(number) => opened.push(number.parse::<u32>().unwrap()),
                None if line == "ready" => ready += 1,
                None => assert!(line.starts_with("found "), "{line}"),
            }
        }
        is_over.store(true, Ordering::SeqCst);
        starts.join().unwrap()
    });
    // Nobody ends before that: what waited during the last change comes after it.
    while opened.len() < asked as usize {
        let line = relay.lines.recv_timeout(LIMIT);
        let Ok(line) = line else { break };
        opened.extend(line.strip_prefix(r"opened C:\n ").map(|number| number.parse::<u32>().unwrap()));
    }
    let rest = relay.end();
    assert!(!rest.iter().any(|line| line.starts_with("opened")), "one came twice: {rest:?}");
    opened.sort();
    assert!(asked > 50, "only {asked} starts");
    assert_eq!(opened, (0..asked).collect::<Vec<_>>());
}

#[test]
fn drafts_and_tabs_are_there_afterwards() {
    let relay = Relay::start(2, "");
    relay.says_all([
        "ready",
        r#"found {"title":"half 2"} C:/tab2"#,
        "ready",
        r#"found {"title":"half 1"} C:/tab1"#,
        "ready",
    ]);
    // Each old one had something to write after that, which nobody wants.
    relay.end();
    assert_eq!(relay.file("ui-state.json")["values"]["gg.draft.a"], "too late", "the last one is alone");
    let relay = Relay::start(1, "");
    relay.says_all(["ready", r#"found {"title":"half 1"} C:/tab1"#, "ready"]);
    thread::sleep(Duration::from_millis(700)); // longer than the old one takes to write
    assert_eq!(relay.file("ui-state.json")["values"]["gg.draft.a"], json!({ "title": "half 1" }));
    let settings = std::fs::read_to_string(relay.folder.path().join("settings.toml")).unwrap();
    assert!(settings.contains("C:/tab1") && !settings.contains("too-late"), "{settings}");
    assert_eq!(relay.file("interface.json")["interface"], "native");
    // The old one leaves the file with the port to the new one.
    assert!(relay.file("ipc.json")["port"].as_u64().is_some(), "gud does not find the new one");
}

/// What the old one does when the new one does not take over: it goes on, takes
/// what is asked for, and nothing was chosen.
fn stays(heir: &str, reason: &str) -> Relay {
    let relay = Relay::start(1, heir);
    relay.says_all(["ready", &format!("failed: interface: failed: {reason}")]);
    assert_eq!(relay.start_again("one"), "forwarded");
    assert_eq!(relay.says(), r"opened C:\one");
    assert_eq!(relay.file("interface.json"), serde_json::Value::Null);
    assert!(relay.file("ipc.json")["port"].as_u64().is_some(), "gud does not find it any more");
    let failures = &relay.file("native-run.json")["failures"];
    assert_eq!(failures[0]["reason"], reason);
    assert_eq!(failures[0]["stage"], json!(Stage::Starting));
    relay
}

#[test]
fn the_new_one_dies_before_able() {
    stays("early", "it ended with the code 0x5");
    stays("other", "it is of another version");
}

#[test]
fn the_new_one_dies_after_released() {
    let relay = stays("late", "it ended with the code 0x6");
    // It writes its files again.
    relay.end();
    assert_eq!(relay.file("ui-state.json")["values"]["gg.draft.a"], "too late");
}

/// What is opened right before the new one can be seen, and dies: neither has it
/// got lost, nor did anybody hear that GitGud does not answer.
#[test]
fn what_is_asked_for_before_the_new_one_dies_is_for_the_old_one() {
    let relay = Relay::start(1, "last");
    assert_eq!(relay.says(), "ready");
    assert_eq!(relay.says(), r#"found {"title":"half 1"} C:/tab1"#);
    let start = Instant::now();
    while !relay.folder.path().join("waits").exists() {
        assert!(start.elapsed() < LIMIT, "it does not take over");
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(relay.start_again("one"), "forwarded");
    let mut said = [relay.says(), relay.says()];
    said.sort();
    assert_eq!(said, ["failed: interface: failed: it ended with the code 0x6", r"opened C:\one"]);
}

#[test]
fn the_new_one_never_answers() {
    stays("silent", "it did not answer in time");
    stays("mute", "it did not answer in time");
}

/// The old one would open it, and then end with it.
#[test]
fn what_is_asked_for_meanwhile_is_for_the_new_one() {
    let relay = Relay::start(1, "slow");
    assert_eq!(relay.says(), "ready");
    let file = |name| relay.folder.path().join(name);
    let start = Instant::now();
    while !file("waits").exists() {
        assert!(start.elapsed() < LIMIT, "nobody was started");
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(relay.start_again("one"), "forwarded");
    std::fs::write(file("go"), "").unwrap();
    relay.says_all([r#"found {"title":"half 1"} C:/tab1"#, "ready", r"opened C:\one"]);
}

/// Such as another profile on a disk that is gone. Leaving is what helps.
#[test]
fn settings_that_never_come_keep_nobody_from_changing() {
    let relay = Relay::start(1, "stuck");
    relay.says_all(["ready", r#"found {"title":"half 1"} C:/tab1"#, "ready"]);
    relay.end();
}

#[test]
fn the_old_one_dies_after_released() {
    let relay = Relay::start(1, "orphan");
    relay.says_all(["ready", r#"found {"title":"half 1"} C:/tab1"#, "ready"]);
    assert_eq!(relay.start_again("one"), "forwarded");
    assert_eq!(relay.says(), r"opened C:\one");
}

#[test]
fn what_a_start_was_to_open_goes_along() {
    let launch = Relay::start_as("launch", "", &[&link("one"), &link("50% \u{fc} & b")]);
    let mut said = [launch.says(), launch.says(), launch.says(), launch.says(), launch.says()];
    said.sort();
    let expected =
        ["found null ", r"opened C:\50% ü & b", r"opened C:\one", "opened it", "ready"].map(String::from);
    assert_eq!(said, expected);
    assert_eq!(launch.start_again("two"), "forwarded");
    assert_eq!(launch.says(), r"opened C:\two");
}

#[test]
fn a_start_keeps_what_it_was_to_open_when_it_fails() {
    for heir in ["early", "late"] {
        let launch = Relay::start_as("launch", heir, &[&link("one")]);
        let said = launch.says();
        assert!(said.starts_with("failed: it ended") && said.ends_with(r#"left with ["C:\\one"]"#), "{said}");
        assert_eq!(launch.says(), "asked for []");
        assert_eq!(launch.start_again("two"), "forwarded");
        assert_eq!(launch.says(), r#"asked for ["C:\\two"]"#);
    }
}

// ---- in this process ----

/// Notes what it is told.
#[derive(Default)]
struct Told(Mutex<Vec<&'static str>>);

impl Told {
    fn all(&self) -> Vec<&'static str> {
        self.0.lock().unwrap().clone()
    }
}

impl Leaving for Told {
    fn hold(&self) {
        self.0.lock().unwrap().push("hold");
    }

    fn leave(&self) {
        self.0.lock().unwrap().push("leave");
    }

    fn go_on(&self) {
        self.0.lock().unwrap().push("go on");
    }
}

/// The folder of the settings, the variables for the program that is started and
/// what counts as a failure are the same for all tests in this process.
static ALONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// How the program behaves that is started next, see the probe.
fn heir(how: &str) {
    std::env::set_var("PROBE", "relay 0");
    std::env::set_var("HEIR", how);
}

const SHORT: Limits = Limits { able: Duration::from_secs(5), ready: Duration::from_secs(5) };

/// A program that ends at once.
fn nothing() -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\where.exe")
}

/// Nothing is started or touched, and no answer is lost.
async fn is_refused(core: &Core, expected: Refused) {
    let core = core.clone();
    let (error, told) = tokio::task::spawn_blocking(move || {
        let told = Told::default();
        (switch_with(&core, Path::new("not there"), Interface::Native, &told, SHORT), told.all())
    })
    .await
    .unwrap();
    assert_eq!(error, Err(SwitchError::Refused(expected)));
    assert_eq!(told, [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_switch_is_refused_while_git_works() {
    let _alone = ALONE.lock().await;
    let push = SlowPush::new();
    let (core, _) = common::core();
    let pushing = core.run({
        let path = push.path.clone();
        move |core| async move { core.push_repo(path, Some("origin".into()), Some("main".into()), None).await }
    });
    push.started().await;
    is_refused(&core, Refused::Git).await;
    push.let_go();
    pushing.await.unwrap();

    // Ended by now, so the program itself is what is missing.
    let gone = core.clone();
    let error = tokio::task::spawn_blocking(move || switch(&gone, Interface::Native, &Told::default()));
    let missing = Refused::NotInstalled("gitgud-native.exe is missing".into());
    assert_eq!(error.await.unwrap(), Err(missing.into()));
}

/// GitGud fetches by itself, which may begin while the new one starts.
#[tokio::test(flavor = "multi_thread")]
async fn what_begins_meanwhile_keeps_the_interface() {
    let _alone = ALONE.lock().await;
    struct Pushes(Told, Core, SlowPush);
    impl Leaving for Pushes {
        fn hold(&self) {
            let path = self.2.path.clone();
            drop(self.1.run(move |core| async move {
                core.push_repo(path, Some("origin".into()), Some("main".into()), None).await
            }));
            tokio::runtime::Handle::current().block_on(self.2.started());
        }
        fn leave(&self) {
            self.0.leave();
        }
        fn go_on(&self) {
            self.0.go_on();
        }
    }
    let (core, _) = common::core();
    heir("marks");
    let me = Pushes(Told::default(), core.clone(), SlowPush::new());
    let (error, me) = tokio::task::spawn_blocking(move || {
        (
            switch_with(
                &me.1,
                Path::new(PROBE),
                Interface::Native,
                &me,
                Limits { able: LIMIT, ready: LIMIT },
            ),
            me,
        )
    })
    .await
    .unwrap();
    assert_eq!(error, Err(SwitchError::Refused(Refused::Git)));
    assert_eq!(me.0.all(), ["go on"]);
    // The new program was ended on purpose. Its mark would count at the next
    // start.
    let mark = std::fs::read_to_string(common::config().join("native-alive.json")).unwrap();
    assert_eq!(mark, "");
    me.2.let_go();
    common::until("the push does not end", || core.busy().is_empty()).await;
}

/// Once the other one has everything, this program ends as soon as that can be
/// seen: a commit, a push or a comment would be cut off.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_begins_after_everything_was_let_go() {
    let _alone = ALONE.lock().await;
    struct Begins(Core, String, Mutex<Vec<String>>);
    impl Leaving for Begins {
        fn hold(&self) {}
        fn leave(&self) {
            let (core, path) = (&self.0, || self.1.clone());
            let block = |work| tokio::runtime::Handle::current().block_on(work);
            let commit =
                block(
                    core.run({
                        let path = path();
                        move |core| async move {
                            core.commit(path, "c2".into(), Some(true), None, None, None).await
                        }
                    }),
                );
            let push = block(core.run({
                let path = path();
                move |core| async move {
                    core.push_repo(path, Some("origin".into()), Some("main".into()), None).await.map(drop)
                }
            }));
            let stage = block(core.run({
                let path = path();
                move |core| async move { core.stage_files(path, vec![]).await }
            }));
            let all = [commit, push, stage].map(|done| done.expect_err("it began"));
            self.2.lock().unwrap().extend(all);
        }
        fn go_on(&self) {}
    }
    let (core, _) = common::core();
    heir("late");
    let (push, limits) = (SlowPush::new(), Limits { able: LIMIT, ready: LIMIT });
    let me = Begins(core.clone(), push.path.clone(), Mutex::default());
    let (error, me) = tokio::task::spawn_blocking(move || {
        (switch_with(&me.0, Path::new(PROBE), Interface::Native, &me, limits), me)
    })
    .await
    .unwrap();
    assert!(matches!(error, Err(SwitchError::Failed(_))), "{error:?}");
    assert_eq!(*me.2.lock().unwrap(), ["GitGud is changing to its other interface"; 3]);
    assert_eq!(push.log(), [""; 0]);
    // It goes on after all.
    core.stage_files(push.path.clone(), vec![]).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_switch_at_the_same_time_is_refused() {
    let _alone = ALONE.lock().await;
    struct Slow(Mutex<Receiver<()>>);
    impl Leaving for Slow {
        fn hold(&self) {
            self.0.lock().unwrap().recv().unwrap();
        }
        fn leave(&self) {}
        fn go_on(&self) {}
    }
    let (core, _) = common::core();
    let (go, wait) = channel();
    let first = tokio::task::spawn_blocking({
        let core = core.clone();
        move || switch_with(&core, &nothing(), Interface::Native, &Slow(Mutex::new(wait)), SHORT)
    });
    common::until("it does not begin", || core.busy().len() == 1).await;
    assert_eq!(core.busy()[0].kind, RunningKind::Switch);
    is_refused(&core, Refused::Switch).await;
    let error = SwitchError::Refused(Refused::Switch).to_string();
    assert_eq!(error, "busy: switch", "it is not Git that works");
    // Nor does an update begin now.
    go.send(()).unwrap();
    assert!(matches!(first.await.unwrap(), Err(SwitchError::Failed(_))));
    assert_eq!(core.busy(), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_that_cannot_be_saved_keeps_the_interface() {
    let _alone = ALONE.lock().await;
    let (core, _) = common::core();
    core.ui_state_set("gg.draft.b".into(), json!({ "title": "half" })).unwrap();
    // Nobody can replace a folder by a file.
    let file = common::config().join("ui-state.json");
    common::until("it is not written", || file.is_file()).await;
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    core.ui_state_set("gg.draft.b".into(), json!({ "title": "half of it" })).unwrap();
    let told = tokio::task::spawn_blocking({
        let core = core.clone();
        move || {
            let told = Told::default();
            let error = switch_with(&core, &nothing(), Interface::Native, &told, SHORT);
            assert_eq!(error, Err(SwitchError::Refused(Refused::UnsavedText)));
            told.all()
        }
    });
    let told = told.await.unwrap();
    std::fs::remove_dir(&file).unwrap();
    assert_eq!(told, ["hold", "go on"]);
    let written = || std::fs::read_to_string(&file).is_ok_and(|text| text.contains("half of it"));
    common::until("it is not saved later", written).await;
}

/// The disk is full only once the new one is there.
#[tokio::test(flavor = "multi_thread")]
async fn a_text_that_cannot_be_saved_at_the_last_moment_stops_the_change() {
    let _alone = ALONE.lock().await;
    let (core, _) = common::core();
    core.ui_state_set("gg.draft.c".into(), json!({ "title": "half" })).unwrap();
    heir("slow");
    let (file, waits, go) =
        (common::config().join("ui-state.json"), common::config().join("waits"), common::config().join("go"));
    let late = thread::spawn({
        let (core, file, waits, go) = (core.clone(), file.clone(), waits.clone(), go.clone());
        move || {
            let start = Instant::now();
            while !waits.exists() {
                assert!(start.elapsed() < LIMIT, "nobody was started");
                thread::sleep(Duration::from_millis(5));
            }
            // Nobody can replace a folder by a file.
            std::fs::remove_file(&file).unwrap();
            std::fs::create_dir(&file).unwrap();
            core.ui_state_set("gg.draft.c".into(), json!({ "title": "half of it" })).unwrap();
            std::fs::write(go, "").unwrap();
        }
    });
    let changing = core.clone();
    let (error, told) = tokio::task::spawn_blocking(move || {
        let (told, limits) = (Told::default(), Limits { able: LIMIT, ready: LIMIT });
        (switch_with(&changing, Path::new(PROBE), Interface::Web, &told, limits), told.all())
    })
    .await
    .unwrap();
    late.join().unwrap();
    std::fs::remove_dir(&file).unwrap();
    std::fs::remove_file(waits).unwrap();
    std::fs::remove_file(go).unwrap();
    assert_eq!(error, Err(SwitchError::Refused(Refused::UnsavedText)));
    assert_eq!(told, ["hold", "go on"]);
    let written = || std::fs::read_to_string(&file).is_ok_and(|text| text.contains("half of it"));
    common::until("it is not saved later", written).await;
}

/// They would run on without a window. A change that is refused before that
/// keeps them.
#[tokio::test(flavor = "multi_thread")]
async fn shells_end_with_the_interface_and_not_before() {
    struct Listens(Mutex<Receiver<()>>, Mutex<Vec<&'static str>>);
    impl Leaving for Listens {
        fn hold(&self) {}
        fn leave(&self) {
            let has_ended = self.0.lock().unwrap().recv_timeout(LIMIT).is_ok();
            self.1.lock().unwrap().push(if has_ended { "ended" } else { "runs on" });
        }
        fn go_on(&self) {}
    }
    let _alone = ALONE.lock().await;
    let (core, _) = common::core();
    let profile = core.list_profiles().unwrap().active;
    let ui = UiSettings { terminal_shell: Some("cmd.exe".into()), ..UiSettings::default() };
    core.set_ui_settings(profile.into(), UiSettings::default(), ui).unwrap();
    let (end, has_ended) = channel();
    let options = TerminalOptions { path: None, repo: None, cols: 80, rows: 24 };
    let shell = core
        .terminal_open(options, move |_, event| {
            if let TerminalEvent::Exit = event {
                let _ = end.send(());
            }
        })
        .unwrap();
    // Whoever asks before a change has to know of programs, not of shells.
    assert!(!core.terminals_at_work());
    core.terminal_write(&shell, b"ping -n 60 127.0.0.1\r").unwrap();
    common::until("the program is not seen", || core.terminals_at_work()).await;

    let me = Listens(Mutex::new(has_ended), Mutex::default());
    let error = tokio::task::spawn_blocking({
        let core = core.clone();
        move || {
            let refused = switch_with(&core, &nothing(), Interface::Web, &me, SHORT);
            assert!(matches!(refused, Err(SwitchError::Failed(_))), "{refused:?}");
            assert!(core.terminals_at_work(), "it was ended although nobody could take over");
            heir("late");
            let limits = Limits { able: LIMIT, ready: LIMIT };
            let error = switch_with(&core, Path::new(PROBE), Interface::Web, &me, limits);
            assert_eq!(*me.1.lock().unwrap(), ["ended"]);
            error
        }
    });
    assert!(matches!(error.await.unwrap(), Err(SwitchError::Failed(_))));
    assert!(!core.terminals_at_work());
}
