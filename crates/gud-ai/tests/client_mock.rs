//! Hermetic tests for the OpenAI-compatible client: a local
//! mock HTTP server proves URL join, Bearer auth, request body and
//! response parsing without touching the internet.

use std::time::Duration;

use gud_ai::client::{complete, complete_within, completions_url, AiError, ChatMessage, MAX_ANSWER, TIMEOUT};
use gud_ai::prompts::{
    clean_commit_message, commit_message_prompt, explain_changes_prompt, recompose_prompt, CommitContext,
    MAX_DIFF_BYTES, PROMPT_VERSION,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

#[test]
fn url_join() {
    assert_eq!(
        completions_url("https://api.openai.com/v1").unwrap(),
        "https://api.openai.com/v1/chat/completions"
    );
    // Trailing slashes are tolerated.
    assert_eq!(
        completions_url("http://localhost:11434/v1///").unwrap(),
        "http://localhost:11434/v1/chat/completions"
    );
    assert!(matches!(completions_url(""), Err(AiError::Config(_))));
    assert!(matches!(completions_url("///"), Err(AiError::Config(_))));
}

#[test]
fn prompt_version_is_pinned() {
    assert_eq!(PROMPT_VERSION, 5);
}

fn on_main(diff: &str) -> CommitContext<'_> {
    CommitContext { branch: "main", diff, ..Default::default() }
}

#[test]
fn commit_prompt_injects_user_instructions() {
    let msgs = commit_message_prompt(&on_main("diff --git a/x b/x"), "always mention the issue id");
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0].role, "system");
    assert!(msgs[0].content.contains("Additional instructions from the user:"));
    assert!(msgs[0].content.contains("always mention the issue id"));
    assert!(msgs[1].content.contains("Branch: main"));
    assert!(msgs[1].content.contains("diff --git a/x b/x"));
    // Empty instructions add nothing.
    let plain = commit_message_prompt(&on_main("d"), "   ");
    assert!(!plain[0].content.contains("Additional instructions"));
}

#[test]
fn explain_prompt_includes_target() {
    let msgs = explain_changes_prompt("commit:abc123", "the diff", "");
    assert!(msgs[1].content.contains("Change: commit:abc123"));
    assert!(msgs[1].content.contains("the diff"));
}

#[test]
fn recompose_prompt_carries_message_and_diff() {
    // 7k: the branch menu's "Recompose commit with AI" prompt.
    let msgs = recompose_prompt("fix stuff", "diff --git a/x b/x", "");
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0].role, "system");
    assert!(msgs[0].content.contains("rewrite git commit messages"));
    assert!(msgs[1].content.contains("Current message:\nfix stuff"));
    assert!(msgs[1].content.contains("diff --git a/x b/x"));
    let with_notes = recompose_prompt("m", "d", "keep it terse");
    assert!(with_notes[0].content.contains("keep it terse"));
}

#[test]
fn oversized_diffs_are_capped_at_char_boundaries() {
    // Multibyte filler so the cap lands mid-character unless handled.
    let big = "é".repeat(MAX_DIFF_BYTES); // 2 bytes/char -> 128 KiB
    let msgs = commit_message_prompt(&on_main(&big), "");
    let user = &msgs[1].content;
    assert!(user.contains("[diff truncated]"));
    // The capped diff portion is at most MAX_DIFF_BYTES of the input.
    let before_marker = user.split("\n[diff truncated]").next().unwrap();
    assert!(
        before_marker.len()
            <= "Branch: main\n\nChanges:\n\n[rest of this file left out]\n".len() + MAX_DIFF_BYTES
    );
}

#[test]
fn commit_prompt_carries_style_draft_and_new_file_names() {
    let context = CommitContext {
        new_files: &[".env".to_string()],
        recent: &["fix(api): handle 404".to_string()],
        draft: " closes #7 ",
        ..on_main("the diff")
    };
    let user = commit_message_prompt(&context, "").remove(1).content;
    assert!(user.contains("- fix(api): handle 404\n"));
    assert!(user.contains("draft:\ncloses #7\n"));
    assert!(user.contains("contents not shown (1):\n- .env\n"));
    // Nothing to say, nothing said.
    let bare = commit_message_prompt(&on_main("the diff"), "").remove(1).content;
    assert_eq!(bare, "Branch: main\n\nChanges:\nthe diff");
}

#[test]
fn a_huge_file_does_not_push_out_small_ones() {
    let lock = format!("diff --git a/a.lock b/a.lock\n{}", "+line\n".repeat(MAX_DIFF_BYTES));
    let diff = format!("{lock}diff --git a/z.rs b/z.rs\n+the real change\n");
    let user = commit_message_prompt(&on_main(&diff), "").remove(1).content;
    assert!(user.contains("a.lock"));
    assert!(
        user.contains("+line\n[rest of this file left out]\ndiff --git a/z.rs b/z.rs\n+the real change\n")
    );
    assert!(user.len() < MAX_DIFF_BYTES + 200);
}

