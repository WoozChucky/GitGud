//! GitGud from start to end, as a native interface uses it: from threads that
//! know nothing of tokio.

mod common;

use std::future::Future;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{sleep, Thread};
use std::time::{Duration, Instant};

use gud_app::Core;
use tokio::runtime::{Handle, Runtime};

const LIMIT: Duration = Duration::from_secs(20);

/// A program with GitGud in it. All in this file share the settings, so they
/// take turns.
struct Program {
    core: Core,
    runtime: Option<Runtime>,
    _turn: MutexGuard<'static, ()>,
}

impl Program {
    fn new() -> Self {
        static TURN: Mutex<()> = Mutex::new(());
        let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let runtime = Runtime::new().unwrap();
        let (core, _) = common::core_on(runtime.handle().clone(), PathBuf::new());
        assert!(Handle::try_current().is_err(), "this thread has a runtime");
        Self { core, runtime: Some(runtime), _turn: turn }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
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
