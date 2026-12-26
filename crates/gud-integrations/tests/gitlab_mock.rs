//! Mock-server tests for the GitLab adapter.
//!
//! Pattern: tests/github_mock.rs (scripted response queue + request
//! capture, raw TcpListener). Fully hermetic — no gitlab.com calls.

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use gud_integrations::{
    GitLabAdapter, HostingAdapter, IntegrationsError, IssueState, MergeMethod, NewPullRequest, PrState,
    RepoRef, ReviewState,
};

/// A distinctively-recognizable token: must never appear in any error.
const TOKEN: &str = "glpat-SECRETTOKEN_do_not_leak";

#[derive(Debug)]
struct Recorded {
    method: String,
    /// Path + query, e.g. `/projects/owner%2Frepo/merge_requests?state=…`.
    path: String,
    /// Lowercased header names.
    headers: Vec<(String, String)>,
    body: String,
}

type Canned = (&'static str, &'static str, Vec<(&'static str, &'static str)>);

/// Scripted mock: serves one canned `(status, body, headers)` per
/// request, in order; extra requests get a 500 (detects surprise calls).
/// Returns the base URL and a receiver of the recorded requests.
async fn mock_server(responses: Vec<Canned>) -> (String, mpsc::Receiver<Recorded>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::channel(128);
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
                "{\"error\":\"queue exhausted\"}",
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

fn ok(body: &'static str) -> Canned {
    ("200 OK", body, vec![])
}

fn header(rec: &Recorded, name: &str) -> String {
    rec.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()).unwrap_or_default()
}

fn adapter(base: &str) -> GitLabAdapter {
    GitLabAdapter::with_base_url(base, TOKEN).unwrap()
}

fn repo() -> RepoRef {
    RepoRef::new("owner", "repo")
}

/// Three MRs: opened, merged, closed (+ deleted author, string labels).
const MR_LIST: &str = r#"[
  {"iid":41,"title":"Open one","state":"opened","draft":false,
   "author":{"username":"alice","avatar_url":"https://avatars.example/a.png"},
   "source_branch":"feature/a","target_branch":"main",
   "created_at":"2026-12-19T09:00:00Z","updated_at":"2026-12-20T09:00:00Z",
   "web_url":"https://gitlab.com/owner/repo/-/merge_requests/41",
   "labels":["enhancement"]},
  {"iid":42,"title":"Merged one","state":"merged","draft":false,
   "author":{"username":"bob","avatar_url":null},
   "source_branch":"feature/b","target_branch":"main",
   "created_at":"2026-12-18T09:00:00Z","updated_at":"2026-12-20T10:00:00Z",
   "web_url":"https://gitlab.com/owner/repo/-/merge_requests/42",
   "labels":[]},
  {"iid":43,"title":"Closed one","state":"closed","draft":true,
   "author":null,
   "source_branch":"feature/c","target_branch":"main",
   "created_at":"2026-12-17T09:00:00Z","updated_at":"2026-12-19T10:00:00Z",
   "web_url":"https://gitlab.com/owner/repo/-/merge_requests/43",
   "labels":[]}
]"#;

