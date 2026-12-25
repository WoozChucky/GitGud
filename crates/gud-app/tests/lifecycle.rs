//! GitGud from start to end, as a native interface uses it: from threads that
//! know nothing of tokio, with real shells and a real socket.

mod common;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{sleep, Thread};
use std::time::{Duration, Instant};

use common::{git, init_repo, text, Events, SlowPush};
use gud_app::{Core, RunningKind, TerminalEvent, TerminalOptions};
use gud_ipc::{portfile, SocketClient, DOMAIN_ASK_PASS};
use gud_store::UiSettings;
use serde_json::json;
use tempfile::TempDir;
use tokio::runtime::{Handle, Runtime};

const LIMIT: Duration = Duration::from_secs(20);

/// A program with GitGud in it. All in this file share the port file, so they
/// take turns.
struct Program {
    core: Core,
    events: Arc<Events>,
    runtime: Option<Runtime>,
    _turn: MutexGuard<'static, ()>,
}

impl Program {
    fn new() -> Self {
        Self::with_helpers(PathBuf::new())
    }

    fn with_helpers(folder: PathBuf) -> Self {
        static TURN: Mutex<()> = Mutex::new(());
        let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let runtime = Runtime::new().unwrap();
        let (core, events) = common::core_on(runtime.handle().clone(), folder);
        assert!(Handle::try_current().is_err(), "this thread has a runtime");
        Self { core, events, runtime: Some(runtime), _turn: turn }
    }

    fn started(self) -> Self {
        self.block_on(self.core.start(self.core.handler())).unwrap();
        self
    }

    fn block_on<T>(&self, work: impl Future<Output = T>) -> T {
        self.runtime.as_ref().unwrap().block_on(work)
    }

    /// A shell that is the same everywhere, and what it says.
    fn shell(&self, folder: &Path) -> (String, Receiver<(String, TerminalEvent)>) {
        let shell = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
        let ui = UiSettings { terminal_shell: Some(shell.into()), ..UiSettings::default() };
        let profile = self.core.list_profiles().unwrap().active;
        self.core.set_ui_settings(profile.into(), UiSettings::default(), ui).unwrap();
        let (sender, said) = channel();
        let options = TerminalOptions { path: Some(text(folder)), repo: None, cols: 80, rows: 24 };
        let id = self.core.terminal_open(options, move |id, event| {
            let _ = sender.send((id.to_string(), event));
        });
        (id.unwrap(), said)
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.core.shutdown();
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

/// Waits for a task without tokio, like the executor of another interface.
fn wait<T>(task: impl Future<Output = T>) -> T {
    struct Unpark(Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut task = pin!(task);
    let start = Instant::now();
    loop {
        if let Poll::Ready(result) = task.as_mut().poll(&mut Context::from_waker(&waker)) {
            return result;
        }
        std::thread::park_timeout(LIMIT);
        assert!(start.elapsed() < LIMIT, "nothing happened");
    }
}

fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < LIMIT, "{what}");
        sleep(Duration::from_millis(10));
    }
}

/// Everything a shell says until it ends.
fn to_the_exit(id: &str, said: &Receiver<(String, TerminalEvent)>) -> Vec<u8> {
    let mut output = Vec::new();
    loop {
        let (from, event) = said.recv_timeout(LIMIT).expect("the shell did not end");
        assert_eq!(from, id);
        match event {
            TerminalEvent::Output(data) => output.extend(data),
            TerminalEvent::Exit => return output,
        }
    }
}

// ---- running commands ----

#[test]
fn run_works_from_a_thread_without_a_runtime() {
    let program = Program::new();
    let about = wait(program.core.run(|core| async move {
        tokio::time::sleep(Duration::from_millis(1)).await; // panics without one
        core.about().await // starts Git, which does too
    }));
    assert_eq!(about.unwrap().version, "1.2.3");

    let error = wait(program.core.run(|_| async { Err::<(), _>("as it is".to_string()) }));
    assert_eq!(error, Err("as it is".into()));
    let crash = wait(program.core.run(|_| async { panic!("a test") as Result<(), String> }));
    assert!(crash.unwrap_err().starts_with("GitGud ran into a problem"));
}

#[test]
fn dropping_a_task_does_not_stop_the_command() {
    let program = Program::new();
    let (go, gone) = tokio::sync::oneshot::channel::<()>();
    let (finished, end) = channel();
    drop(program.core.run(|_| async move {
        gone.await.map_err(|e| e.to_string())?;
        finished.send(()).map_err(|e| e.to_string())
    }));
    sleep(Duration::from_millis(50));
    go.send(()).expect("it stopped");
    end.recv_timeout(LIMIT).expect("it stopped");
}

