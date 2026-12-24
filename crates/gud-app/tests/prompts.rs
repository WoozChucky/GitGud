//! Prompts as an interface meets them: they come through the sink and are
//! answered from another thread.

use std::sync::{Arc, Mutex};

use gud_app::prompts::{Outcome, PromptHub, PromptInfo};
use gud_app::{Event, EventSink};
use gud_ipc::protocol::{AskPassRequest, PromptKind};
use tokio::runtime::Handle;

fn request(kind: PromptKind) -> AskPassRequest {
    AskPassRequest {
        session_id: "one-command".into(),
        ppid: 0,
        kind,
        url_or_key: Some("https://git.invalid".into()),
        command_id: Some("default/one-command".into()),
    }
}

/// Answers every prompt before `send` returns.
struct Eager {
    hub: Arc<PromptHub>,
    runtime: Handle,
    seen: Mutex<Vec<PromptInfo>>,
}

impl EventSink for Eager {
    fn send(&self, event: Event) {
        let Event::Prompt(info) = event else { panic!("{event:?} is no prompt") };
        let (hub, runtime, session) = (self.hub.clone(), self.runtime.clone(), info.session_id.clone());
        let value = if info.kind == PromptKind::Username { "ann" } else { "hunter2" };
        self.seen.lock().unwrap().push(info);
        std::thread::spawn(move || runtime.block_on(hub.answer(&session, value.into(), false)))
            .join()
            .unwrap()
            .expect("the prompt was sent before it could be answered");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_prompt_can_be_answered_while_it_is_sent() {
    gud_store::credentials::use_memory();
    let hub = Arc::new(PromptHub::new());
    let sink = Eager { hub: hub.clone(), runtime: Handle::current(), seen: Mutex::default() };
    let answer = hub.request(&sink, request(PromptKind::Password)).await;
    assert!(matches!(answer, Outcome::Answered(value) if value == "hunter2"));
    assert!(hub.pending_list().await.is_empty());
}

/// Git asks for both under the id of its command, one right after the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn user_name_and_password_of_one_command_are_both_answered() {
    struct Channel(tokio::sync::mpsc::UnboundedSender<Event>);
    impl EventSink for Channel {
        fn send(&self, event: Event) {
            let _ = self.0.send(event);
        }
    }
    gud_store::credentials::use_memory();
    let hub = Arc::new(PromptHub::new());
    let (sender, mut events) = tokio::sync::mpsc::unbounded_channel();
    let git = tokio::spawn({
        let (hub, sink) = (hub.clone(), Channel(sender));
        async move {
            let name = hub.request(&sink, request(PromptKind::Username)).await;
            (name, hub.request(&sink, request(PromptKind::Password)).await)
        }
    });
    for (kind, value) in [(PromptKind::Username, "ann"), (PromptKind::Password, "hunter2")] {
        let Some(Event::Prompt(info)) = events.recv().await else { panic!("no prompt") };
        assert_eq!((info.session_id.as_str(), info.kind), ("one-command", kind));
        assert_eq!(hub.pending_list().await.len(), 1);
        hub.answer(&info.session_id, value.into(), false).await.unwrap();
    }
    let answers = git.await.unwrap();
    assert!(matches!(&answers, (Outcome::Answered(name), Outcome::Answered(password))
        if name == "ann" && password == "hunter2"));
    assert!(hub.pending_list().await.is_empty());
}
