//! Mock-server tests for the Bitbucket adapter.
//!
//! Pattern: `github_mock.rs` (raw TcpListener + scripted canned-response
//! queue + request capture). Fully hermetic — no api.bitbucket.org
//! calls. The auth-header assertion decodes the captured Basic header
//! and checks how the token is sent.

use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use gud_integrations::{
    BitbucketAdapter, HostingAdapter, IntegrationsError, IssueState, MergeMethod, MergeOutcome,
    NewPullRequest, PrState, RepoRef,
};

/// A distinctively-recognizable token: must never appear in any
/// error or recorded response body.
const TOKEN: &str = "bbp_SECRETTOKEN_do_not_leak";

#[derive(Debug)]
struct Recorded {
    method: String,
    /// Path + query, e.g. `/repositories/o/r/pullrequests?state=OPEN&…`.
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

fn adapter(base: &str) -> BitbucketAdapter {
    BitbucketAdapter::with_base_url(base, TOKEN).unwrap()
}

fn repo() -> RepoRef {
    RepoRef::new("workspace", "repo")
}

fn assert_bearer_auth(rec: &Recorded) {
    assert_eq!(header(rec, "authorization"), format!("Bearer {TOKEN}"));
}

/// HAL page with four PRs: OPEN, MERGED (author without display_name →
/// account_id fallback), SUPERSEDED (null author → "unknown", draft),
/// and an unknown future state (defensive → Open).
const PR_PAGE: &str = r#"{"values":[
  {"id":41,"title":"Open one","state":"OPEN","draft":false,
   "author":{"display_name":"Alice","account_id":"aaa","links":{"avatar":{"href":"https://example.com/a.png"}}},
   "source":{"branch":{"name":"feature/a"}},"destination":{"branch":{"name":"main"}},
   "created_on":"2026-12-19T09:00:00Z","updated_on":"2026-12-20T09:00:00Z",
   "links":{"html":{"href":"https://bitbucket.org/workspace/repo/pull-requests/41"}}},
  {"id":42,"title":"Merged one","state":"MERGED","draft":false,
   "author":{"account_id":"bbb"},
   "source":{"branch":{"name":"feature/b"}},"destination":{"branch":{"name":"main"}},
   "created_on":"2026-12-18T09:00:00Z","updated_on":"2026-12-20T10:00:00Z",
   "links":{"html":{"href":"https://bitbucket.org/workspace/repo/pull-requests/42"}}},
  {"id":43,"title":"Superseded one","state":"SUPERSEDED","draft":true,
   "author":null,
   "source":{"branch":{"name":"feature/c"}},"destination":{"branch":{"name":"main"}},
   "created_on":"2026-12-17T09:00:00Z","updated_on":"2026-12-19T10:00:00Z",
   "links":{"html":{"href":"https://bitbucket.org/workspace/repo/pull-requests/43"}}},
  {"id":44,"title":"Future state","state":"SOMETHING_NEW","draft":false,
   "author":{"display_name":"Carol"},
   "source":{"branch":{"name":"feature/d"}},"destination":{"branch":{"name":"main"}},
   "created_on":"2026-12-16T09:00:00Z","updated_on":"2026-12-21T09:00:00Z",
   "links":{"html":{"href":"https://bitbucket.org/workspace/repo/pull-requests/44"}}}
]}"#;