#[tokio::test]
async fn list_prs_request_shape_and_state_filters() {
    let (base, mut rx) = mock_server(vec![ok(MR_LIST), ok(MR_LIST), ok(MR_LIST)]).await;
    let a = adapter(&base);

    let open = a.list_prs(&repo(), PrState::Open, 50).await.unwrap();
    let r1 = rx.recv().await.unwrap();
    assert_eq!(r1.method, "GET");
    assert!(r1.path.starts_with("/projects/owner%2Frepo/merge_requests?"), "{}", r1.path);
    assert!(r1.path.contains("state=opened"), "{}", r1.path);
    assert!(r1.path.contains("per_page=50"), "{}", r1.path);
    assert!(r1.path.contains("order_by=updated_at"), "{}", r1.path);
    assert!(r1.path.contains("sort=desc"), "{}", r1.path);
    assert_eq!(header(&r1, "private-token"), TOKEN);
    // PAT auth only — no bearer header on the GitLab path.
    assert!(header(&r1, "authorization").is_empty(), "{}", r1.path);
    assert_eq!(header(&r1, "user-agent"), "GitGud");
    assert_eq!(open.len(), 3);
    assert_eq!(open[0].number, 41);
    assert_eq!(open[0].state, PrState::Open);
    assert_eq!(open[0].author.login, "alice");
    assert_eq!(open[0].source_branch, "feature/a");
    assert_eq!(open[0].target_branch, "main");
    // GitLab labels are plain names → empty color.
    assert_eq!(open[0].labels[0].name, "enhancement");
    assert_eq!(open[0].labels[0].color, "");

    // Merged: exact server-side state (no GitHub-style post-filter).
    let merged = a.list_prs(&repo(), PrState::Merged, 50).await.unwrap();
    let r2 = rx.recv().await.unwrap();
    assert!(r2.path.contains("state=merged"), "{}", r2.path);
    assert_eq!(merged.len(), 3);
    assert_eq!(merged[1].state, PrState::Merged);

    // Closed: draft + ghost author (author null).
    let closed = a.list_prs(&repo(), PrState::Closed, 50).await.unwrap();
    let r3 = rx.recv().await.unwrap();
    assert!(r3.path.contains("state=closed"), "{}", r3.path);
    assert_eq!(closed[2].number, 43);
    assert_eq!(closed[2].state, PrState::Closed);
    assert!(closed[2].draft);
    assert_eq!(closed[2].author.login, "ghost");
}

#[tokio::test]
async fn list_prs_caps_per_page_at_100() {
    let (base, mut rx) = mock_server(vec![ok("[]")]).await;
    let a = adapter(&base);
    let _ = a.list_prs(&repo(), PrState::Open, 500).await.unwrap();
    let r = rx.recv().await.unwrap();
    assert!(r.path.contains("per_page=100"), "{}", r.path);
}

