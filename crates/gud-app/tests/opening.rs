//! Repositories others ask to open: none is lost while the interface is not
//! there yet, and none comes twice.

mod common;

use gud_app::Event;
use gud_ipc::DomainHandler;
use serde_json::json;

fn told(events: &common::Events) -> Vec<String> {
    let events = std::mem::take(&mut *events.0.lock().unwrap());
    let path = |event| match event {
        Event::OpenRepo { path } => path,
        other => panic!("{other:?}"),
    };
    events.into_iter().map(path).collect()
}

#[tokio::test]
async fn repositories_wait_for_the_interface_and_come_once() {
    let (core, events) = common::core();
    core.open(vec!["one".into(), "two".into()]);
    // The `gud` command.
    let answer = core.handler().handle("cli", json!({ "type": "open_repo", "path": "three" })).await;
    assert_eq!(serde_json::to_value(answer).unwrap()["r"], json!({ "opened": "three" }));
    core.open(vec!["one".into()]);
    assert_eq!(told(&events), [""; 0], "nobody can hear that yet");

    assert_eq!(core.take_pending_open(), ["one", "two", "three", "one"]);
    assert_eq!(core.take_pending_open(), [""; 0]);
    core.open(vec!["four".into(), "five".into()]);
    core.handler().handle("cli", json!({ "type": "open_repo", "path": "six" })).await;
    assert_eq!(told(&events), ["four", "five", "six"]);
    assert_eq!(core.take_pending_open(), [""; 0]);
}

#[tokio::test]
async fn repositories_wait_while_the_page_loads_again() {
    let (core, events) = common::core();
    core.open(vec!["one".into()]);
    core.interface_left(); // as before the first page, when nothing may get lost
    assert_eq!(core.take_pending_open(), ["one"]);
    core.interface_left();
    core.open(vec!["two".into()]);
    assert_eq!(told(&events), [""; 0]);
    assert_eq!(core.take_pending_open(), ["two"]);
    core.open(vec!["three".into()]);
    assert_eq!(told(&events), ["three"]);
}
