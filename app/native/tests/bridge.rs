//! Work that goes to a real core, and answers that may come too late.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use gitgud_native::app::AppModel;
use gitgud_native::bridge::{Bridge, Ticket};
use gpui_kit::{Entity, TestAppContext};
use gud_app::Event;
use tokio::runtime::Runtime;
use tokio::sync::oneshot;

/// A folder of its own for the settings, and the threads of the core.
fn runtime() -> &'static Runtime {
    static START: OnceLock<(tempfile::TempDir, Runtime)> = OnceLock::new();
    let (_, runtime) = START.get_or_init(|| {
        let folder = tempfile::tempdir().unwrap();
        std::env::set_var("GUD_CONFIG_DIR", folder.path());
        (folder, Runtime::new().unwrap())
    });
    runtime
}

fn model(cx: &mut TestAppContext) -> Entity<AppModel> {
    cx.executor().allow_parking();
    let bridge = Bridge::new(runtime().handle().clone());
    cx.update(|cx| AppModel::new(bridge, cx))
}

/// The core works on threads that the test cannot step.
fn until(cx: &mut TestAppContext, what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        std::thread::sleep(Duration::from_millis(1));
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn an_answer_only_arrives_while_it_is_for_something(cx: &mut TestAppContext) {
    let model = model(cx);
    let answers = Rc::new(RefCell::new(Vec::new()));
    let ran = Arc::new(AtomicUsize::new(0));
    let mut ends = Vec::new();
    let mut ask = |name: &'static str, ticket: Ticket, cx: &mut TestAppContext| {
        let (end, ended) = oneshot::channel::<()>();
        ends.push(end);
        let (answers, ran) = (answers.clone(), ran.clone());
        model.update(cx, |model, cx| {
            let work = move |_| async move {
                ended.await.map_err(|e| e.to_string())?;
                ran.fetch_add(1, Ordering::SeqCst);
                Ok(name)
            };
            let bridge = model.bridge().clone();
            bridge.call(ticket, work, move |_, answer, _| answers.borrow_mut().push(answer.unwrap()), cx);
        });
    };
    let open = |path: &str, cx: &mut TestAppContext| {
        model.update(cx, |model, cx| {
            let tab = model.open(Path::new(path), cx);
            tab.read(cx).repo.read(cx).ticket().and_also(model.ticket())
        })
    };

    let (closed, kept) = (open("a", cx), open("b", cx));
    ask("closed tab", closed, cx);
    ask("open tab", kept, cx);
    model.update(cx, |model, cx| model.close(0, cx));
    // The same repository again is another opening.
    let again = open("a", cx);
    ask("opened again", again, cx);
    ask("whole program", Ticket::always(), cx);
    for end in ends.drain(..) {
        end.send(()).unwrap();
    }
    until(cx, "all commands run", || ran.load(Ordering::SeqCst) == 4 && answers.borrow().len() == 3);
    answers.borrow_mut().sort_unstable();
    assert_eq!(*answers.borrow(), ["open tab", "opened again", "whole program"]);
}

#[gpui_kit::test]
fn nothing_of_the_last_profile_arrives_in_the_next(cx: &mut TestAppContext) {
    let model = model(cx);
    let answers = Rc::new(RefCell::new(Vec::new()));
    let ask = |name: &'static str, cx: &mut TestAppContext| {
        let answers = answers.clone();
        model.update(cx, |model, cx| {
            let (bridge, ticket) = (model.bridge().clone(), model.ticket());
            bridge.call_ordered(ticket, |_| Ok(()), move |_, _, _| answers.borrow_mut().push(name), cx);
        });
    };
    model.update(cx, |model, cx| drop(model.open(Path::new("a"), cx)));
    ask("before", cx);
    model.update(cx, |model, cx| model.switched_profile(cx));
    ask("after", cx);
    until(cx, "the second answer", || !answers.borrow().is_empty());
    assert_eq!(*answers.borrow(), ["after"]);
    model.read_with(cx, |model, _| assert!(model.workspaces().is_empty() && model.active().is_none()));
}

#[gpui_kit::test]
fn tabs_are_opened_once_and_closed(cx: &mut TestAppContext) {
    let model = model(cx);
    let open = |path: &str, cx: &mut TestAppContext| {
        model.update(cx, |model, cx| drop(model.open(Path::new(path), cx)));
    };
    let shown = |cx: &mut TestAppContext| {
        model.read_with(cx, |model, cx| {
            let path = model.active()?.read(cx).repo.read(cx).path.clone();
            Some((path.display().to_string(), model.workspaces().len()))
        })
    };
    for path in ["a", "b", "c", "b"] {
        open(path, cx);
    }
    assert_eq!(shown(cx), Some(("b".into(), 3)));
    model.update(cx, |model, cx| model.close(0, cx));
    assert_eq!(shown(cx), Some(("b".into(), 2)), "the shown one stays");
    model.update(cx, |model, cx| model.close(0, cx));
    assert_eq!(shown(cx), Some(("c".into(), 1)));
    model.update(cx, |model, cx| model.close(5, cx));
    model.update(cx, |model, cx| model.close(0, cx));
    assert_eq!(shown(cx), None);
}

#[gpui_kit::test]
fn events_arrive_in_order_and_with_few_updates(cx: &mut TestAppContext) {
    let model = model(cx);
    let (seen, updates) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(0)));
    let _events = cx.update(|cx| {
        let seen = seen.clone();
        cx.subscribe(&model, move |_, event: &Event, _| {
            if let Event::TerminalOutput { data, .. } = event {
                seen.borrow_mut().extend_from_slice(data);
            }
        })
    });
    let _updates = cx.update(|cx| {
        let updates = updates.clone();
        cx.observe(&model, move |_, _| *updates.borrow_mut() += 1)
    });
    let events = model.read_with(cx, |model, _| model.bridge().core().events().clone());
    let shell = std::thread::spawn(move || {
        for at in 0..10_000u32 {
            events.send(Event::TerminalOutput { id: "t".into(), data: at.to_le_bytes().into() });
        }
    });
    shell.join().unwrap();
    until(cx, "all output", || seen.borrow().len() == 40_000);
    let wanted: Vec<u8> = (0..10_000u32).flat_map(u32::to_le_bytes).collect();
    assert_eq!(*seen.borrow(), wanted);
    assert_eq!(*updates.borrow(), 0, "an event alone redraws nothing");
}
