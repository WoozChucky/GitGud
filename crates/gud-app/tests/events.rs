//! Names and payloads of all events, as the web interface expects them.

use std::time::{Duration, Instant};

use gud_app::editor::MessageInfo;
use gud_app::prompts::PromptInfo;
use gud_app::rebase::TodoInfo;
use gud_app::Event;
use gud_ipc::protocol::PromptKind;
use serde_json::json;

fn sign_in(code: Option<&str>) -> Event {
    Event::SignIn { provider: "github".into(), url: "https://a.invalid/x".into(), code: code.map(Into::into) }
}

fn message() -> Event {
    Event::EditorMessage(MessageInfo {
        session_id: "s".into(),
        file_path: "C:/a/.git/COMMIT_EDITMSG".into(),
        command_id: None,
        content: "secret plans\n".into(),
    })
}

#[test]
fn names_and_payloads() {
    let prompt = |kind, target: Option<&str>, command: Option<&str>| {
        Event::Prompt(PromptInfo {
            session_id: "s".into(),
            kind,
            url_or_key: target.map(Into::into),
            command_id: command.map(Into::into),
        })
    };
    let todo = Event::RebaseTodo(TodoInfo {
        session_id: "s".into(),
        file_path: "C:/a/todo".into(),
        command_id: Some("work/1".into()),
        lines: gud_git::ops::rebase::parse_todo("pick 1111111 one\n"),
    });
    let line = json!({ "action": "pick", "commit": "1111111", "subject": "one", "editable": true, "raw": "pick 1111111 one" });
    let clone = |percent| Event::CloneProgress { id: "c".into(), line: "Receiving".into(), percent };
    let output = |data: &[u8]| Event::TerminalOutput { id: "term-1".into(), data: data.into() };
    for (event, name, payload) in [
        (
            // Not yet, as far as the test can be late.
            Event::FsChanged {
                path: r"C:\a".into(),
                only_files: true,
                last: Instant::now() + Duration::from_secs(60),
            },
            "gud://fs-changed",
            json!({ "path": r"C:\a", "only_files": true, "ago": 0 }),
        ),
        (Event::OpenRepo { path: r"C:\a".into() }, "cli://open-repo", json!({ "path": r"C:\a" })),
        (
            prompt(PromptKind::Password, Some("https://a.invalid"), Some("work/1")),
            "gud://prompt",
            json!({ "session_id": "s", "kind": "pw", "url_or_key": "https://a.invalid", "command_id": "work/1" }),
        ),
        (
            prompt(PromptKind::Passphrase, None, None),
            "gud://prompt",
            json!({ "session_id": "s", "kind": "p", "url_or_key": null, "command_id": null }),
        ),
        (
            todo,
            "gud://rebase-todo",
            json!({ "session_id": "s", "file_path": "C:/a/todo", "command_id": "work/1", "lines": [line] }),
        ),
        (
            message(),
            "gud://editor-message",
            json!({ "session_id": "s", "file_path": "C:/a/.git/COMMIT_EDITMSG", "command_id": null, "content": "secret plans\n" }),
        ),
        (Event::PromptGone { session_id: "s".into() }, "gud://prompt-gone", json!({ "session_id": "s" })),
        (clone(Some(7)), "gud://clone-progress", json!({ "id": "c", "line": "Receiving", "percent": 7 })),
        (clone(None), "gud://clone-progress", json!({ "id": "c", "line": "Receiving", "percent": null })),
        (
            sign_in(Some("AB-12")),
            "gud://sign-in",
            json!({ "provider": "github", "url": "https://a.invalid/x", "code": "AB-12" }),
        ),
        (
            sign_in(None),
            "gud://sign-in",
            json!({ "provider": "github", "url": "https://a.invalid/x", "code": null }),
        ),
        // Half of an umlaut, and base64 that differs from the kind for URLs.
        (output(&[0xc3]), "gud://terminal-output", json!({ "id": "term-1", "data": "ww==" })),
        (output(&[0xfb, 0xff]), "gud://terminal-output", json!({ "id": "term-1", "data": "+/8=" })),
        (Event::TerminalExit { id: "term-1".into() }, "gud://terminal-exit", json!({ "id": "term-1" })),
        (
            Event::UpdateProgress { received: 5, total: Some(9) },
            "update-progress",
            json!({ "received": 5, "total": 9 }),
        ),
        (
            Event::UpdateProgress { received: 5, total: None },
            "update-progress",
            json!({ "received": 5, "total": null }),
        ),
    ] {
        assert_eq!((event.name(), event.payload()), (name, payload));
    }
}

#[test]
fn printing_an_event_shows_no_secret() {
    assert_eq!(format!("{:?}", sign_in(Some("AB-12"))), "Event(gud://sign-in)");
    assert_eq!(format!("{:#?}", message()), "Event(gud://editor-message)");
}
