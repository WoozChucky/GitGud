//! Work that goes to a real core, and answers that may come too late.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use common::place::{until, Place};
use common::Ui;
use gitgud_native::app::AppModel;
use gitgud_native::bridge::Ticket;
use gitgud_native::soon;
use gpui_kit::{
    div, App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, TestAppContext, Window,
};
use gud_app::Event;
use gud_store::ProfileDraft;
use tokio::sync::oneshot;

struct Nothing(FocusHandle);

impl Focusable for Nothing {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

impl Render for Nothing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn open(model: &Entity<AppModel>, path: &str, cx: &mut TestAppContext) {
    model.update(cx, |model, cx| model.open(path, cx));
    until(cx, "the repository is open", |cx| {
        model.read_with(cx, |model, _| model.tabs().active() == Some(path))
    });
}

#[gpui_kit::test]
fn an_answer_only_arrives_while_it_is_for_something(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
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
    let (a, b) = (place.repo("a"), place.repo("b"));
    let open = |path: &str, cx: &mut TestAppContext| {
        open(&model, path, cx);
        model.read_with(cx, |model, cx| model.repo(path).unwrap().read(cx).ticket().and_also(model.ticket()))
    };

    let (closed, kept) = (open(&a, cx), open(&b, cx));
    ask("closed tab", closed, cx);
    ask("open tab", kept, cx);
    model.update(cx, |model, cx| model.close(&a, cx));
    // The same repository again is another opening.
    let again = open(&a, cx);
    ask("opened again", again, cx);
    ask("whole program", Ticket::always(), cx);
    for end in ends.drain(..) {
        end.send(()).unwrap();
    }
    until(cx, "all commands run", |_| ran.load(Ordering::SeqCst) == 4 && answers.borrow().len() == 3);
    answers.borrow_mut().sort_unstable();
    assert_eq!(*answers.borrow(), ["open tab", "opened again", "whole program"]);
}

#[gpui_kit::test]
fn an_answer_and_what_the_core_says_are_drawn_at_once(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let (ui, _) = Ui::open(cx, |_, cx| Nothing(cx.focus_handle()));
    let cx = ui.cx;
    cx.update(|cx| soon::paint_with(|| true, cx));
    let answered = Rc::new(Cell::new(false));
    let done = answered.clone();
    model.update(cx, |model, cx| {
        let bridge = model.bridge().clone();
        bridge.call(Ticket::always(), |_| async { Ok(()) }, move |_, _, _| done.set(true), cx);
    });
    until(cx, "the answer is there", |_| answered.get());
    assert_eq!(cx.update(|cx| soon::asked(cx)), 1);

    let heard = Rc::new(Cell::new(false));
    let hear = heard.clone();
    let _events = cx.update(|cx| cx.subscribe(&model, move |_, _: &Event, _| hear.set(true)));
    let events = model.read_with(cx, |model, _| model.bridge().core().events().clone());
    std::thread::sleep(Duration::from_millis(30)); // no flood
    events.send(Event::TerminalExit { id: "t".into() });
    until(cx, "the event is there", |_| heard.get());
    assert_eq!(cx.update(|cx| soon::asked(cx)), 2);
}

#[gpui_kit::test]
fn nothing_of_the_last_profile_arrives_in_the_next(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let answers = Rc::new(RefCell::new(Vec::new()));
    let ask = |name: &'static str, cx: &mut TestAppContext| {
        let answers = answers.clone();
        model.update(cx, |model, cx| {
            let (bridge, ticket) = (model.bridge().clone(), model.ticket());
            bridge.call_ordered(ticket, |_| Ok(()), move |_, _, _| answers.borrow_mut().push(name), cx);
        });
    };
    model.update(cx, |model, cx| model.start(cx));
    let (a, b) = (place.repo("a"), place.repo("b"));
    open(&model, &a, cx);
    let draft = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    let created = model.update(cx, |model, cx| model.create_profile(draft, cx));
    until(cx, "the profile is made", |cx| model.read_with(cx, |model, _| model.is_switching()));
    // Both are given while the profile changes, so they come after it.
    ask("before", cx);
    model.update(cx, |model, cx| model.open(&b, cx));
    until(cx, "the other profile", |cx| model.read_with(cx, |model, _| !model.is_switching()));
    drop(created);
    ask("after", cx);
    until(cx, "the second answer", |_| !answers.borrow().is_empty());
    common::place::wait(cx, 300);
    assert_eq!(*answers.borrow(), ["after"]);
    model.read_with(cx, |model, _| assert!(model.tabs().tabs().is_empty() && model.active().is_none()));
}

#[gpui_kit::test]
fn tabs_are_opened_once_and_closed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let (a, b, c) = (place.repo("a"), place.repo("b"), place.repo("c"));
    let shown = |cx: &mut TestAppContext| {
        model.read_with(cx, |model, cx| {
            let repo = model.active()?.read(cx);
            assert_eq!(repo.path(), model.tabs().active()?);
            Some((repo.name().to_owned(), model.tabs().tabs().len()))
        })
    };
    let close = |path: &str, cx: &mut TestAppContext| model.update(cx, |model, cx| model.close(path, cx));
    for path in [&a, &b, &c, &b] {
        open(&model, path, cx);
    }
    assert_eq!(shown(cx), Some(("b".into(), 3)));
    close(&a, cx);
    assert_eq!(shown(cx), Some(("b".into(), 2)), "the shown one stays");
    close(&b, cx);
    assert_eq!(shown(cx), Some(("c".into(), 1)));
    close(&a, cx); // it is closed already
    close(&c, cx);
    assert_eq!(shown(cx), None);
}

#[gpui_kit::test]
fn events_arrive_in_order_and_with_few_updates(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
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
    until(cx, "all output", |_| seen.borrow().len() == 40_000);
    let wanted: Vec<u8> = (0..10_000u32).flat_map(u32::to_le_bytes).collect();
    assert_eq!(*seen.borrow(), wanted);
    assert_eq!(*updates.borrow(), 0, "an event alone redraws nothing");
}