#[test]
fn ordered_work_runs_in_the_order_it_was_given() {
    let program = Program::new();
    let done = Arc::new(Mutex::new(Vec::new()));
    let note = |n: u32| {
        let done = done.clone();
        program.core.run_ordered(move |_| {
            done.lock().unwrap().push(n);
            Ok(n)
        })
    };
    // Nobody waits for the first ones, which is no reason to leave them out.
    (0..999).for_each(|n| drop(note(n)));
    assert_eq!(wait(note(999)), Ok(999));
    assert!(done.lock().unwrap().iter().copied().eq(0..1000), "not in order");
}

/// "Save this setting, then run that command" works without waiting between.
#[test]
fn a_command_starts_after_the_ordered_work_before_it() {
    let program = Program::new();
    let saved = Arc::new(AtomicBool::new(false));
    drop(program.core.run_ordered({
        let saved = saved.clone();
        move |_| {
            sleep(Duration::from_millis(100));
            saved.store(true, Ordering::SeqCst);
            Ok(())
        }
    }));
    let seen = program.core.run(|_| async move { Ok(saved.load(Ordering::SeqCst)) });
    assert_eq!(wait(seen), Ok(true));
}

#[test]
fn ordered_work_goes_on_after_a_crash() {
    let program = Program::new();
    let crash = program.core.run_ordered(|_| panic!("a test") as Result<(), String>);
    let next = program.core.run_ordered(|core| core.list_recent());
    assert!(wait(crash).unwrap_err().starts_with("GitGud ran into a problem"));
    wait(next).unwrap();
}

// ---- terminals ----

#[test]
fn typed_characters_arrive_in_order() {
    let (program, folder) = (Program::new(), TempDir::new().unwrap());
    let (id, said) = program.shell(folder.path());
    let (start, end) = if cfg!(windows) {
        ("copy con typed.txt\r", "\x1a\rexit\r")
    } else {
        ("cat > typed.txt\r", "\x04exit\r")
    };
    let typed: String = (0..200).map(|n| format!("{n:04}{}", if n % 10 == 9 { '\r' } else { ' ' })).collect();
    assert_eq!(typed.len(), 1000);
    program.core.terminal_write(&id, start.as_bytes()).unwrap();
    for key in typed.bytes() {
        let id = id.clone();
        drop(program.core.run_ordered(move |core| core.terminal_write(&id, &[key])));
    }
    let id_of_end = id.clone();
    wait(program.core.run_ordered(move |core| core.terminal_write(&id_of_end, end.as_bytes()))).unwrap();
    to_the_exit(&id, &said);
    let arrived = std::fs::read_to_string(folder.path().join("typed.txt")).unwrap();
    assert_eq!(arrived.replace("\r\n", "\r").replace('\n', "\r"), typed);
}

#[test]
fn the_first_output_of_a_shell_is_kept() {
    let (program, folder) = (Program::new(), TempDir::new().unwrap());
    let (id, said) = program.shell(folder.path());
    // Nobody reads for a while. What the shell says first is still there, and
    // under the id that only came back with `terminal_open`.
    sleep(Duration::from_millis(500));
    program.core.terminal_write(&id, b"exit\r").unwrap();
    let output = String::from_utf8_lossy(&to_the_exit(&id, &said)).into_owned();
    if cfg!(windows) {
        // Windows itself speaks first, the shell a few pieces later. Where the
        // cursor is was asked and answered before anybody could see it.
        assert!(output.starts_with('\x1b'), "{output:?}");
        assert!(!output.contains("\x1b[6n"), "{output:?}");
        assert!(output.contains("Microsoft Windows"), "{output:?}");
    }
    let writing = |id: &str| program.core.terminal_write(id, b"x");
    until("the shell is still known", || writing(&id) == Err(format!("unknown terminal: {id}")));
}

// ---- start and end ----

#[test]
fn shutdown_twice_ends_shells_and_leaves_no_port_file() {
    let folder = TempDir::new().unwrap();
    let program = Program::new().started();
    let port = portfile::read().expect("no port file");
    program.block_on(SocketClient::connect(port, "cli")).unwrap();
    let (first, second) = (program.shell(folder.path()), program.shell(folder.path()));

    for _ in 0..2 {
        program.core.shutdown();
        assert!(!portfile::port_file_path().exists());
    }
    to_the_exit(&first.0, &first.1);
    to_the_exit(&second.0, &second.1);
    until("it still listens", || program.block_on(SocketClient::connect(port, "cli")).is_err());
}

#[test]
fn shutdown_does_not_wait_for_a_running_push() {
    let repo = SlowPush::new();
    let mut program = Program::new().started();
    let path = repo.path.clone();
    drop(program.core.run(move |core| async move {
        core.push_repo(path, Some("origin".into()), Some("main".into()), None).await
    }));
    until("no push started", || !repo.log().is_empty());

    let start = Instant::now();
    program.core.shutdown();
    program.runtime.take().unwrap().shutdown_background();
    assert!(start.elapsed() < Duration::from_secs(2), "it took {:?}", start.elapsed());
    assert_eq!(repo.log(), ["start"]);
    assert!(!portfile::port_file_path().exists());
    // Git is not cut off either.
    repo.let_go();
    until("Git did not go on", || repo.log() == ["start", "end"]);
}

