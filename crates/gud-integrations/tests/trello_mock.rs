//! Mock-server tests for the Trello adapter.
//!
//! Pattern: `jira_mock.rs` (raw TcpListener + scripted canned-response
//! queue + request capture). Fully hermetic — no trello.com calls.
//! Trello auth is `key`/`token` QUERY params (not headers), so every
//! recorded path carries them; the leak check is on error TEXT (the
//! token must never appear there).
//!
//! No live test here: a Trello API key + token belong to a real user
//! account.

use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use gud_integrations::{IntegrationsError, IssueQuery, IssueState, IssueTrackerAdapter, TrelloAdapter};

/// The token is the secret: must never appear in any error text.
/// (The API key is public-by-Trello's-own-docs and may appear.)
const TOKEN: &str = "trello_SECRETTOKEN_do_not_leak";
const KEY: &str = "apiKEY123";

#[derive(Debug)]
struct Recorded {
    method: String,
    /// Path + query, e.g. `/members/me?key=…&token=…`.
    path: String,
    /// Lowercased header names.
    headers: Vec<(String, String)>,
    body: String,
}

type Canned = (&'static str, String, Vec<(&'static str, &'static str)>);

/// Scripted mock: serves one canned `(status, body, headers)` per
/// request, in order; extra requests get a 500 (detects surprise
/// calls). Returns the base URL and a receiver of recorded requests.
async fn mock_server(responses: Vec<Canned>) -> (String, mpsc::Receiver<Recorded>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::channel(16);
    let responses = Arc::new(responses);
    tokio::spawn(async move {
        let mut idx = 0usize;
        loop {
            let (mut sock, _peer) = listener.accept().await.unwrap();
            let mut buf: Vec<u8> = Vec::new();
            let mut tmp = [0u8; 8192];
            loop {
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
            let raw = String::from_utf8_lossy(&buf).to_string();
            let mut lines = raw.split("\r\n");
            let req_line = lines.next().unwrap_or_default();
            let mut rp = req_line.split(' ');
            let recorded = Recorded {
                method: rp.next().unwrap_or_default().to_string(),
                path: rp.next().unwrap_or_default().to_string(),
                headers: lines
                    .by_ref()
                    .take_while(|l| !l.is_empty())
                    .filter_map(|l| l.split_once(':'))
                    .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
                    .collect(),
                body: raw.split("\r\n\r\n").nth(1).unwrap_or_default().to_string(),
            };
            let _ = tx.send(recorded).await;
            let (status, body, headers) = responses.get(idx).cloned().unwrap_or((
                "500 Internal Server Error",
                "{\"error\":\"queue exhausted\"}".to_string(),
                Vec::new(),
            ));
            idx += 1;
            let mut resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (k, v) in &headers {
                resp.push_str(&format!("{k}: {v}\r\n"));
            }
            resp.push_str(&format!("\r\n{body}"));
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });
    (format!("http://{addr}"), rx)
}

fn ok(body: &str) -> Canned {
    ("200 OK", body.to_string(), vec![])
}

/// Non-2xx canned response.
fn canned(status: &'static str, body: &str) -> Canned {
    (status, body.to_string(), vec![])
}

fn header(rec: &Recorded, name: &str) -> String {
    rec.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()).unwrap_or_default()
}

fn adapter(base: &str) -> TrelloAdapter {
    TrelloAdapter::with_base_url(base, KEY, TOKEN).unwrap()
}

fn query(state: Option<IssueState>, project: Option<&str>, text: Option<&str>) -> IssueQuery {
    IssueQuery { mine: false, state, project: project.map(str::to_string), text: text.map(str::to_string) }
}

/// Every request must carry `key` and `token` query params (Trello's classic auth).
fn assert_key_token(rec: &Recorded) {
    assert!(rec.path.contains(&format!("key={KEY}")), "{}", rec.path);
    assert!(rec.path.contains(&format!("token={TOKEN}")), "{}", rec.path);
}

/// One open card on board b1, list l1 ("Doing"), member mia, label.
const CARD_OPEN: &str = r#"{"id":"card1","name":"Ship 6k","desc":"the work",
  "idList":"l1","idBoard":"b1","shortLink":"abc123",
  "url":"https://trello.com/c/abc123/1-ship-6k","closed":false,
  "dateLastActivity":"2026-12-20T10:00:00.000Z",
  "labels":[{"name":"phase6","color":"green"}],
  "members":[{"id":"m1","username":"mia","fullName":"Mia"}]}"#;

/// One closed card, older activity.
const CARD_CLOSED: &str = r#"{"id":"card2","name":"Old thing","idList":"l2",
  "idBoard":"b1","closed":true,"dateLastActivity":"2026-12-19T10:00:00.000Z"}"#;