#[tokio::test]
async fn whoami_parses_user_and_sends_the_token() {
    let (base, mut rx) = mock_server(vec![ok(r#"{"account_id":"acc-1","display_name":"Bit Bucket",
        "links":{"avatar":{"href":"https://example.com/avatar.png"}}}"#)])
    .await;
    let a = adapter(&base);
    let u = a.whoami().await.unwrap();
    assert_eq!(u.login, "Bit Bucket");
    assert_eq!(u.avatar_url.as_deref(), Some("https://example.com/avatar.png"));
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "GET");
    assert_eq!(r.path, "/user");
    assert_bearer_auth(&r);
    assert_eq!(header(&r, "user-agent"), "GitGud");
}

#[tokio::test]
async fn list_prs_query_and_state_mapping() {
    let (base, mut rx) = mock_server(vec![ok(PR_PAGE), ok(r#"{"values":[]}"#), ok(r#"{"values":[]}"#)]).await;
    let a = adapter(&base);

    let prs = a.list_prs(&repo(), PrState::Open, 50).await.unwrap();
    let r1 = rx.recv().await.unwrap();
    assert_eq!(r1.method, "GET");
    assert!(r1.path.starts_with("/repositories/workspace/repo/pullrequests?"), "{}", r1.path);
    assert!(r1.path.contains("state=OPEN"), "{}", r1.path);
    assert!(r1.path.contains("pagelen=50"), "{}", r1.path);
    assert!(r1.path.contains("sort=-updated_on"), "{}", r1.path);
    assert_bearer_auth(&r1);
    assert_eq!(prs.len(), 4);
    // OPEN: display_name author + avatar + branches + url + labels empty.
    assert_eq!(prs[0].number, 41);
    assert_eq!(prs[0].state, PrState::Open);
    assert_eq!(prs[0].author.login, "Alice");
    assert_eq!(prs[0].author.avatar_url.as_deref(), Some("https://example.com/a.png"));
    assert_eq!(prs[0].source_branch, "feature/a");
    assert_eq!(prs[0].target_branch, "main");
    assert_eq!(prs[0].url, "https://bitbucket.org/workspace/repo/pull-requests/41");
    assert!(prs[0].labels.is_empty());
    // MERGED: author without display_name falls back to account_id.
    assert_eq!(prs[1].state, PrState::Merged);
    assert_eq!(prs[1].author.login, "bbb");
    assert_eq!(prs[1].author.avatar_url, None);
    // SUPERSEDED reads as Closed; null author → "unknown"; draft passthrough.
    assert_eq!(prs[2].state, PrState::Closed);
    assert!(prs[2].draft);
    assert_eq!(prs[2].author.login, "unknown");
    // Unknown future state is defensive-Open.
    assert_eq!(prs[3].state, PrState::Open);

    // The filter values are the API's uppercase wire states.
    let _ = a.list_prs(&repo(), PrState::Merged, 50).await.unwrap();
    let r2 = rx.recv().await.unwrap();
    assert!(r2.path.contains("state=MERGED"), "{}", r2.path);
    let _ = a.list_prs(&repo(), PrState::Closed, 50).await.unwrap();
    let r3 = rx.recv().await.unwrap();
    assert!(r3.path.contains("state=DECLINED&state=SUPERSEDED"), "{}", r3.path);
}

/// It may put fewer on a page than it is asked for, and names the next one.
#[tokio::test]
async fn list_prs_reads_as_many_pages_as_it_takes() {
    let page = |ids: std::ops::RangeInclusive<u32>, next: &str| {
        let one = |id| format!(r#"{{"type":"pullrequest","id":{id},"title":"T","state":"OPEN"}}"#);
        let values = ids.map(one).collect::<Vec<_>>().join(",");
        ok(&*format!(r#"{{"values":[{values}]{next}}}"#).leak())
    };
    let (base, mut rx) = mock_server(vec![
        page(1..=30, r#","next":"https://evil.invalid/x""#),
        page(31..=60, r#","next":"https://evil.invalid/x?pagelen=30&page=a%2Bb""#),
        page(61..=90, r#","next":"https://evil.invalid/x?page=4""#),
    ])
    .await;
    let found = adapter(&base).list_prs(&repo(), PrState::Open, 70).await.unwrap();
    assert_eq!(found.iter().map(|pull| pull.number).collect::<Vec<_>>(), Vec::from_iter(1..=70));
    let asked = [rx.recv().await.unwrap(), rx.recv().await.unwrap(), rx.recv().await.unwrap()];
    for (request, page) in
        asked.iter().zip(["pagelen=50&page=1", "pagelen=50&page=2", "pagelen=50&page=a%2Bb"])
    {
        assert!(request.path.starts_with("/repositories/workspace/repo/pullrequests?"), "{}", request.path);
        assert!(request.path.ends_with(page), "{}", request.path);
    }
}

/// Only the type is always there, says its description, which also has the text
/// under another name than the one to send it with.
#[tokio::test]
async fn a_pull_request_is_read_with_what_there_is() {
    let (base, _rx) = mock_server(vec![
        ok(r#"{"type":"pullrequest","id":7,"title":"T","state":"OPEN","summary":{"type":"rendered","raw":"Why","markup":"markdown","html":"<p>Why</p>"},
            "source":{"repository":null,"branch":{"name":"x"},"commit":null},"destination":{"branch":{"name":"main"}}}"#),
        ok(r#"{"type":"pullrequest","id":8,"title":"T","state":"OPEN","description":"","summary":{"raw":"Why"}}"#),
    ])
    .await;
    let a = adapter(&base);
    let pull = a.get_pr(&repo(), 7).await.unwrap();
    assert_eq!((pull.body.as_str(), pull.source_branch.as_str(), pull.head_commit), ("Why", "x", None));
    assert_eq!(a.get_pr(&repo(), 8).await.unwrap().number, 8);
}

#[tokio::test]
async fn get_pr_parses_single_object() {
    let (base, mut rx) =
        mock_server(vec![ok(r#"{"id":42,"title":"Merged one","state":"MERGED","draft":false,
        "author":{"display_name":"Bob","account_id":"bbb"},
        "source":{"branch":{"name":"feature/b"}},"destination":{"branch":{"name":"main"}},
        "created_on":"2026-12-18T09:00:00Z","updated_on":"2026-12-20T10:00:00Z",
        "links":{"html":{"href":"https://bitbucket.org/workspace/repo/pull-requests/42"}}}"#)])
        .await;
    let a = adapter(&base);
    let pr = a.get_pr(&repo(), 42).await.unwrap();
    assert_eq!(pr.number, 42);
    assert_eq!(pr.title, "Merged one");
    assert_eq!(pr.state, PrState::Merged);
    assert_eq!(pr.source_branch, "feature/b");
    assert_eq!(pr.target_branch, "main");
    let r = rx.recv().await.unwrap();
    assert_eq!(r.path, "/repositories/workspace/repo/pullrequests/42");
}

#[tokio::test]
async fn merge_pr_sends_strategy_and_maps_responses() {
    // 200 (merged now), 202 (merge queue accepted, Location header),
    // 200 again (rebase success), 409 (a branch changed meanwhile),
    // 400 (strategy not allowed → Http).
    let (base, mut rx) = mock_server(vec![
        ok(r#"{"id":42,"state":"MERGED"}"#),
        ("202 Accepted", "", vec![("Location", "https://bitbucket.org/2.0/queues/entry/1")]),
        ok(r#"{"id":42,"state":"MERGED"}"#),
        ("409 Conflict", "", vec![]),
        (
            "400 Bad Request",
            r#"{"type":"error","detail":"merge_strategy 'rebase_merge' is not allowed"}"#,
            vec![],
        ),
    ])
    .await;
    let a = adapter(&base);

    // Strategy wire values per method (merge_commit/squash/
    // rebase_merge) + close_source_branch false; POST to .../merge.
    a.merge_pr(&repo(), 42, MergeMethod::Merge, None).await.unwrap();
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "POST");
    assert_eq!(r.path, "/repositories/workspace/repo/pullrequests/42/merge");
    assert!(r.body.contains("\"merge_strategy\":\"merge_commit\""), "{}", r.body);
    assert!(r.body.contains("\"close_source_branch\":false"), "{}", r.body);
    assert_bearer_auth(&r);

    a.merge_pr(&repo(), 42, MergeMethod::Squash, None).await.unwrap();
    let r = rx.recv().await.unwrap();
    assert!(r.body.contains("\"merge_strategy\":\"squash\""), "{}", r.body);

    a.merge_pr(&repo(), 42, MergeMethod::Rebase, None).await.unwrap();
    let r = rx.recv().await.unwrap();
    assert!(r.body.contains("\"merge_strategy\":\"rebase_merge\""), "{}", r.body);

    // It is not about conflicts: those are a 400 with their reason.
    let err = a.merge_pr(&repo(), 42, MergeMethod::Merge, None).await.unwrap_err();
    assert!(err.to_string().contains("changed meanwhile"), "{err}");
    assert!(!err.to_string().contains("SECRETTOKEN"));

    // 400 = repo settings refused the strategy → Http with the snippet.
    let err = a.merge_pr(&repo(), 42, MergeMethod::Rebase, None).await.unwrap_err();
    match err {
        IntegrationsError::Http { status, body } => {
            assert_eq!(status, 400);
            assert!(body.contains("not allowed"), "{body}");
        }
        other => panic!("{other:?}"),
    }
    // Queue exhausted: a surprise extra request gets the mock's 500 →
    // Http (the harness detects unexpected calls).
    let err = a.merge_pr(&repo(), 42, MergeMethod::Merge, None).await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Http { status: 500, .. }), "{err:?}");
}

#[tokio::test]
async fn a_merge_that_waits_is_not_told_as_merged() {
    let place = vec![("Location", "https://bitbucket.org/2.0/queues/entry/1")];
    let (base, _rx) = mock_server(vec![
        ("202 Accepted", "", place),
        ok(r#"{"id":42,"state":"OPEN","queued":true}"#),
        ok(r#"{"id":42,"state":"OPEN","queued":false}"#),
        ok(r#"{"id":42,"state":"MERGED","queued":true}"#),
        ok(""),
    ])
    .await;
    let a = adapter(&base);
    use MergeOutcome::{Merged, Queued};
    for expected in [Queued, Queued, Merged, Merged, Merged] {
        assert_eq!(a.merge_pr(&repo(), 42, MergeMethod::Squash, None).await.unwrap(), expected);
    }
}

#[tokio::test]
async fn add_comment_posts_raw_content_and_parses() {
    let (base, mut rx) = mock_server(vec![ok(
        r#"{"id":1001,"content":{"raw":"lgtm","markup":"markdown","html":"<p>lgtm</p>"},"created_on":"2026-12-21T08:00:00Z","user":{"display_name":"Carol","account_id":"ccc"}}"#,
    )])
    .await;
    let a = adapter(&base);
    let c = a.add_comment(&repo(), 7, "lgtm").await.unwrap();
    assert_eq!(c.id, "1001");
    assert_eq!(c.body, "lgtm");
    assert_eq!(c.author.login, "Carol");
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "POST");
    assert_eq!(r.path, "/repositories/workspace/repo/pullrequests/7/comments");
    assert!(r.body.contains("\"raw\":\"lgtm\""), "{}", r.body);
}

/// As its public description has it (`pullrequest_comment`).
const COMMENT: &str = r#"{
  "type":"pullrequest_comment","id":530189023,"created_on":"2026-12-21T08:00:00.123456+00:00",
  "updated_on":"2026-12-21T08:00:00.123456+00:00",
  "content":{"type":"rendered","raw":"lgtm","markup":"markdown","html":"<p>lgtm</p>"},
  "user":{"type":"user","display_name":"Carol","uuid":"{504c3b62-8120-4f0c-a7bc-87800b9d6f70}","account_id":"ccc","nickname":"carol",
    "links":{"self":{"href":"https://api.bitbucket.org/2.0/users/x"},"avatar":{"href":"https://example.com/c.png"}}},
  "deleted":false,"pending":false,"pullrequest":{"type":"pullrequest","id":7,"title":"T","links":{}},
  "links":{"self":{"href":"https://api.bitbucket.org/2.0/x"},"html":{"href":"https://bitbucket.org/x"}}
}"#;

/// One that cannot be read looks like one that was not sent, and is sent again.
#[tokio::test]
async fn a_comment_is_read_as_bitbucket_describes_it() {
    let list = format!(r#"{{"size":1,"page":1,"pagelen":100,"values":[{COMMENT}]}}"#).leak();
    let (base, _rx) = mock_server(vec![("201 Created", COMMENT, vec![]), ok(list)]).await;
    let a = adapter(&base);
    let sent = a.add_comment(&repo(), 7, "lgtm").await.unwrap();
    assert_eq!(
        (sent.id.as_str(), sent.body.as_str(), sent.author.login.as_str()),
        ("530189023", "lgtm", "Carol")
    );
    assert_eq!(a.list_comments(&repo(), 7).await.unwrap().comments, [sent]);
}

/// Bitbucket keeps the place of a deleted one, and shows a person those of
/// their review that is not sent yet.
#[tokio::test]
async fn only_comments_that_others_can_read_are_shown() {
    let (base, _rx) = mock_server(vec![
        ok(r#"{"next":"https://x/?page=2","values":[{"type":"pullrequest_comment","id":9,"deleted":true},
            {"type":"pullrequest_comment","id":8,"deleted":false,"pending":true,"content":{"raw":"not yet"}}]}"#),
        ok(r#"{"values":[{"type":"pullrequest_comment","id":7,"content":{"raw":"said"}}]}"#),
    ])
    .await;
    let all = adapter(&base).list_comments(&repo(), 7).await.unwrap();
    assert_eq!(all.comments.iter().map(|one| one.body.as_str()).collect::<Vec<_>>(), ["said"]);
}

#[tokio::test]
async fn list_comments_parses_hal_values() {
    let (base, mut rx) = mock_server(vec![ok(
        r#"{"values":[
          {"id":2,"content":{"raw":"second"},"created_on":"2026-12-20T09:00:00Z","user":{"display_name":"Alice"}},
          {"id":1,"content":{"raw":"first"},"created_on":"2026-12-19T09:00:00Z","user":{"display_name":"Bob"}}
        ]}"#,
    )])
    .await;
    let a = adapter(&base);
    let cs = a.list_comments(&repo(), 7).await.unwrap().comments;
    assert_eq!(cs.len(), 2);
    assert_eq!(cs[0].id, "1");
    assert_eq!(cs[0].body, "first");
    assert_eq!(cs[1].author.login, "Alice");
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "GET");
    assert!(r.path.starts_with("/repositories/workspace/repo/pullrequests/7/comments?"), "{}", r.path);
    assert!(r.path.contains("sort=-created_on"), "{}", r.path);
    assert!(r.path.contains("pagelen=100"), "{}", r.path);
}

#[tokio::test]
async fn list_issues_is_unsupported() {
    // Out of 6h scope: the error is the capability
    // gap; no request is made (no server needed).
    let a = BitbucketAdapter::new(TOKEN).unwrap();
    let err = a.list_issues(&repo(), IssueState::Open, 20).await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
}

#[tokio::test]
async fn error_normalization() {
    // 401 → Auth; 403 → Auth (Bitbucket signals permissions, not rate
    // limits, with 403); 429 → RateLimited; 404 → NotFound;
    // 200-garbage → BadResponse; 418 → Http.
    let (base, mut rx) = mock_server(vec![
        ("401 Unauthorized", r#"{"type":"error"}"#, vec![]),
        ("403 Forbidden", r#"{"type":"error"}"#, vec![]),
        ("429 Too Many Requests", "{}", vec![]),
        ("404 Not Found", r#"{"type":"error"}"#, vec![]),
        ("200 OK", "this is not json", vec![]),
        ("418 I'm a teapot", r#"{"detail":"short and stout"}"#, vec![]),
    ])
    .await;
    let a = adapter(&base);

    let e = a.get_pr(&repo(), 1).await.unwrap_err();
    assert!(matches!(e, IntegrationsError::Auth { status: 401 }), "{e:?}");
    assert!(!e.to_string().contains("SECRETTOKEN"));

    let e = a.get_pr(&repo(), 2).await.unwrap_err();
    assert!(matches!(e, IntegrationsError::Auth { status: 403 }), "{e:?}");

    let e = a.get_pr(&repo(), 3).await.unwrap_err();
    assert!(matches!(e, IntegrationsError::RateLimited { reset: None }), "{e:?}");

    let e = a.get_pr(&repo(), 4).await.unwrap_err();
    assert!(matches!(e, IntegrationsError::NotFound { .. }), "{e:?}");
    assert!(e.to_string().contains("pull request #4"), "{e}");

    let e = a.get_pr(&repo(), 5).await.unwrap_err();
    assert!(matches!(e, IntegrationsError::BadResponse(_)), "{e:?}");

    let e = a.get_pr(&repo(), 6).await.unwrap_err();
    match e {
        IntegrationsError::Http { status, body } => {
            assert_eq!(status, 418);
            assert!(body.contains("short and stout"), "{body}");
        }
        other => panic!("{other:?}"),
    }
    // Every error stayed token-free.
    for _ in 0..6 {
        let r = rx.recv().await.unwrap();
        assert!(!r.body.contains("SECRETTOKEN"));
    }
}

#[tokio::test]
async fn names_the_permissions_a_token_lacks() {
    let refusal = r#"{"type":"error","error":{"message":"Your credentials lack one or more required privilege scopes.",
        "detail":{"granted":["read:user:bitbucket"],"required":["read:user:bitbucket","read:pullrequest:bitbucket"]}}}"#;
    let (base, _rx) = mock_server(vec![("403 Forbidden", refusal, vec![])]).await;
    let error = adapter(&base).get_pr(&repo(), 1).await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "Bitbucket: the token lacks permissions this needs: read:pullrequest:bitbucket"
    );
}

#[test]
fn constructors_reject_empty_token_and_base_url() {
    assert!(matches!(BitbucketAdapter::new(""), Err(IntegrationsError::Config(_))));
    assert!(matches!(BitbucketAdapter::with_base_url("", TOKEN), Err(IntegrationsError::Config(_))));
    assert!(BitbucketAdapter::new(TOKEN).is_ok());
}

#[tokio::test]
async fn adapter_is_usable_as_trait_object() {
    // The UI/CLI hold `Box<dyn HostingAdapter>` — prove Send+Sync boxing.
    let (base, mut rx) = mock_server(vec![ok(r#"{"account_id":"acc-1","display_name":"Bit Bucket"}"#)]).await;
    let boxed: Box<dyn HostingAdapter> = Box::new(adapter(&base));
    assert_eq!(boxed.provider_id(), "bitbucket");
    let u = boxed.whoami().await.unwrap();
    assert_eq!(u.login, "Bit Bucket");
    rx.recv().await.unwrap();
}

/// Live smoke against the real api.bitbucket.org (needs network, NOT a
/// valid token — a bad one proves the whole stack: TLS, Bearer
/// auth, error normalization). Run explicitly:
/// `cargo test -p gud-integrations -- --ignored`.
#[tokio::test]
#[ignore = "live network call to api.bitbucket.org"]
async fn live_bitbucket_rejects_a_bad_token() {
    let a = BitbucketAdapter::new(TOKEN).unwrap();
    let err = a.whoami().await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Auth { status: 401 }), "{err:?}");
    assert!(!err.to_string().contains("SECRETTOKEN"), "token leaked: {err}");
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

const CREATED: &str = r#"{"id":7,"title":"Fix a","state":"OPEN","draft":true,"source":{"branch":{"name":"fix/a"}},"destination":{"branch":{"name":"main"}},"created_on":"","updated_on":"","links":{"html":{"href":"https://bitbucket.org/workspace/repo/pull-requests/7"}}}"#;

#[tokio::test]
async fn create_pr() {
    let (base, mut rx) = mock_server(vec![("201 Created", CREATED, vec![])]).await;
    let a = adapter(&base);
    let pr = a.create_pr(&repo(), &new_pull(repo())).await.unwrap();
    assert_eq!((pr.number, pr.source_branch.as_str(), pr.target_branch.as_str()), (7, "fix/a", "main"));
    let r = rx.recv().await.unwrap();
    assert_eq!((r.method.as_str(), r.path.as_str()), ("POST", "/repositories/workspace/repo/pullrequests"));
    let sent: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(
        sent,
        serde_json::json!({"title":"Fix a","description":"Because","draft":true,"source":{"branch":{"name":"fix/a"},"repository":{"full_name":"workspace/repo"}},"destination":{"branch":{"name":"main"}}})
    );
}

#[tokio::test]
async fn repo_info_and_branches() {
    let (base, mut rx) = mock_server(vec![
        ok(r#"{"mainbranch":{"name":"main"},"parent":{"full_name":"up/repo"}}"#),
        ok(r#"{"values":[{"name":"main"}],"next":"https://x/?page=2"}"#),
        ok(r#"{"values":[{"name":"fix/a"}]}"#),
    ])
    .await;
    let a = adapter(&base);
    let info = a.repo_info(&repo()).await.unwrap();
    assert_eq!(info.default_branch.as_deref(), Some("main"));
    assert_eq!(info.parent, Some(RepoRef::new("up", "repo")));
    assert_eq!(a.list_branches(&repo()).await.unwrap(), ["main", "fix/a"]);
    assert_eq!(rx.recv().await.unwrap().path, "/repositories/workspace/repo");
    assert_eq!(
        rx.recv().await.unwrap().path,
        "/repositories/workspace/repo/refs/branches?pagelen=100&page=1"
    );
}

#[tokio::test]
async fn account_repos_come_from_every_workspace_and_page() {
    let repo = |name: &str, next: &str| -> &'static str {
        let body = format!(
            r#"{{"values":[{{"full_name":"{name}","is_private":true,"description":"","links":{{"clone":[
                {{"name":"ssh","href":"git@bitbucket.org:{name}.git"}},{{"name":"https","href":"https://ann@bitbucket.org/{name}.git"}}]}}}}]{next}}}"#
        );
        Box::leak(body.into_boxed_str())
    };
    let workspaces = r#"{"values":[{"workspace":{"slug":"one"}},{"workspace":{"slug":"two"}}]}"#;
    let (base, mut rx) = mock_server(vec![
        ("200 OK", workspaces, vec![]),
        ("200 OK", repo("one/a", r#","next":"https://x""#), vec![]),
        ("200 OK", repo("one/b", ""), vec![]),
        ("200 OK", repo("two/c", ""), vec![]),
    ])
    .await;
    let repos = adapter(&base).list_account_repos(300).await.unwrap();
    let names: Vec<_> = repos.iter().map(|repo| repo.full_name.as_str()).collect();
    assert_eq!(names, ["one/a", "one/b", "two/c"]);
    assert_eq!(repos[0].clone_url, "https://ann@bitbucket.org/one/a.git");
    assert_eq!((repos[0].private, &repos[0].description), (true, &None));
    let mut paths = Vec::new();
    for _ in 0..4 {
        paths.push(rx.recv().await.unwrap().path);
    }
    assert!(paths[0].starts_with("/user/workspaces?"), "{paths:?}");
    assert!(paths[1].starts_with("/repositories/one?role=member&sort=-updated_on&"), "{paths:?}");
    assert!(paths[2].ends_with("page=2") && paths[3].starts_with("/repositories/two?"), "{paths:?}");
}

/// It cannot be told which ones, so GitGud looks right before.
#[tokio::test]
async fn only_the_commits_that_were_seen_are_merged() {
    let now = r#"{"id":42,"title":"T","state":"OPEN","source":{"branch":{"name":"x"},"commit":{"hash":"0123456789ab"}},"destination":{"branch":{"name":"main"}},"created_on":"","updated_on":"","links":{"html":{"href":""}}}"#;
    let (base, mut rx) = mock_server(vec![
        ok(now),
        ok(now),
        ("409 Conflict", "", vec![]),
        ok(&*now.replace("0123456789ab", "ffff56789abc").leak()),
        ok(now),
        ok("{}"),
    ])
    .await;
    let a = adapter(&base);
    let error = a.merge_pr(&repo(), 42, MergeMethod::Merge, Some("ba9876543210")).await.unwrap_err();
    assert!(matches!(error, IntegrationsError::NewCommits), "{error:?}");
    // One came right between the look and the merge.
    let error = a.merge_pr(&repo(), 42, MergeMethod::Merge, Some("0123456789ab")).await.unwrap_err();
    assert!(matches!(error, IntegrationsError::NewCommits), "{error:?}");
    // It gives the beginning of a hash.
    a.merge_pr(&repo(), 42, MergeMethod::Merge, Some("0123456789abcdef")).await.unwrap();
    let mut methods = Vec::new();
    for _ in 0..6 {
        methods.push(rx.recv().await.unwrap().method);
    }
    assert_eq!(methods, ["GET", "GET", "POST", "GET", "GET", "POST"], "nothing was sent for the first");
}

/// The newest first. The address of the next page is not followed.
#[tokio::test]
async fn all_pages_of_a_discussion_are_read_and_of_a_very_long_one_the_end() {
    let page = |ids: std::ops::RangeInclusive<u32>, next: bool| {
        let one = |id| format!(r#"{{"id":{id},"content":{{"raw":""}},"created_on":"","user":null}}"#);
        let values = ids.rev().map(one).collect::<Vec<_>>().join(",");
        let next = if next { r#","next":"https://evil.invalid/x""# } else { "" };
        ok(&*format!(r#"{{"values":[{values}]{next}}}"#).leak())
    };
    let mut pages = vec![page(31..=130, true), page(1..=30, false)];
    pages.extend((1..=6).rev().map(|at| page(at * 100 + 1..=at * 100 + 100, true)));
    pages.extend([page(31..=130, true), ("500 Internal Server Error", "{}", vec![])]);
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
