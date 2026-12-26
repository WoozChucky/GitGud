//! Questions end with the git command that asked them, whichever kind they
//! are. A real git runs; the helpers it would start are played by the test.

mod common;

use std::time::Duration;

use gud_app::Core;
use gud_ipc::protocol::{
    AskPassRequest, PromptKind, Response, SeqEditorRequest, DOMAIN_ASK_PASS, DOMAIN_EDITOR, DOMAIN_SEQ_EDITOR,
};
use gud_ipc::server::DomainHandler;
use serde_json::{to_value, Value};
use tempfile::TempDir;

const LIMIT: Duration = Duration::from_secs(60);
const KINDS: [&str; 3] = ["prompt", "rebase-todo", "editor-message"];

/// Asks for a password, a rebase list and a commit message at once.
async fn ask(core: &Core, tmp: &TempDir, command: &str) -> [Response; 3] {
    let handler = core.handler();
    let file = tmp.path().join("question");
    std::fs::write(&file, "pick 1111111 one\n").unwrap();
    let edit = |session: &str| -> Value {
        let (file_path, session_id) = (common::text(&file), session.into());
        to_value(SeqEditorRequest { file_path, session_id, command_id: Some(command.into()) }).unwrap()
    };
    let password = to_value(AskPassRequest {
        session_id: "prompt".into(),
        ppid: 0,
        kind: PromptKind::Password,
        url_or_key: None,
        command_id: Some(command.into()),
    })
    .unwrap();
    let (password, list, message) = tokio::join!(
        handler.handle(DOMAIN_ASK_PASS, password),
        handler.handle(DOMAIN_SEQ_EDITOR, edit("rebase-todo")),
        handler.handle(DOMAIN_EDITOR, edit("editor-message")),
    );
    [password, list, message]
}

async fn open(core: &Core) -> [usize; 3] {
    [
        core.prompt_pending().await.unwrap().len(),
        core.rebase_todo_pending().await.unwrap().len(),
        core.editor_pending().await.unwrap().len(),
    ]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_kind_of_question_goes_with_git() {
    let tmp = TempDir::new().unwrap();
    let repo = common::init_repo(&tmp);
    let hooks = tmp.path().join("hooks");
    std::fs::create_dir(&hooks).unwrap();
    // Ends by itself, in case the test fails before it lets go.
    let hook = "#!/bin/sh\n\
        printf %s \"$GUD_COMMAND_ID\" > ../id.new && mv ../id.new ../id\n\
        for i in $(seq 200); do [ -e ../go ] && break; sleep 0.1; done\n";
    std::fs::write(hooks.join("post-commit"), hook).unwrap();
    common::git(&repo, &["config", "core.hooksPath", &common::text(&hooks)]);
    std::fs::write(repo.join("src/a.txt"), "changed").unwrap();
    common::git(&repo, &["add", "-A"]);

    let (core, events) = common::core();
    let seen = |event: &str| {
        let events = events.0.lock().unwrap();
        let of_kind = events.iter().filter(|other| other.name() == format!("gud://{event}"));
        of_kind.map(|event| event.payload()["session_id"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    let commit = tokio::spawn({
        let (core, path) = (core.clone(), common::text(&repo));
        async move { core.commit(path, "c2".into(), None, None, None, None).await }
    });
    let id = tmp.path().join("id");
    common::until("git did not start", || id.exists()).await;
    let command = std::fs::read_to_string(id).unwrap();

    let git_ends = async {
        common::until("not all were asked", || KINDS.iter().all(|kind| seen(kind).len() == 1)).await;
        assert_eq!(open(&core).await, [1, 1, 1]);
        assert!(seen("prompt-gone").is_empty());
        std::fs::write(tmp.path().join("go"), "").unwrap();
    };
    let (answers, ()) =
        tokio::time::timeout(LIMIT, async { tokio::join!(ask(&core, &tmp, &command), git_ends) })
            .await
            .expect("somebody still waits for an answer");
    commit.await.unwrap().unwrap();
    assert!(answers[0].error.is_some(), "{:?}", answers[0]);
    assert_eq!([answers[1].exit_code, answers[2].exit_code], [Some(1); 2]);
    let mut gone = seen("prompt-gone");
    gone.sort();
    assert_eq!(gone, ["editor-message", "prompt", "rebase-todo"]);
    assert_eq!(open(&core).await, [0, 0, 0]);

    // Nothing is kept about a command that is over, or every one of them
    // would be until GitGud is closed.
    let cancel = async {
        common::until("a kind keeps the command", || KINDS.iter().all(|kind| seen(kind).len() == 2)).await;
        core.prompt_cancel("prompt".into()).await.unwrap();
        core.rebase_todo_cancel("rebase-todo".into()).await.unwrap();
        core.editor_cancel("editor-message".into()).await.unwrap();
    };
    tokio::join!(ask(&core, &tmp, &command), cancel);
    assert_eq!(seen("prompt-gone").len(), 3, "a cancelled question was said to be gone");
}
