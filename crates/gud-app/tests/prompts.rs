//! What Git asks, as an interface meets it: it comes through the sink and is
//! answered from another thread.

use std::future::Future;
use std::sync::{Arc, Mutex};

use gud_app::editor::EditorHub;
use gud_app::prompts::{Outcome, PromptHub, PromptInfo};
use gud_app::rebase::RebaseHub;
use gud_app::{Event, EventSink};
use gud_ipc::protocol::{AskPassRequest, PromptKind, SeqEditorRequest};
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
        elsewhere(runtime, async move { hub.answer(&session, value.into(), false).await.map(drop) });
    }
}

/// Answers on another thread, and is back when that is done.
fn elsewhere(runtime: Handle, answer: impl Future<Output = Result<(), String>> + Send + 'static) {
    std::thread::spawn(move || runtime.block_on(answer))
        .join()
        .unwrap()
        .expect("it was sent before it could be answered");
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn editors_can_be_answered_while_they_are_sent() {
    struct Eager(Arc<RebaseHub>, Arc<EditorHub>, Handle);
    impl EventSink for Eager {
        fn send(&self, event: Event) {
            let (rebase, editor) = (self.0.clone(), self.1.clone());
            match event {
                Event::RebaseTodo(todo) => elsewhere(self.2.clone(), async move {
                    rebase.apply(&todo.session_id, vec![1, 0], vec!["".into(); 2]).await
                }),
                Event::EditorMessage(message) => elsewhere(self.2.clone(), async move {
                    editor.apply(&message.session_id, message.content + "more\n").await
                }),
                other => panic!("{other:?} is no editor"),
            }
        }
    }
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("file");
    let request = || SeqEditorRequest {
        file_path: file.display().to_string(),
        session_id: "one-command".into(),
        command_id: None,
    };
    let sink = Eager(Arc::default(), Arc::default(), Handle::current());

    std::fs::write(&file, "pick aaaaaaa one\npick bbbbbbb two\n").unwrap();
    assert_eq!(sink.0.request(&sink, request()).await.exit_code, Some(0));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "pick bbbbbbb two\npick aaaaaaa one\n");
    assert!(sink.0.pending_list().await.is_empty());

    std::fs::write(&file, "subject\n").unwrap();
    assert_eq!(sink.1.request(&sink, request()).await.exit_code, Some(0));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "subject\nmore\n");
    assert!(sink.1.pending_list().await.is_empty());
}