/// Board b1's open lists: To Do, Doing, Done.
const LISTS: &str = r#"[
  {"id":"l1","name":"To Do","closed":false,"pos":111},
  {"id":"l2","name":"Doing","closed":false,"pos":222},
  {"id":"l3","name":"Done","closed":false,"pos":333}]"#;

const BOARD: &str = r#"{"id":"b1","name":"GitGud","url":"https://trello.com/b/b1/gitgud"}"#;

// ---- 1. whoami + boards ----

#[tokio::test]
async fn whoami_reads_members_me_with_key_and_token() {
    let (base, mut rx) = mock_server(vec![ok(
        r#"{"id":"m1","username":"mia","fullName":"Mia","avatarUrl":"https://x/30.png"}"#,
    )])
    .await;
    let a = adapter(&base);
    let u = a.whoami().await.unwrap();
    assert_eq!(u.login, "mia");
    assert_eq!(u.avatar_url.as_deref(), Some("https://x/30.png"));
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "GET");
    assert!(r.path.starts_with("/members/me?"), "{}", r.path);
    assert_key_token(&r);
    assert_eq!(header(&r, "user-agent"), "GitGud");
}

#[tokio::test]
async fn whoami_falls_back_to_fullname_then_id() {
    let (base, _rx) = mock_server(vec![ok(r#"{"id":"5abbe4b7ddc1b351ef961414","fullName":""}"#)]).await;
    let a = adapter(&base);
    let u = a.whoami().await.unwrap();
    assert_eq!(u.login, "5abbe4b7ddc1b351ef961414");
}

#[tokio::test]
async fn boards_lists_open_boards() {
    let (base, mut rx) =
        mock_server(vec![ok(r#"[{"id":"b1","name":"GitGud","url":"https://trello.com/b/b1/gitgud"},
           {"id":"b2","name":"Inbox"}]"#)])
        .await;
    let a = adapter(&base);
    let boards = a.boards().await.unwrap();
    assert_eq!(boards.len(), 2);
    assert_eq!(boards[0].id, "b1");
    assert_eq!(boards[0].name, "GitGud");
    assert_eq!(boards[0].url, "https://trello.com/b/b1/gitgud");
    assert_eq!(boards[1].url, ""); // missing url degrades, not errors
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "GET");
    assert!(r.path.starts_with("/members/me/boards?"), "{}", r.path);
    assert!(r.path.contains("filter=open"), "{}", r.path);
    assert_key_token(&r);
}

// ---- 2. list_issues: endpoint mapping, merge, dedup, order ----

#[tokio::test]
async fn list_issues_open_state_hits_plain_cards_endpoint() {
    let (base, mut rx) = mock_server(vec![ok(BOARD), ok(LISTS), ok(&format!("[{CARD_OPEN}]"))]).await;
    let a = adapter(&base);
    let issues = a.list_issues(&query(Some(IssueState::Open), Some("b1"), None), 50).await.unwrap();
    assert_eq!(issues.len(), 1);
    let i = &issues[0];
    assert_eq!(i.key, "card1");
    assert_eq!(i.title, "Ship 6k");
    assert_eq!(i.state, IssueState::Open);
    // Board/list → issue status: status = list name.
    assert_eq!(i.status, "To Do");
    assert_eq!(i.status_category, "open");
    assert_eq!(i.issue_type, "");
    assert_eq!(i.project_key, "b1");
    assert_eq!(i.project_name, "GitGud");
    assert_eq!(i.author.login, "unknown"); // cards carry no creator
    assert_eq!(i.assignee.as_ref().unwrap().login, "mia");
    assert_eq!(i.labels[0].name, "phase6");
    assert_eq!(i.url, "https://trello.com/c/abc123/1-ship-6k");
    assert_eq!(i.transitions.len(), 0); // list reads carry none
                                        // Request order: board name, lists, open cards.
    let r1 = rx.recv().await.unwrap();
    assert!(r1.path.starts_with("/boards/b1?"), "{}", r1.path);
    let r2 = rx.recv().await.unwrap();
    assert!(r2.path.starts_with("/boards/b1/lists?"), "{}", r2.path);
    assert!(r2.path.contains("filter=open"), "{}", r2.path);
    let r3 = rx.recv().await.unwrap();
    assert!(r3.path.starts_with("/boards/b1/cards?"), "{}", r3.path);
    for r in [&r1, &r2, &r3] {
        assert_key_token(r);
    }
}

#[tokio::test]
async fn list_issues_all_state_merges_dedups_and_sorts() {
    // card1 appears in BOTH endpoints (pathological server) — the
    // merge must dedup by id. card3 is newest.
    let open = format!(
        r#"[{CARD_OPEN},{{"id":"card3","name":"Newest","idList":"l2","idBoard":"b1","closed":false,"dateLastActivity":"2026-12-21T10:00:00.000Z"}}]"#
    );
    let closed = format!(r#"[{CARD_OPEN},{CARD_CLOSED}]"#);
    let (base, mut rx) = mock_server(vec![ok(BOARD), ok(LISTS), ok(&open), ok(&closed)]).await;
    let a = adapter(&base);
    let issues = a.list_issues(&query(None, Some("b1"), None), 50).await.unwrap();
    assert_eq!(issues.len(), 3); // 4 cards in, card1 deduped
    assert_eq!(issues[0].key, "card3"); // dateLastActivity desc
    assert_eq!(issues[1].key, "card1");
    assert_eq!(issues[2].key, "card2");
    assert_eq!(issues[2].state, IssueState::Closed);
    assert_eq!(issues[2].status_category, "done");
    assert_eq!(issues[2].status, "Doing");
    // Request order: board, lists, open cards, closed cards.
    let r1 = rx.recv().await.unwrap();
    assert!(r1.path.starts_with("/boards/b1?"), "{}", r1.path);
    let _lists = rx.recv().await.unwrap();
    let r3 = rx.recv().await.unwrap();
    assert!(r3.path.starts_with("/boards/b1/cards?"), "{}", r3.path);
    let r4 = rx.recv().await.unwrap();
    assert!(r4.path.starts_with("/boards/b1/cards/closed?"), "{}", r4.path);
}

#[tokio::test]
async fn list_issues_closed_state_hits_closed_endpoint_only() {
    let (base, mut rx) = mock_server(vec![ok(BOARD), ok(LISTS), ok(&format!("[{CARD_CLOSED}]"))]).await;
    let a = adapter(&base);
    let issues = a.list_issues(&query(Some(IssueState::Closed), Some("b1"), None), 50).await.unwrap();
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].state, IssueState::Closed);
    let r1 = rx.recv().await.unwrap();
    assert!(r1.path.starts_with("/boards/b1?"), "{}", r1.path);
    let _lists = rx.recv().await.unwrap();
    let r3 = rx.recv().await.unwrap();
    assert!(r3.path.starts_with("/boards/b1/cards/closed?"), "{}", r3.path);
    assert_eq!(rx.try_recv().unwrap_err(), mpsc::error::TryRecvError::Empty);
}

#[tokio::test]
async fn list_issues_without_board_is_config_error() {
    // No server needed: the guard fires before any request.
    let a = adapter("http://127.0.0.1:1");
    let err = a.list_issues(&query(Some(IssueState::Open), None, None), 50).await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
}

#[tokio::test]
async fn list_issues_text_filter_is_client_side() {
    // Each list_issues call re-fetches board + lists + cards.
    let (base, _rx) = mock_server(vec![
        ok(BOARD),
        ok(LISTS),
        ok(&format!("[{CARD_OPEN},{CARD_CLOSED}]")),
        ok(BOARD),
        ok(LISTS),
        ok(&format!("[{CARD_OPEN},{CARD_CLOSED}]")),
        ok(BOARD),
        ok(LISTS),
        ok(&format!("[{CARD_OPEN},{CARD_CLOSED}]")),
    ])
    .await;
    let a = adapter(&base);
    // Matches card1's title AND card1's description; card2 matches
    // neither. The whole board is still fetched (deviation 6).
    let hits = a.list_issues(&query(Some(IssueState::Open), Some("b1"), Some("ship")), 50).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].key, "card1");
    let hits = a.list_issues(&query(Some(IssueState::Open), Some("b1"), Some("WORK")), 50).await.unwrap();
    assert_eq!(hits.len(), 1); // case-insensitive, matches desc
    assert_eq!(hits[0].key, "card1");
    let hits = a.list_issues(&query(Some(IssueState::Open), Some("b1"), Some("nope")), 50).await.unwrap();
    assert!(hits.is_empty());
}

#[tokio::test]
async fn list_issues_limit_clamps() {
    let cards: Vec<String> = (0..5)
        .map(|i| {
            format!(r#"{{"id":"c{i}","name":"n{i}","idList":"l1","closed":false,"dateLastActivity":"2026-12-2{i}T10:00:00.000Z"}}"#)
        })
        .collect();
    let open = format!("[{}]", cards.join(","));
    let (base, _rx) = mock_server(vec![ok(BOARD), ok(LISTS), ok(&open)]).await;
    let a = adapter(&base);
    let issues = a.list_issues(&query(Some(IssueState::Open), Some("b1"), None), 2).await.unwrap();
    assert_eq!(issues.len(), 2);
    assert_eq!(issues[0].key, "c4"); // newest first, then truncated
}

// ---- 3. get_issue: status + transitions ride the detail read ----

#[tokio::test]
async fn get_issue_expands_transitions_and_status() {
    // card1 sits in l1 ("To Do") → transitions are l2, l3 (not l1).
    let (base, mut rx) = mock_server(vec![ok(CARD_OPEN), ok(LISTS), ok(BOARD)]).await;
    let a = adapter(&base);
    let i = a.get_issue("card1").await.unwrap();
    assert_eq!(i.key, "card1");
    assert_eq!(i.status, "To Do");
    assert_eq!(i.project_key, "b1");
    assert_eq!(i.project_name, "GitGud");
    assert_eq!(i.transitions.len(), 2);
    assert_eq!(i.transitions[0].id, "l2");
    assert_eq!(i.transitions[0].to_status, "Doing");
    assert_eq!(i.transitions[0].to_category, "open");
    assert_eq!(i.transitions[1].id, "l3");
    // Request order: card, lists, board.
    let r1 = rx.recv().await.unwrap();
    assert!(r1.path.starts_with("/cards/card1?"), "{}", r1.path);
    let r2 = rx.recv().await.unwrap();
    assert!(r2.path.starts_with("/boards/b1/lists?"), "{}", r2.path);
    let r3 = rx.recv().await.unwrap();
    assert!(r3.path.starts_with("/boards/b1?"), "{}", r3.path);
}

#[tokio::test]
async fn get_issue_rejects_path_escape_ids() {
    // No server needed: the guard fires before any request.
    let a = adapter("http://127.0.0.1:1");
    let err = a.get_issue("card1/../secret").await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
}

// ---- 4. transitions: exclusion + move ----

#[tokio::test]
async fn list_transitions_excludes_current_list() {
    let (base, mut rx) = mock_server(vec![ok(CARD_OPEN), ok(LISTS)]).await;
    let a = adapter(&base);
    let ts = a.list_transitions("card1").await.unwrap();
    assert_eq!(ts.len(), 2); // l2, l3 — l1 is the card's current list
    assert!(ts.iter().all(|t| t.id != "l1"));
    let r1 = rx.recv().await.unwrap();
    assert!(r1.path.starts_with("/cards/card1?"), "{}", r1.path);
    let r2 = rx.recv().await.unwrap();
    assert!(r2.path.starts_with("/boards/b1/lists?"), "{}", r2.path);
}

#[tokio::test]
async fn transition_issue_puts_idlist_and_confirms() {
    let moved = r#"{"id":"card1","name":"Ship 6k","idList":"l2","idBoard":"b1","closed":false}"#;
    let (base, mut rx) = mock_server(vec![ok(moved)]).await;
    let a = adapter(&base);
    a.transition_issue("card1", "l2").await.unwrap();
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "PUT");
    assert!(r.path.starts_with("/cards/card1?"), "{}", r.path);
    assert!(r.path.contains("idList=l2"), "{}", r.path);
    assert_key_token(&r);
}

#[tokio::test]
async fn transition_issue_mismatched_confirmation_is_bad_response() {
    // Server claims the card is still in l1 → the move did not stick.
    let (base, _rx) = mock_server(vec![ok(CARD_OPEN)]).await;
    let a = adapter(&base);
    let err = a.transition_issue("card1", "l2").await.unwrap_err();
    match err {
        IntegrationsError::BadResponse(m) => {
            assert!(m.contains("expected list l2"), "{m}");
            assert!(!m.contains("SECRETTOKEN"), "{m}");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn transition_issue_rejects_empty_id() {
    let a = adapter("http://127.0.0.1:1");
    let err = a.transition_issue("card1", "  ").await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
}

// ---- 5. comments ----

#[tokio::test]
async fn list_comments_reverses_to_oldest_first() {
    // Trello returns newest-first; the trait contract is oldest-first.
    let (base, mut rx) = mock_server(vec![ok(r#"[{"id":"a2","date":"2026-12-21T09:00:00.000Z",
            "data":{"text":"second"},
            "memberCreator":{"id":"m1","username":"mia","fullName":"Mia"}},
           {"id":"a1","date":"2026-12-20T09:00:00.000Z",
            "data":{"text":"first"},
            "memberCreator":{"id":"m2","fullName":"Sam"}}]"#)])
    .await;
    let a = adapter(&base);
    let cs = a.list_comments("card1").await.unwrap().comments;
    assert_eq!(cs.len(), 2);
    assert_eq!(cs[0].body, "first"); // reversed
    assert_eq!(cs[0].author.login, "Sam"); // fullName fallback
    assert_eq!(cs[1].body, "second");
    assert_eq!(cs[1].author.login, "mia");
    assert_eq!([&cs[0].id, &cs[1].id], ["a1", "a2"]);
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "GET");
    assert!(r.path.starts_with("/cards/card1/actions?"), "{}", r.path);
    assert!(r.path.contains("filter=commentCard"), "{}", r.path);
    // One more than are shown, to know whether there are more. Trello gives up to 1000.
    assert!(r.path.contains("limit=501"), "{}", r.path);
    assert_key_token(&r);
}

#[tokio::test]
async fn of_very_many_comments_the_newest_stay() {
    let all: Vec<_> = (1..=501)
        .rev()
        .map(|id| serde_json::json!({ "id": format!("a{id}"), "date": "", "data": { "text": "hi" } }))
        .collect();
    let (base, _rx) = mock_server(vec![ok(serde_json::json!(all).to_string().leak())]).await;
    let found = adapter(&base).list_comments("card1").await.unwrap();
    let (first, last) = (&found.comments[0].id, &found.comments[499].id);
    assert_eq!((first.as_str(), last.as_str(), found.has_more), ("a2", "a501", true));
}

#[tokio::test]
async fn add_comment_posts_text_param_and_parses_reply() {
    let (base, mut rx) =
        mock_server(vec![ok(r#"{"id":"a3","date":"2026-12-22T08:00:00.000Z","data":{"text":"lgtm"},
            "memberCreator":{"id":"m1","username":"mia"}}"#)])
        .await;
    let a = adapter(&base);
    let c = a.add_comment("card1", "lgtm").await.unwrap();
    assert_eq!(c.body, "lgtm");
    assert_eq!(c.author.login, "mia");
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "POST");
    assert!(r.path.starts_with("/cards/card1/actions/comments?"), "{}", r.path);
    assert!(r.path.contains("text=lgtm"), "{}", r.path);
    assert_key_token(&r);
}

#[tokio::test]
async fn add_comment_rejects_empty_body() {
    let a = adapter("http://127.0.0.1:1");
    let err = a.add_comment("card1", "   ").await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
}

// ---- 6. error normalization (token never leaks) ----

#[tokio::test]
async fn error_normalization() {
    // 401 → Auth; 403 → Auth; 429 → RateLimited; 404 → NotFound;
    // 200-garbage → BadResponse; 418 → Http.
    let (base, mut rx) = mock_server(vec![
        canned("401 Unauthorized", "{}"),
        canned("403 Forbidden", "{}"),
        canned("429 Too Many Requests", "{}"),
        canned("404 Not Found", "{}"),
        canned("200 OK", "this is not json"),
        canned("418 I'm a teapot", r#"{"message":"short and stout"}"#),
    ])
    .await;
    let a = adapter(&base);

    let e = a.get_issue("c1").await.unwrap_err();
    assert!(matches!(e, IntegrationsError::Auth { status: 401 }), "{e:?}");
    assert!(!e.to_string().contains("SECRETTOKEN"));

    let e = a.get_issue("c2").await.unwrap_err();
    assert!(matches!(e, IntegrationsError::Auth { status: 403 }), "{e:?}");

    let e = a.get_issue("c3").await.unwrap_err();
    assert!(matches!(e, IntegrationsError::RateLimited { reset: None }), "{e:?}");

    let e = a.get_issue("c4").await.unwrap_err();
    assert!(matches!(e, IntegrationsError::NotFound { .. }), "{e:?}");
    assert!(e.to_string().contains("card c4"), "{e}");

    let e = a.get_issue("c5").await.unwrap_err();
    assert!(matches!(e, IntegrationsError::BadResponse(_)), "{e:?}");

    let e = a.get_issue("c6").await.unwrap_err();
    match e {
        IntegrationsError::Http { status, body } => {
            assert_eq!(status, 418);
            assert!(body.contains("short and stout"), "{body}");
        }
        other => panic!("{other:?}"),
    }
    for _ in 0..6 {
        let r = rx.recv().await.unwrap();
        assert!(!r.body.contains("SECRETTOKEN"));
    }
}

/// reqwest names the address in its errors, and Trello's credentials are in it.
#[tokio::test]
async fn network_errors_name_the_host_but_not_key_and_token() {
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = closed.local_addr().unwrap().to_string();
    let base = format!("http://{host}");
    drop(closed);
    let adapter = TrelloAdapter::with_base_url(base, "KEY-SECRET", "TOKEN-SECRET").unwrap();
    let error = adapter.whoami().await.unwrap_err();
    assert_eq!(error.to_string(), format!("network error: {host} could not be reached"));
    for text in [error.to_string(), format!("{error:?}")] {
        assert!(!text.contains("KEY-SECRET") && !text.contains("TOKEN-SECRET"), "{text}");
    }
}

// ---- trait object + provider id ----

#[tokio::test]
async fn adapter_is_usable_as_trait_object() {
    // The UI/CLI hold `Arc<dyn IssueTrackerAdapter>` — prove Send+Sync
    // boxing and the keyring target id.
    let (base, mut rx) = mock_server(vec![ok(r#"{"id":"m1","username":"mia","fullName":"Mia"}"#)]).await;
    let boxed: Box<dyn IssueTrackerAdapter> = Box::new(adapter(&base));
    assert_eq!(boxed.provider_id(), "trello");
    let u = boxed.whoami().await.unwrap();
    assert_eq!(u.login, "mia");
    rx.recv().await.unwrap();
}

#[test]
fn constructors_reject_empty_inputs() {
    assert!(TrelloAdapter::with_base_url("http://127.0.0.1:1", "", TOKEN).is_err());
    assert!(TrelloAdapter::with_base_url("http://127.0.0.1:1", KEY, "").is_err());
    assert!(TrelloAdapter::with_base_url("", KEY, TOKEN).is_err());
    // The seam constructor succeeds (no network at construction).
    let _ = adapter("http://127.0.0.1:1");
}