/// The file may belong to a GitGud that was started since.
#[test]
fn helpers_get_the_port_from_the_environment() {
    let (folder, helpers) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    for name in ["gud-askpass", "gud-seqeditor", "gud-editor"] {
        let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        std::fs::write(helpers.path().join(name), "").unwrap();
    }
    let repo = init_repo(&folder);
    let hooks = folder.path().join("hooks");
    std::fs::create_dir(&hooks).unwrap();
    std::fs::write(hooks.join("pre-commit"), "#!/bin/sh\necho \"$GUD_SOCKET_PORT\" > ../port\n").unwrap();
    git(&repo, &["config", "core.hooksPath", &hooks.to_string_lossy()]);
    std::fs::write(repo.join("new.txt"), "new").unwrap();
    git(&repo, &["add", "-A"]);

    let program = Program::with_helpers(helpers.path().into()).started();
    let port = portfile::read().expect("no port file");
    let commit = program
        .core
        .run(move |core| async move { core.commit(text(&repo), "c2".into(), None, None, None, None).await });
    wait(commit).unwrap();
    assert_eq!(std::fs::read_to_string(folder.path().join("port")).unwrap().trim(), port.to_string());
}

// ---- what runs ----

#[test]
fn busy_names_a_running_clone_and_a_waiting_prompt() {
    let folder = TempDir::new().unwrap();
    let program = Program::new().started();
    assert_eq!(program.core.busy(), []);
    // A server that never answers.
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (url, parent) = (format!("git://{}/app", server.local_addr().unwrap()), text(folder.path()));
    let clone = program
        .core
        .run(move |core| async move { core.clone_repo("one".into(), url, parent, "app".into()).await });
    let _connection = server.accept().unwrap();

    let port = portfile::read().expect("no port file");
    let helper = program.runtime.as_ref().unwrap().spawn(async move {
        let mut helper = SocketClient::connect(port, DOMAIN_ASK_PASS).await.unwrap();
        let request = json!({ "s": "one", "p": 0, "f": "pw" });
        helper.request(&request).await.unwrap()
    });
    until("no prompt came", || !program.events.0.lock().unwrap().is_empty());

    let busy = program.core.busy();
    let named: Vec<_> = busy.iter().map(|running| (running.kind, running.repository.as_deref())).collect();
    let destination = text(&folder.path().join("app"));
    assert_eq!(named, [(RunningKind::Clone, Some(&*destination)), (RunningKind::Prompt, None)]);
    assert!(busy[0].since <= busy[1].since && busy[1].since <= Instant::now());

    program.block_on(program.core.prompt_cancel("one".into())).unwrap();
    until("the prompt still counts", || program.core.busy().len() == 1);
    assert_eq!(program.block_on(helper).unwrap()["e"], json!("the question for a password was cancelled"));
    program.core.cancel_clone("one".into()).unwrap();
    assert_eq!(wait(clone), Err("clone cancelled".into()));
    assert_eq!(program.core.busy(), []);
}

#[test]
fn busy_names_what_git_does_to_a_repository() {
    let repo = SlowPush::new();
    let program = Program::new();
    let path = || repo.path.clone();
    let named = || -> Vec<_> {
        program.core.busy().into_iter().map(|running| (running.kind, running.repository)).collect()
    };
    let hooks = repo.tmp.path().join("hooks");
    std::fs::copy(hooks.join("pre-push"), hooks.join("pre-commit")).unwrap();
    std::fs::write(repo.tmp.path().join("repo/src/a.txt"), "changed").unwrap();
    git(&repo.tmp.path().join("repo"), &["add", "-A"]);

    let commit = program.core.run({
        let path = path();
        move |core| async move { core.commit(path, "c2".into(), None, None, None, None).await }
    });
    until("no commit started", || repo.log().len() == 1);
    let push = program.core.run({
        let path = path();
        move |core| async move { core.push_repo(path, Some("origin".into()), Some("main".into()), None).await }
    });
    until("no push started", || repo.log().len() == 2);
    // Looking at a repository does not count.
    wait(program.core.run({
        let path = path();
        move |core| async move { core.repo_status(path).await }
    }))
    .unwrap();
    assert_eq!(named(), [(RunningKind::Change, Some(path())), (RunningKind::Remote, Some(path()))]);

    repo.let_go();
    wait(commit).unwrap();
    assert_eq!(wait(push).unwrap().code, Some(0));
    assert_eq!(named(), []);
}