#[tokio::test]
async fn get_pr_parses_single_and_maps_locked_to_closed() {
    let (base, mut rx) =
        mock_server(vec![ok(r#"{"iid":42,"title":"Locked one","state":"locked","draft":false,
        "author":{"username":"bob","avatar_url":null},
        "source_branch":"feature/b","target_branch":"main",
        "created_at":"2026-12-18T09:00:00Z","updated_at":"2026-12-20T10:00:00Z",
        "web_url":"https://gitlab.com/owner/repo/-/merge_requests/42",
        "labels":[]}"#)])
        .await;
    let a = adapter(&base);
    let pr = a.get_pr(&repo(), 42).await.unwrap();
    assert_eq!(pr.number, 42);
    // locked is closed-like.
    assert_eq!(pr.state, PrState::Closed);
    let r = rx.recv().await.unwrap();
    assert_eq!(r.path, "/projects/owner%2Frepo/merge_requests/42");
}

#[tokio::test]
async fn nested_group_project_path_is_encoded() {
    let (base, mut rx) = mock_server(vec![ok("[]")]).await;
    let a = adapter(&base);
    let nested = RepoRef::new("group/sub", "project");
    let _ = a.list_prs(&nested, PrState::Open, 20).await.unwrap();
    let r = rx.recv().await.unwrap();
    assert!(r.path.starts_with("/projects/group%2Fsub%2Fproject/merge_requests?"), "{}", r.path);
}

#[tokio::test]
async fn merge_pr_sends_body_and_maps_405_and_rebase() {
    let (base, mut rx) = mock_server(vec![
        ok(r#"{"id":42,"state":"merged"}"#),
        ("405 Method Not Allowed", r#"{"message":"Branch cannot be merged"}"#, vec![]),
        ok(r#"{"id":42,"state":"merged"}"#),
    ])
    .await;
    let a = adapter(&base);

    // Squash: explicit per-MR choice.
    a.merge_pr(&repo(), 42, MergeMethod::Squash, None).await.unwrap();
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "PUT");
    assert_eq!(r.path, "/projects/owner%2Frepo/merge_requests/42/merge");
    assert!(r.body.contains("\"squash\":true"), "{}", r.body);

    // Plain merge: empty body (project merge method applies server-side);
    // 405 → NotMergeable (GitHub parity).
    let err = a.merge_pr(&repo(), 42, MergeMethod::Merge, None).await.unwrap_err();
    assert!(matches!(err, IntegrationsError::NotMergeable), "{err:?}");
    assert!(!err.to_string().contains("SECRETTOKEN"));
    // Drain the recorded 405 request so the rebase check below sees an
    // empty channel.
    rx.recv().await.unwrap();

    // Rebase: rejected without sending a request (GitLab API cannot
    // request rebase-merge per MR).
    let err = a.merge_pr(&repo(), 42, MergeMethod::Rebase, None).await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
    assert!(err.to_string().to_lowercase().contains("rebase"), "{err}");
    let timed_out = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await;
    assert!(timed_out.is_err(), "rebase must not send a request");

    // The queue is still aligned: a real request follows the rebase call.
    a.merge_pr(&repo(), 42, MergeMethod::Merge, None).await.unwrap();
    let r = rx.recv().await.unwrap();
    assert_eq!(r.path, "/projects/owner%2Frepo/merge_requests/42/merge");
}

#[tokio::test]
async fn list_issues_has_no_pr_filtering() {
    // GitLab's issues endpoint does not mix MRs in — every item is kept.
    let (base, mut rx) = mock_server(vec![ok(r#"[
          {"iid":7,"title":"Real issue","state":"opened",
           "author":{"username":"bob","avatar_url":null},
           "created_at":"2026-12-19T09:00:00Z","updated_at":"2026-12-20T09:00:00Z",
           "web_url":"https://gitlab.com/owner/repo/-/issues/7","labels":["bug"]},
          {"iid":8,"title":"Another issue","state":"opened",
           "author":{"username":"alice","avatar_url":null},
           "created_at":"2026-12-19T09:00:00Z","updated_at":"2026-12-20T09:00:00Z",
           "web_url":"https://gitlab.com/owner/repo/-/issues/8","labels":[]}
        ]"#)])
    .await;
    let a = adapter(&base);
    let issues = a.list_issues(&repo(), IssueState::Open, 20).await.unwrap();
    assert_eq!(issues.len(), 2);
    assert_eq!(issues[0].number, 7);
    assert_eq!(issues[0].title, "Real issue");
    assert_eq!(issues[0].state, IssueState::Open);
    let r = rx.recv().await.unwrap();
    assert!(r.path.starts_with("/projects/owner%2Frepo/issues?"), "{}", r.path);
    assert!(r.path.contains("state=opened"), "{}", r.path);
    assert!(r.path.contains("per_page=20"), "{}", r.path);
}

#[tokio::test]
async fn add_comment_uses_mr_notes_endpoint() {
    let (base, mut rx) =
        mock_server(vec![ok(r#"{"id":1001,"body":"lgtm","created_at":"2026-12-21T08:00:00Z",
        "author":{"username":"carol","avatar_url":null}}"#)])
        .await;
    let a = adapter(&base);
    let c = a.add_comment(&repo(), 7, "lgtm").await.unwrap();
    assert_eq!(c.id, "1001");
    assert_eq!(c.body, "lgtm");
    assert_eq!(c.author.login, "carol");
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "POST");
    assert_eq!(r.path, "/projects/owner%2Frepo/merge_requests/7/notes");
    assert!(r.body.contains("\"body\":\"lgtm\""), "{}", r.body);
}

#[tokio::test]
async fn add_comment_falls_back_to_issue_notes_on_404() {
    // The trait signature doesn't say MR vs issue: try MR notes, fall
    // back to issue notes on 404.
    let (base, mut rx) = mock_server(vec![
        ("404 Not Found", r#"{"message":"404 Not Found"}"#, vec![]),
        ok(r#"{"id":1002,"body":"posted on issue","created_at":"2026-12-21T08:00:00Z",
            "author":{"username":"dave","avatar_url":null}}"#),
    ])
    .await;
    let a = adapter(&base);
    let c = a.add_comment(&repo(), 7, "posted on issue").await.unwrap();
    assert_eq!(c.id, "1002");
    let r1 = rx.recv().await.unwrap();
    assert_eq!(r1.path, "/projects/owner%2Frepo/merge_requests/7/notes");
    let r2 = rx.recv().await.unwrap();
    assert_eq!(r2.method, "POST");
    assert_eq!(r2.path, "/projects/owner%2Frepo/issues/7/notes");
}

#[tokio::test]
async fn issue_comments_never_touch_a_merge_request_of_the_same_number() {
    let (base, mut rx) = mock_server(vec![
        then("", ok(r#"[{"id":1,"body":"changed the description","system":true,"created_at":"2026-01-01T00:00:00Z","author":{"username":"ann"}},
               {"id":2,"body":"hi","system":false,"created_at":"2026-01-01T00:00:00Z","author":{"username":"bob"}}]"#)),
        ok(r#"{"id":3,"body":"yo","created_at":"2026-01-01T00:00:00Z","author":{"username":"ann"}}"#),
    ])
    .await;
    let a = adapter(&base);
    let comments = a.list_issue_comments(&repo(), 7).await.unwrap().comments;
    assert_eq!(comments.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["2"]);
    assert!(rx.recv().await.unwrap().path.starts_with("/projects/owner%2Frepo/issues/7/notes?"));
    assert_eq!(a.add_issue_comment(&repo(), 7, "yo").await.unwrap().id, "3");
    assert_eq!(rx.recv().await.unwrap().path, "/projects/owner%2Frepo/issues/7/notes");
}

/// So many notes, newest first. One of `each` was written by a person.
fn notes(numbers: std::ops::RangeInclusive<usize>, each: usize) -> Canned {
    let note = |id: usize| {
        let is_system = !id.is_multiple_of(each);
        serde_json::json!({ "id": id, "body": "hi", "system": is_system, "created_at": "", "author": null })
    };
    let notes: Vec<_> = numbers.rev().map(note).collect();
    ok(serde_json::json!(notes).to_string().leak())
}

/// The page that comes after this one, as GitLab says it.
fn then(next: &'static str, page: Canned) -> Canned {
    (page.0, page.1, vec![("X-Next-Page", next)])
}

async fn read(pages: Vec<Canned>) -> gud_integrations::Discussion {
    let (base, _rx) = mock_server(pages).await;
    adapter(&base).list_issue_comments(&repo(), 7).await.unwrap()
}

fn numbers(found: &gud_integrations::Discussion) -> Vec<usize> {
    found.comments.iter().map(|comment| comment.id.parse().unwrap()).collect()
}

#[tokio::test]
async fn what_gitlab_writes_itself_leaves_no_comment_out() {
    let pages =
        vec![then("2", notes(151..=250, 50)), then("3", notes(51..=150, 50)), then("", notes(1..=50, 50))];
    let (base, mut rx) = mock_server(pages).await;
    let found = adapter(&base).list_issue_comments(&repo(), 7).await.unwrap();
    assert_eq!((numbers(&found), found.has_more), (vec![50, 100, 150, 200, 250], false));
    for page in 1..=3 {
        let path = rx.recv().await.unwrap().path;
        assert!(path.contains("sort=desc") && path.ends_with(&format!("&page={page}")), "{path}");
    }
    // 2500 of its own are newer than all comments.
    let own = (0..25).map(|at| notes(2411 - at * 100..=2510 - at * 100, 10_000));
    let found = read(own.chain([then("", notes(1..=10, 1))]).collect()).await;
    assert_eq!((numbers(&found), found.has_more), (Vec::from_iter(1..=10), false));
}

/// It may give fewer than it was asked for.
#[tokio::test]
async fn a_short_page_is_not_the_last_one() {
    let all = Vec::from_iter(1..=120);
    let found =
        read(vec![then("2", notes(71..=120, 1)), then("3", notes(21..=70, 1)), then("", notes(1..=20, 1))]);
    assert_eq!(numbers(&found.await), all);
    // Something in between can take the header away.
    let found = read(vec![notes(71..=120, 1), notes(21..=70, 1), notes(1..=20, 1), ok("[]")]).await;
    assert_eq!((numbers(&found), found.has_more), (all, false));
}

#[tokio::test]
async fn of_very_many_comments_the_newest_are_read() {
    // One came while they were read, so the last of a page comes again.
    let mut pages = vec![notes(901..=1000, 1)];
    pages.extend((1..=5).map(|page| notes(901 - page * 100 + 1..=1001 - page * 100, 1)));
    let found = read(pages).await;
    assert_eq!((numbers(&found), found.has_more), (Vec::from_iter(501..=1000), true));
}

/// Then nobody knows whether there are older ones, also when none was found.
#[tokio::test]
async fn an_issue_whose_notes_have_no_end_is_left() {
    for (each, found) in [(1, 50), (100_000, 0)] {
        let pages = (0..90).map(|at| notes(1000 - at..=1000 - at, each)).collect();
        let discussion = read(pages).await;
        assert_eq!((discussion.comments.len(), discussion.has_more), (found, true));
    }
}

#[tokio::test]
async fn a_page_of_comments_that_fails_is_no_shorter_list() {
    let (base, _rx) = mock_server(vec![notes(101..=200, 1)]).await;
    assert!(adapter(&base).list_issue_comments(&repo(), 7).await.is_err());
}

/// As GitLab ends every list.
fn last_page(body: &'static str) -> Canned {
    ("200 OK", body, vec![("X-Next-Page", "")])
}

#[tokio::test]
async fn list_comments_parses_history_oldest_first() {
    let (base, mut rx) = mock_server(vec![last_page(
        r#"[
          {"id":2,"body":"second","created_at":"2026-12-20T09:00:00Z","author":{"username":"alice","avatar_url":null}},
          {"id":1,"body":"first","created_at":"2026-12-19T09:00:00Z","author":{"username":"bob","avatar_url":null}}
        ]"#,
    )])
    .await;
    let a = adapter(&base);
    let cs = a.list_comments(&repo(), 7).await.unwrap().comments;
    assert_eq!(cs.len(), 2);
    assert_eq!(cs[0].id, "1");
    assert_eq!(cs[1].author.login, "alice");
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "GET");
    assert!(r.path.starts_with("/projects/owner%2Frepo/merge_requests/7/notes?"), "{}", r.path);
    assert!(r.path.contains("order_by=created_at"), "{}", r.path);
    assert!(r.path.contains("sort=desc"), "{}", r.path);
    assert!(r.path.contains("per_page=100"), "{}", r.path);
}

#[tokio::test]
async fn comments_404_on_both_endpoints_is_not_found() {
    let (base, _rx) = mock_server(vec![
        ("404 Not Found", r#"{"message":"404 Not Found"}"#, vec![]),
        ("404 Not Found", r#"{"message":"404 Not Found"}"#, vec![]),
    ])
    .await;
    let a = adapter(&base);
    let e = a.list_comments(&repo(), 99).await.unwrap_err();
    assert!(matches!(e, IntegrationsError::NotFound { .. }), "{e:?}");
}

#[tokio::test]
async fn whoami_parses_user() {
    let (base, mut rx) =
        mock_server(vec![ok(r#"{"username":"octo","avatar_url":"https://avatars.example/o.png"}"#)]).await;
    let a = adapter(&base);
    let u = a.whoami().await.unwrap();
    assert_eq!(u.login, "octo");
    assert_eq!(u.avatar_url.as_deref(), Some("https://avatars.example/o.png"));
    assert_eq!(rx.recv().await.unwrap().path, "/user");
}

#[tokio::test]
async fn error_normalization() {
    // 401 → Auth; 403 → Auth (GitLab: insufficient scopes, no 403
    // rate-limit convention); 429 → RateLimited (RateLimit-Reset, then
    // Retry-After fallback); 404 → NotFound; 200-garbage → BadResponse;
    // 418 → Http.
    let (base, mut rx) = mock_server(vec![
        ("401 Unauthorized", r#"{"message":"401 Unauthorized"}"#, vec![]),
        ("403 Forbidden", r#"{"message":"403 Forbidden"}"#, vec![]),
        ("429 Too Many Requests", "{}", vec![("RateLimit-Reset", "1799999999")]),
        ("429 Too Many Requests", "{}", vec![("Retry-After", "30")]),
        ("404 Not Found", r#"{"message":"404 Not Found"}"#, vec![]),
        ("200 OK", "this is not json", vec![]),
        ("418 I'm a teapot", r#"{"message":"short and stout"}"#, vec![]),
    ])
    .await;
    let a = adapter(&base);

    let e = a.get_pr(&repo(), 1).await.unwrap_err();
    assert!(matches!(e, IntegrationsError::Auth { status: 401 }), "{e:?}");
    assert!(!e.to_string().contains("SECRETTOKEN"));

    let e = a.get_pr(&repo(), 2).await.unwrap_err();
    assert!(matches!(e, IntegrationsError::Auth { status: 403 }), "{e:?}");

    let e = a.get_pr(&repo(), 3).await.unwrap_err();
    match e {
        IntegrationsError::RateLimited { reset } => assert_eq!(reset.as_deref(), Some("1799999999")),
        other => panic!("{other:?}"),
    }

    let e = a.get_pr(&repo(), 4).await.unwrap_err();
    match e {
        IntegrationsError::RateLimited { reset } => assert_eq!(reset.as_deref(), Some("30")),
        other => panic!("{other:?}"),
    }

    let e = a.get_pr(&repo(), 5).await.unwrap_err();
    assert!(matches!(e, IntegrationsError::NotFound { .. }), "{e:?}");
    assert!(e.to_string().contains("merge request !5"), "{e}");

    let e = a.get_pr(&repo(), 6).await.unwrap_err();
    assert!(matches!(e, IntegrationsError::BadResponse(_)), "{e:?}");

    let e = a.get_pr(&repo(), 7).await.unwrap_err();
    match e {
        IntegrationsError::Http { status, body } => {
            assert_eq!(status, 418);
            assert!(body.contains("short and stout"), "{body}");
        }
        other => panic!("{other:?}"),
    }
    // Every error stayed token-free.
    for _ in 0..7 {
        let r = rx.recv().await.unwrap();
        assert!(!r.body.contains("SECRETTOKEN"));
    }
}

#[test]
fn constructors_reject_empty_token_and_base_url() {
    assert!(matches!(GitLabAdapter::new(""), Err(IntegrationsError::Config(_))));
    assert!(matches!(GitLabAdapter::with_base_url("", TOKEN), Err(IntegrationsError::Config(_))));
    assert!(GitLabAdapter::new(TOKEN).is_ok());
}

#[tokio::test]
async fn adapter_is_usable_as_trait_object() {
    // The UI/CLI hold `Arc<dyn HostingAdapter>` — prove Send+Sync boxing.
    let (base, mut rx) = mock_server(vec![ok(r#"{"username":"octo","avatar_url":null}"#)]).await;
    let boxed: Box<dyn HostingAdapter> = Box::new(adapter(&base));
    assert_eq!(boxed.provider_id(), "gitlab");
    let u = boxed.whoami().await.unwrap();
    assert_eq!(u.login, "octo");
    rx.recv().await.unwrap();
}

/// GitLab has no per-user review events (its approval
/// rules are a different model) — the trait defaults report
/// `Unsupported` instead of half-implementing something.
#[tokio::test]
async fn gitlab_has_no_review_support() {
    let a = adapter("http://127.0.0.1:1"); // never contacted: defaults short-circuit
    let err = a.list_reviews(&repo(), 42).await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Unsupported(_)), "{err:?}");
    let err = a.submit_review(&repo(), 42, ReviewState::Approved, "", None).await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Unsupported(_)), "{err:?}");
}

/// GitLab has no stack-membership concept — the trait
/// default reports `Unsupported` (same pattern as the review defaults).
#[tokio::test]
async fn gitlab_has_no_pr_stack_support() {
    let a = adapter("http://127.0.0.1:1"); // never contacted: default short-circuits
    let err = a.pr_stack(&repo(), 42).await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Unsupported(_)), "{err:?}");
}

/// Live smoke against the real gitlab.com (needs network, NOT a valid
/// token — a bad one proves the whole stack: TLS, headers, error
/// normalization). Run explicitly:
/// `cargo test -p gud-integrations -- --ignored`.
#[tokio::test]
#[ignore = "live network call to gitlab.com"]
async fn live_gitlab_rejects_bad_token() {
    let a = GitLabAdapter::new(TOKEN).unwrap();
    let err = a.whoami().await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Auth { status: 401 }), "{err:?}");
    assert!(!err.to_string().contains("SECRETTOKEN"), "token leaked: {err}");
}

#[tokio::test]
async fn account_repos_are_the_projects_of_the_member() {
    let body = r#"[{"path_with_namespace":"g/sub/p","http_url_to_repo":"https://gitlab.com/g/sub/p.git","visibility":"internal","description":""},
                   {"path_with_namespace":"g/open","http_url_to_repo":"https://gitlab.com/g/open.git","visibility":"public","description":null}]"#;
    let (base, mut rx) = mock_server(vec![("200 OK", body, vec![])]).await;
    let repos = GitLabAdapter::with_base_url(base, TOKEN).unwrap().list_account_repos(300).await.unwrap();
    assert_eq!(repos[0].full_name, "g/sub/p");
    assert!(repos[0].private && !repos[1].private);
    assert!(rx.recv().await.unwrap().path.starts_with("/projects?membership=true"));
}

fn new_pull(head_repo: RepoRef) -> NewPullRequest {
    NewPullRequest {
        head_repo,
        head: "fix/a".into(),
        base: "main".into(),
        title: "Fix a".into(),
        body: "Because".into(),
        draft: true,
    }
}

const CREATED: &str = r#"{"iid":7,"title":"Draft: Fix a","state":"opened","draft":true,"author":null,"source_branch":"fix/a","target_branch":"main","created_at":"","updated_at":"","web_url":"https://gitlab.com/owner/repo/-/merge_requests/7"}"#;

#[tokio::test]
async fn create_pr() {
    let (base, mut rx) = mock_server(vec![("201 Created", CREATED, vec![])]).await;
    let a = adapter(&base);
    let pr = a.create_pr(&repo(), &new_pull(repo())).await.unwrap();
    assert_eq!((pr.number, pr.source_branch.as_str(), pr.target_branch.as_str()), (7, "fix/a", "main"));
    let r = rx.recv().await.unwrap();
    assert_eq!((r.method.as_str(), r.path.as_str()), ("POST", "/projects/owner%2Frepo/merge_requests"));
    let sent: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(
        sent,
        serde_json::json!({"title":"Draft: Fix a","description":"Because","source_branch":"fix/a","target_branch":"main"})
    );
}

#[tokio::test]
async fn create_pr_from_a_fork() {
    let (base, mut rx) = mock_server(vec![ok(r#"{"id":99}"#), ("201 Created", CREATED, vec![])]).await;
    let a = adapter(&base);
    a.create_pr(&repo(), &new_pull(RepoRef::new("me", "fork"))).await.unwrap();
    assert_eq!(rx.recv().await.unwrap().path, "/projects/owner%2Frepo");
    let r = rx.recv().await.unwrap();
    assert_eq!(r.path, "/projects/me%2Ffork/merge_requests");
    assert!(r.body.contains("\"target_project_id\":99"), "{}", r.body);
}

#[tokio::test]
async fn repo_info_and_branches() {
    let (base, mut rx) = mock_server(vec![
        ok(r#"{"default_branch":"main","forked_from_project":{"path_with_namespace":"up/group/repo"}}"#),
        ok(r#"[{"name":"main"},{"name":"fix/a"}]"#),
    ])
    .await;
    let a = adapter(&base);
    let info = a.repo_info(&repo()).await.unwrap();
    assert_eq!(info.default_branch.as_deref(), Some("main"));
    assert_eq!(info.parent, Some(RepoRef::new("up/group", "repo")));
    assert_eq!(a.list_branches(&repo()).await.unwrap(), ["main", "fix/a"]);
    assert_eq!(rx.recv().await.unwrap().path, "/projects/owner%2Frepo");
    assert_eq!(
        rx.recv().await.unwrap().path,
        "/projects/owner%2Frepo/repository/branches?per_page=100&page=1"
    );
}

#[tokio::test]
async fn only_the_commits_that_were_seen_are_merged() {
    let (base, mut rx) = mock_server(vec![
        ok(r#"{"iid":42,"title":"T","state":"opened","sha":"abc","author":{"username":"ann"},"source_branch":"x","target_branch":"main","created_at":"","updated_at":"","web_url":""}"#),
        ("409 Conflict", r#"{"message":"SHA does not match HEAD of source branch"}"#, vec![]),
    ])
    .await;
    let a = adapter(&base);
    let seen = a.get_pr(&repo(), 42).await.unwrap().head_commit;
    assert_eq!(seen.as_deref(), Some("abc"));
    rx.recv().await.unwrap();
    let error = a.merge_pr(&repo(), 42, MergeMethod::Squash, seen.as_deref()).await.unwrap_err();
    assert!(matches!(error, IntegrationsError::NewCommits), "{error:?}");
    assert!(rx.recv().await.unwrap().body.contains(r#""sha":"abc""#));
}

/// The newest first. One that was written between two pages moves the others.
#[tokio::test]
async fn all_pages_of_a_discussion_are_read_and_of_a_very_long_one_the_end() {
    let notes = |ids: std::ops::RangeInclusive<u32>| {
        let one = |id| format!(r#"{{"id":{id},"body":"","created_at":"","author":{{"username":"ann"}}}}"#);
        ok(&*format!("[{}]", ids.rev().map(one).collect::<Vec<_>>().join(",")).leak())
    };
    let mut pages = vec![notes(31..=130), notes(1..=31), ok("[]")];
    pages.extend((1..=6).rev().map(|page| notes(page * 100 + 1..=page * 100 + 100)));
    pages.extend([notes(31..=130), ("500 Internal Server Error", "{}", vec![])]);
    let (base, _rx) = mock_server(pages).await;
    let a = adapter(&base);
    for (count, first, last, has_more) in [(130, "1", "130", false), (500, "201", "700", true)] {
        let all = a.list_comments(&repo(), 7).await.unwrap();
        assert_eq!((all.comments.len(), all.has_more), (count, has_more));
        let ends = [&all.comments[0], all.comments.last().unwrap()].map(|comment| comment.id.as_str());
        assert_eq!(ends, [first, last]);
    }
    assert!(a.list_comments(&repo(), 7).await.is_err(), "a part is not the whole");
}

/// A server can put fewer on a page than it was asked for.
#[tokio::test]
async fn a_short_page_is_not_the_end_of_a_discussion() {
    let notes = |ids: std::ops::RangeInclusive<u32>, next: &'static str| -> Canned {
        let one = |id| format!(r#"{{"id":{id},"body":"","created_at":"","author":{{"username":"ann"}}}}"#);
        let page = format!("[{}]", ids.rev().map(one).collect::<Vec<_>>().join(","));
        ("200 OK", page.leak(), if next == "-" { vec![] } else { vec![("X-Next-Page", next)] })
    };
    for (name, pages) in [
        ("it says so", vec![notes(41..=60, "2"), notes(21..=40, "3"), notes(1..=20, "")]),
        ("it says nothing", vec![notes(41..=60, "-"), notes(21..=40, "-"), notes(1..=20, "-"), ok("[]")]),
        // Always the same page.
        ("it goes round", vec![notes(1..=60, "2"), notes(1..=60, "2")]),
    ] {
        let (base, _rx) = mock_server(pages).await;
        let all = adapter(&base).list_comments(&repo(), 7).await.expect(name);
        let ids: Vec<usize> = all.comments.iter().map(|comment| comment.id.parse().unwrap()).collect();
        assert_eq!(ids, Vec::from_iter(1..=60), "{name}");
    }
}