#[test]
fn wrapping_around_a_message_is_removed() {
    for reply in ["Add x", "\"Add x\"", "`Add x`", "```\nAdd x\n```", "```text\nAdd x\n```\n"] {
        assert_eq!(clean_commit_message(reply).unwrap(), "Add x", "{reply}");
    }
    for kept in ["Say \"hi\"", "\"a\" and \"b\"", "Add `x`\n\nUse `y`"] {
        assert_eq!(clean_commit_message(kept).unwrap(), kept);
    }
}

// ---- client against the local mock ----

/// One canned exchange: binds an ephemeral port and spawns a server that
/// serves `status`/`body` to the first request. Returns a receiver for
/// the raw request text (await AFTER calling `complete`) and the base URL.
async fn mock_exchange(status: &'static str, body: impl Into<String>) -> (oneshot::Receiver<String>, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = oneshot::channel();
    let body = body.into();
    tokio::spawn(async move {
        let (mut sock, _peer) = listener.accept().await.unwrap();
        let mut buf: Vec<u8> = Vec::new();
        let mut tmp = [0u8; 8192];
        loop {
            // Do we have headers + the full body yet?
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                let cl: usize = head
                    .lines()
                    .find_map(|l| {
                        let (name, val) = l.split_once(':')?;
                        if name.eq_ignore_ascii_case("content-length") {
                            val.trim().parse().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                if buf.len() >= pos + 4 + cl {
                    break;
                }
            }
            let n = sock.read(&mut tmp).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        let _ = tx.send(String::from_utf8_lossy(&buf).to_string());
        let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = sock.write_all(resp.as_bytes()).await;
        let _ = sock.shutdown().await;
    });
    (rx, format!("http://{addr}"))
}

const CANNED: &str = r#"{"id":"x","object":"chat.completion","choices":[{"index":0,"message":{"role":"assistant","content":"Add stash list parser\n"},"finish_reason":"stop"}]}"#;

#[tokio::test]
async fn complete_sends_expected_request_and_parses_content() {
    let (rx, base) = mock_exchange("200 OK", CANNED).await;
    let msgs = vec![ChatMessage::system("sys"), ChatMessage::user("usr")];
    let out = complete(&base, Some("sk-test"), "gpt-4o-mini", &msgs).await.unwrap();
    let request = rx.await.unwrap();
    assert_eq!(out, "Add stash list parser");
    // Request line + path (base_url join).
    assert!(request.starts_with("POST /chat/completions HTTP/1.1"), "{request}");
    // Bearer auth present.
    assert!(request.lines().any(|l| l.eq_ignore_ascii_case("authorization: bearer sk-test")), "{request}");
    // Body carries model, temperature, stream:false and the messages.
    let body = request.split("\r\n\r\n").nth(1).unwrap();
    assert!(body.contains(r#""model":"gpt-4o-mini""#), "{body}");
    assert!(body.contains(r#""stream":false"#), "{body}");
    assert!(body.contains(r#""role":"system""#), "{body}");
    assert!(body.contains(r#""content":"usr""#), "{body}");
}

#[tokio::test]
async fn keyless_provider_sends_no_auth_header() {
    let (rx, base) = mock_exchange("200 OK", CANNED).await;
    complete(&base, None, "qwen3", &[ChatMessage::user("hi")]).await.unwrap();
    let request = rx.await.unwrap();
    assert!(!request.to_ascii_lowercase().contains("authorization"), "{request}");
    // An empty-string key is treated as keyless too.
    let (rx, base) = mock_exchange("200 OK", CANNED).await;
    complete(&base, Some(""), "qwen3", &[ChatMessage::user("hi")]).await.unwrap();
    let request = rx.await.unwrap();
    assert!(!request.to_ascii_lowercase().contains("authorization"), "{request}");
}

#[tokio::test]
async fn non_2xx_maps_to_http_error() {
    let (_rx, base) = mock_exchange("401 Unauthorized", r#"{"error":{"message":"bad key"}}"#).await;
    let err = complete(&base, Some("sk-bad"), "m", &[ChatMessage::user("hi")]).await.unwrap_err();
    match err {
        AiError::Http { status, body } => {
            assert_eq!(status, 401);
            assert!(body.contains("bad key"), "{body}");
        }
        other => panic!("expected Http error, got {other:?}"),
    }
}

#[tokio::test]
async fn garbage_body_maps_to_bad_response() {
    let (_rx, base) = mock_exchange("200 OK", "not json at all").await;
    let err = complete(&base, None, "m", &[ChatMessage::user("hi")]).await.unwrap_err();
    assert!(matches!(err, AiError::BadResponse(_)), "{err:?}");
}

/// The longest that is taken, and one letter more.
#[tokio::test]
async fn an_answer_without_end_is_refused() {
    let says =
        |length: usize| format!(r#"{{"choices":[{{"message":{{"content":"{}"}}}}]}}"#, "a".repeat(length));
    let asked = [ChatMessage::user("hi")];
    let (_rx, base) = mock_exchange("200 OK", says(MAX_ANSWER)).await;
    assert_eq!(complete(&base, None, "m", &asked).await.unwrap().len(), MAX_ANSWER);
    let (_rx, base) = mock_exchange("200 OK", says(MAX_ANSWER + 1)).await;
    let error = complete(&base, None, "m", &asked).await.unwrap_err();
    assert!(matches!(error, AiError::TooLong), "{error:?}");
}

/// It is not even read to its end.
#[tokio::test]
async fn a_server_that_never_stops_is_left() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let sends = tokio::spawn(async move {
        let (mut connection, _) = listener.accept().await.unwrap();
        connection.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n").await.unwrap();
        while connection.write_all(&[b' '; 64 * 1024]).await.is_ok() {}
    });
    let error = complete(&base, None, "m", &[ChatMessage::user("hi")]).await.unwrap_err();
    assert!(matches!(error, AiError::TooLong), "{error:?}");
    sends.await.unwrap();
}

#[tokio::test]
async fn it_is_told_how_long_was_waited() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let asked = [ChatMessage::user("hi")];
    let error = complete_within(Duration::from_millis(200), &base, None, "m", &asked).await.unwrap_err();
    assert!(matches!(error, AiError::TooSlow(_)), "{error:?}");
    assert_eq!(AiError::TooSlow(TIMEOUT).to_string(), "the AI has not answered within 120 seconds");
}

#[test]
fn nothing_in_a_fence_is_no_message() {
    for reply in ["```\n```", "``````", "```text\n\n```", "\"\"", " \n"] {
        assert!(clean_commit_message(reply).is_err(), "{reply}");
        assert!(gud_ai::clean_pull_request(reply).is_err(), "{reply}");
    }
    assert!(gud_ai::clean_pull_request("Title:").is_err());
}

#[test]
fn pull_request_prompt_carries_commits_draft_and_changes() {
    let commits = ["feat: search\n\nAcross files".to_string(), "fix: typo".to_string()];
    let context = gud_ai::PullRequestContext {
        branch: "feat/search",
        base: "main",
        commits: &commits,
        diff: "diff --git a b",
        draft: "closes #7",
    };
    let user = &gud_ai::pull_request_prompt(&context, "Be brief")[1].content;
    for part in [
        "Branch: feat/search\nInto: main",
        "closes #7",
        "- feat: search\n  \n  Across files\n- fix: typo",
        "diff --git a b",
    ] {
        assert!(user.contains(part), "{part}: {user}");
    }
}

#[test]
fn a_marked_title_is_plain_again() {
    for reply in [
        "Add search\n\nBody",
        "# Add search\n\nBody",
        "**Title:** Add search\n\nBody",
        "```\nTitle: Add search\n\nBody\n```",
        "**Add search**\n\nBody",
    ] {
        assert_eq!(gud_ai::clean_pull_request(reply).unwrap(), "Add search\n\nBody");
    }
    assert_eq!(gud_ai::clean_pull_request("Add search").unwrap(), "Add search");
}

/// Answers everything with this, and counts the visits.
async fn server(answer: String) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let visits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = visits.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let _ = socket.read(&mut [0; 8192]).await;
            let _ = socket.write_all(answer.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (address, visits)
}

/// The request has the key in it, and the changes of the user.
#[tokio::test]
async fn nothing_goes_on_to_another_server() {
    let (other, visits) =
        server("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".into()).await;
    for status in [302, 307, 308] {
        let (address, _) = server(format!(
            "HTTP/1.1 {status} Moved\r\nLocation: {other}/v1/elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        ))
        .await;
        let error =
            complete(&address, Some("SECRETKEY"), "m", &[ChatMessage::user("mine")]).await.unwrap_err();
        assert_eq!(visits.load(std::sync::atomic::Ordering::SeqCst), 0, "{status}");
        assert_eq!(
            error.to_string(),
            format!("{address} sent GitGud on to {other}. That is another server, so nothing was sent there")
        );
    }
}

#[tokio::test]
async fn an_error_never_shows_a_part_of_the_key() {
    for before in [0, 190, 195, 290, 297] {
        for status in [200, 401] {
            let body = format!("{}SECRETKEY-0123456789 is not a key", ".".repeat(before));
            let (address, _) = server(format!(
                "HTTP/1.1 {status} So\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ))
            .await;
            let key = Some("SECRETKEY-0123456789");
            let error = complete(&address, key, "m", &[ChatMessage::user("mine")]).await.unwrap_err();
            assert!(!error.to_string().contains("SECR"), "{status}, {before}: {error}");
        }
    }
}
