//! Mock-server tests for the GitHub adapter.
//!
//! Pattern: gud-ai `tests/client_mock.rs` (raw TcpListener + canned
//! responses) extended to a scripted response queue with per-response
//! headers and request capture. Fully hermetic — no api.github.com calls.

use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use gud_integrations::{
    GitHubAdapter, HostingAdapter, IntegrationsError, IssueState, MergeMethod, NewPullRequest, PrState,
    Provider, RepoRef, ReviewState,
};

/// A distinctively-recognizable token: must never appear in any error.
const TOKEN: &str = "ghp_SECRETTOKEN_do_not_leak";

#[derive(Debug)]
struct Recorded {
    method: String,
    /// Path + query, e.g. `/repos/o/r/pulls?state=open&…`.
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

fn adapter(base: &str) -> GitHubAdapter {
    GitHubAdapter::with_base_url(base, TOKEN).unwrap()
}

fn repo() -> RepoRef {
    RepoRef::new("owner", "repo")
}

/// Three PRs: open, closed+merged, closed-unmerged.
const PR_LIST: &str = r#"[
  {"number":41,"title":"Open one","state":"open","draft":false,
   "user":{"login":"alice","avatar_url":"https://avatars.example/a.png"},
   "head":{"ref":"feature/a"},"base":{"ref":"main"},
   "created_at":"2026-12-19T09:00:00Z","updated_at":"2026-12-20T09:00:00Z",
   "html_url":"https://github.com/owner/repo/pull/41",
   "labels":[{"name":"enhancement","color":"a2eeef"}]},
  {"number":42,"title":"Merged one","state":"closed","merged_at":"2026-12-20T10:00:00Z","draft":false,
   "user":{"login":"bob","avatar_url":null},
   "head":{"ref":"feature/b"},"base":{"ref":"main"},
   "created_at":"2026-12-18T09:00:00Z","updated_at":"2026-12-20T10:00:00Z",
   "html_url":"https://github.com/owner/repo/pull/42","labels":[]},
  {"number":43,"title":"Closed one","state":"closed","merged_at":null,"draft":true,
   "user":null,
   "head":{"ref":"feature/c"},"base":{"ref":"main"},
   "created_at":"2026-12-17T09:00:00Z","updated_at":"2026-12-19T10:00:00Z",
   "html_url":"https://github.com/owner/repo/pull/43","labels":[]}
]"#;

#[tokio::test]
async fn list_prs_request_shape_and_state_filters() {
    let (base, mut rx) = mock_server(vec![ok(PR_LIST)]).await;
    let a = adapter(&base);

    let open = a.list_prs(&repo(), PrState::Open, 50).await.unwrap();
    let r1 = rx.recv().await.unwrap();
    assert_eq!(r1.method, "GET");
    assert!(r1.path.starts_with("/repos/owner/repo/pulls?"), "{}", r1.path);
    assert!(r1.path.contains("state=open"), "{}", r1.path);
    assert!(r1.path.contains("per_page=50"), "{}", r1.path);
    assert!(r1.path.contains("sort=updated"), "{}", r1.path);
    assert!(r1.path.contains("direction=desc"), "{}", r1.path);
    assert_eq!(header(&r1, "authorization"), format!("Bearer {TOKEN}"));
    assert_eq!(header(&r1, "user-agent"), "GitGud");
    assert_eq!(header(&r1, "x-github-api-version"), "2022-11-28");
    assert_eq!(open.len(), 3);
    assert_eq!(open[0].number, 41);
    assert_eq!(open[0].state, PrState::Open);
    assert_eq!(open[0].author.login, "alice");
    assert_eq!(open[0].source_branch, "feature/a");
    assert_eq!(open[0].target_branch, "main");
    assert_eq!(open[0].labels[0].name, "enhancement");
    assert_eq!(open[0].labels[0].color, "a2eeef");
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
async fn get_pr_parses_single() {
    let (base, mut rx) = mock_server(vec![ok(
        r#"{"number":42,"title":"Merged one","state":"closed","merged_at":"2026-12-20T10:00:00Z",
        "draft":false,"user":{"login":"bob","avatar_url":null},
        "head":{"ref":"feature/b"},"base":{"ref":"main"},
        "created_at":"2026-12-18T09:00:00Z","updated_at":"2026-12-20T10:00:00Z",
        "html_url":"https://github.com/owner/repo/pull/42","labels":[]}"#,
    )])
    .await;
    let a = adapter(&base);
    let pr = a.get_pr(&repo(), 42).await.unwrap();
    assert_eq!(pr.number, 42);
    assert_eq!(pr.state, PrState::Merged);
    let r = rx.recv().await.unwrap();
    assert_eq!(r.path, "/repos/owner/repo/pulls/42");
}

#[tokio::test]
async fn merge_pr_sends_method_and_maps_405() {
    let (base, mut rx) = mock_server(vec![
        ok(r#"{"sha":"abc123","merged":true}"#),
        ("405 Method Not Allowed", r#"{"message":"not mergeable"}"#, vec![]),
    ])
    .await;
    let a = adapter(&base);

    a.merge_pr(&repo(), 42, MergeMethod::Squash, None).await.unwrap();
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "PUT");
    assert_eq!(r.path, "/repos/owner/repo/pulls/42/merge");
    assert!(r.body.contains("\"merge_method\":\"squash\""), "{}", r.body);

    let err = a.merge_pr(&repo(), 42, MergeMethod::Merge, None).await.unwrap_err();
    assert!(matches!(err, IntegrationsError::NotMergeable), "{err:?}");
    assert!(!err.to_string().contains("SECRETTOKEN"));
}

/// REST mixes merged pull requests into the closed ones, which can fill a
/// whole page, so these lists ask GraphQL.
#[tokio::test]
async fn closed_and_merged_prs_are_asked_for_by_state() {
    let answer = r#"{"data":{"repository":{"list":{"nodes":[null,
      {"number":43,"title":"Dropped","state":"CLOSED","body":"why","draft":true,"merged_at":null,
       "head_name":"feature/c","base_name":"main","user":null,"labels":{"nodes":[{"name":"wip","color":"ededed"}]},
       "created_at":"2026-12-18T09:00:00Z","updated_at":"2026-12-20T10:00:00Z","html_url":"https://github.com/owner/repo/pull/43"}]}}}}"#;
    let merged = r#"{"data":{"repository":{"list":{"nodes":[
      {"number":42,"title":"Bump","state":"MERGED","body":"","draft":false,"merged_at":"2026-12-20T10:00:00Z",
       "head_name":"renovate/x","base_name":"main","user":{"__typename":"Bot","login":"renovate","avatar_url":"https://a/x"},"labels":{"nodes":[]},
       "created_at":"2026-12-18T09:00:00Z","updated_at":"2026-12-20T10:00:00Z","html_url":"https://github.com/owner/repo/pull/42"}]}}}}"#;
    let (base, mut rx) = mock_server(vec![ok(answer), ok(merged)]).await;
    let a = GitHubAdapter::with_base_url(format!("{base}/api/v3"), TOKEN).unwrap();
    let closed = a.list_prs(&repo(), PrState::Closed, 50).await.unwrap();
    let pr = &closed[0];
    assert_eq!((closed.len(), pr.number, pr.state, pr.draft), (1, 43, PrState::Closed, true));
    assert_eq!(
        (pr.author.login.as_str(), pr.source_branch.as_str(), pr.target_branch.as_str()),
        ("ghost", "feature/c", "main")
    );
    assert_eq!((pr.body.as_str(), pr.labels[0].name.as_str()), ("why", "wip"));
    let request = rx.recv().await.unwrap();
    assert_eq!((request.method.as_str(), request.path.as_str()), ("POST", "/api/graphql"));
    assert!(
        request.body.contains("pullRequests(states: [CLOSED]") && request.body.contains(r#""first":50"#),
        "{}",
        request.body
    );
    let merged = a.list_prs(&repo(), PrState::Merged, 500).await.unwrap();
    assert_eq!((merged[0].state, merged[0].author.login.as_str()), (PrState::Merged, "renovate[bot]"));
    assert!(rx.recv().await.unwrap().body.contains(r#""first":100"#));
}

#[tokio::test]
async fn issues_are_asked_for_without_pull_requests() {
    let answer = r#"{"data":{"repository":{"list":{"nodes":[
      {"number":7,"title":"Real issue","state":"CLOSED","body":"It **breaks**","user":{"__typename":"User","login":"bob","avatar_url":null},
       "labels":{"nodes":[]},"assignees":{"nodes":[{"login":"bob","avatar_url":null}]},
       "created_at":"2026-12-19T09:00:00Z","updated_at":"2026-12-20T09:00:00Z","html_url":"https://github.com/owner/repo/issues/7"}]}}}}"#;
    let (base, mut rx) = mock_server(vec![ok(answer)]).await;
    let issues = adapter(&base).list_issues(&repo(), IssueState::Closed, 100).await.unwrap();
    assert_eq!((issues.len(), issues[0].number, issues[0].state), (1, 7, IssueState::Closed));
    assert_eq!((issues[0].body.as_str(), issues[0].assignees[0].login.as_str()), ("It **breaks**", "bob"));
    let request = rx.recv().await.unwrap();
    assert_eq!(request.path, "/graphql");
    assert!(request.body.contains("issues(states: [CLOSED]"), "{}", request.body);
}

#[tokio::test]
async fn failures_inside_a_successful_answer_are_failures() {
    let (base, _rx) = mock_server(vec![
        ok(r#"{"data":{"repository":null},"errors":[{"type":"NOT_FOUND","message":"Could not resolve"}]}"#),
        ok(r#"{"data":{"repository":null},"errors":[{"type":"FORBIDDEN","message":"SAML"}]}"#),
        ok(r#"{"errors":[{"message":"odd"}]}"#),
        ("401 Unauthorized", "{}", vec![]),
    ])
    .await;
    let a = adapter(&base);
    let mut errors = Vec::new();
    for _ in 0..4 {
        errors.push(a.list_issues(&repo(), IssueState::Open, 20).await.unwrap_err());
    }
    assert!(
        matches!(
            errors[..],
            [
                IntegrationsError::NotFound { .. },
                IntegrationsError::Auth { status: 403 },
                IntegrationsError::BadResponse(_),
                IntegrationsError::Auth { status: 401 }
            ]
        ),
        "{errors:?}"
    );
}

#[tokio::test]
async fn add_comment_posts_body_and_parses() {
    let (base, mut rx) = mock_server(vec![ok(
        r#"{"id":1001,"body":"lgtm","created_at":"2026-12-21T08:00:00Z","user":{"login":"carol","avatar_url":null}}"#,
    )])
    .await;
    let a = adapter(&base);
    let c = a.add_comment(&repo(), 7, "lgtm").await.unwrap();
    assert_eq!(c.id, "1001");
    assert_eq!(c.body, "lgtm");
    assert_eq!(c.author.login, "carol");
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "POST");
    assert_eq!(r.path, "/repos/owner/repo/issues/7/comments");
    assert!(r.body.contains("\"body\":\"lgtm\""), "{}", r.body);
}

#[tokio::test]
async fn list_comments_parses_history() {
    let (base, mut rx) = mock_server(vec![ok(
        r#"[
          {"id":1,"body":"first","created_at":"2026-12-19T09:00:00Z","user":{"login":"bob","avatar_url":null}},
          {"id":2,"body":"second","created_at":"2026-12-20T09:00:00Z","user":{"login":"alice","avatar_url":null}}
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
    assert_eq!(r.path, "/repos/owner/repo/issues/7/comments?per_page=100&page=1");
}

#[tokio::test]
async fn whoami_parses_user() {
    let (base, mut rx) =
        mock_server(vec![ok(r#"{"login":"octo","avatar_url":"https://avatars.example/o.png"}"#)]).await;
    let a = adapter(&base);
    let u = a.whoami().await.unwrap();
    assert_eq!(u.login, "octo");
    assert_eq!(u.avatar_url.as_deref(), Some("https://avatars.example/o.png"));
    assert_eq!(rx.recv().await.unwrap().path, "/user");
}

#[tokio::test]
async fn error_normalization() {
    // 401 → Auth; 403+ratelimit-header → RateLimited(+reset); 429 →
    // RateLimited; 404 → NotFound; 200-garbage → BadResponse; 418 → Http.
    let (base, mut rx) = mock_server(vec![
        ("401 Unauthorized", r#"{"message":"Bad credentials"}"#, vec![]),
        (
            "403 Forbidden",
            r#"{"message":"API rate limit exceeded"}"#,
            vec![("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", "1799999999")],
        ),
        ("429 Too Many Requests", "{}", vec![("x-ratelimit-reset", "1799999998")]),
        ("404 Not Found", r#"{"message":"Not Found"}"#, vec![]),
        ("200 OK", "this is not json", vec![]),
        ("418 I'm a teapot", r#"{"message":"short and stout"}"#, vec![]),
    ])
    .await;
    let a = adapter(&base);

    let e = a.get_pr(&repo(), 1).await.unwrap_err();
    assert!(matches!(e, IntegrationsError::Auth { status: 401 }), "{e:?}");
    assert!(!e.to_string().contains("SECRETTOKEN"));

    let e = a.get_pr(&repo(), 2).await.unwrap_err();
    match e {
        IntegrationsError::RateLimited { reset } => assert_eq!(reset.as_deref(), Some("1799999999")),
        other => panic!("{other:?}"),
    }

    let e = a.get_pr(&repo(), 3).await.unwrap_err();
    assert!(matches!(e, IntegrationsError::RateLimited { .. }), "{e:?}");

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
async fn bare_403_without_ratelimit_header_is_auth() {
    let (base, _rx) = mock_server(vec![(
        "403 Forbidden",
        r#"{"message":"Resource protected by organization SAML enforcement."}"#,
        vec![],
    )])
    .await;
    let a = adapter(&base);
    let e = a.whoami().await.unwrap_err();
    assert!(matches!(e, IntegrationsError::Auth { status: 403 }), "{e:?}");
}

#[test]
fn constructors_reject_empty_token_and_base_url() {
    assert!(matches!(GitHubAdapter::new(""), Err(IntegrationsError::Config(_))));
    assert!(matches!(GitHubAdapter::with_base_url("", TOKEN), Err(IntegrationsError::Config(_))));
    assert!(GitHubAdapter::new(TOKEN).is_ok());
}

#[tokio::test]
async fn adapter_is_usable_as_trait_object() {
    // The UI/CLI hold `Arc<dyn HostingAdapter>` — prove Send+Sync boxing.
    let (base, mut rx) = mock_server(vec![ok(r#"{"login":"octo","avatar_url":null}"#)]).await;
    let boxed: Box<dyn HostingAdapter> = Box::new(adapter(&base));
    assert_eq!(boxed.provider_id(), "github");
    let u = boxed.whoami().await.unwrap();
    assert_eq!(u.login, "octo");
    rx.recv().await.unwrap();
}

/// Part 5n: a configured self-hosted server root feeds the
/// adapter through `api_base` — the derived `/api/v3` prefix must reach
/// the wire. The mock's own address doubles as the "server root".
#[tokio::test]
async fn derived_api_base_reaches_the_request_path() {
    let (root, mut rx) = mock_server(vec![ok(PR_LIST)]).await;
    // root is `http://127.0.0.1:PORT`; derive the GHES API base from it.
    let api = gud_integrations::api_base(Provider::GitHub, &root).unwrap();
    assert_eq!(api, format!("{root}/api/v3"));
    let a = adapter(&api);
    let prs = a.list_prs(&repo(), PrState::Open, 50).await.unwrap();
    assert_eq!(prs.len(), 3);
    let r = rx.recv().await.unwrap();
    assert!(
        r.path.starts_with("/api/v3/repos/owner/repo/pulls?"),
        "derived base must prefix the path, got {}",
        r.path
    );
}

// ---- PR reviews (part 6e) ----

/// Four reviews: approved, changes-requested, a commented one with null
/// body/submitted_at + ghost user, and an unknown wire state.
const REVIEW_LIST: &str = r#"[
  {"id":101,"user":{"login":"alice","avatar_url":null},
   "state":"APPROVED","body":"lgtm","submitted_at":"2026-12-20T10:00:00Z"},
  {"id":102,"user":{"login":"bob","avatar_url":null},
   "state":"CHANGES_REQUESTED","body":"fix the parser","submitted_at":"2026-12-20T11:00:00Z"},
  {"id":103,"user":null,"state":"COMMENTED","body":null,"submitted_at":null},
  {"id":104,"user":{"login":"carol","avatar_url":null},
   "state":"SOMETHING_NEW","body":"future state","submitted_at":"2026-12-21T09:00:00Z"}
]"#;

#[tokio::test]
async fn list_reviews_maps_states_and_request_shape() {
    let (base, mut rx) = mock_server(vec![ok(REVIEW_LIST)]).await;
    let a = adapter(&base);
    let reviews = a.list_reviews(&repo(), 42).await.unwrap();
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "GET");
    assert_eq!(r.path, "/repos/owner/repo/pulls/42/reviews?per_page=100&page=1");
    assert_eq!(header(&r, "authorization"), format!("Bearer {TOKEN}"));
    assert_eq!(reviews.len(), 4);
    assert_eq!(reviews[0].id, 101);
    assert_eq!(reviews[0].state, ReviewState::Approved);
    assert_eq!(reviews[0].author.login, "alice");
    assert_eq!(reviews[0].body, "lgtm");
    assert_eq!(reviews[0].submitted_at, "2026-12-20T10:00:00Z");
    assert_eq!(reviews[1].state, ReviewState::ChangesRequested);
    // Null body/submitted_at + ghost author (user null).
    assert_eq!(reviews[2].state, ReviewState::Commented);
    assert_eq!(reviews[2].body, "");
    assert_eq!(reviews[2].submitted_at, "");
    assert_eq!(reviews[2].author.login, "ghost");
    // Unknown wire state reads as a plain comment (defensive mapping).
    assert_eq!(reviews[3].state, ReviewState::Commented);
}

#[tokio::test]
async fn submit_review_sends_event_and_body() {
    let (base, mut rx) = mock_server(vec![
        ok(r#"{"id":201,"user":{"login":"octo","avatar_url":null},
        "state":"APPROVED","body":"","submitted_at":"2026-12-22T09:00:00Z"}"#),
        ok(r#"{"id":202,"user":{"login":"octo","avatar_url":null},
        "state":"CHANGES_REQUESTED","body":"needs tests","submitted_at":"2026-12-22T09:05:00Z"}"#),
    ])
    .await;
    let a = adapter(&base);

    a.submit_review(&repo(), 42, ReviewState::Approved, "", None).await.unwrap();
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "POST");
    assert_eq!(r.path, "/repos/owner/repo/pulls/42/reviews");
    assert!(r.body.contains("\"event\":\"APPROVE\""), "{}", r.body);

    a.submit_review(&repo(), 42, ReviewState::ChangesRequested, "needs tests", None).await.unwrap();
    let r2 = rx.recv().await.unwrap();
    assert!(r2.body.contains("\"event\":\"REQUEST_CHANGES\""), "{}", r2.body);
    assert!(r2.body.contains("\"body\":\"needs tests\""), "{}", r2.body);
}

#[tokio::test]
async fn submit_review_maps_provider_refusal_without_leaking_token() {
    // GitHub refuses self-approval with 422 + an explanation; the
    // snippet must survive, the token must not.
    let (base, mut rx) = mock_server(vec![(
        "422 Unprocessable Entity",
        r#"{"message":"Can not approve your own pull request"}"#,
        vec![],
    )])
    .await;
    let a = adapter(&base);
    let err = a.submit_review(&repo(), 42, ReviewState::Approved, "", None).await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Http { status: 422, .. }), "{err:?}");
    assert!(err.to_string().contains("own pull request"), "{err}");
    assert!(!err.to_string().contains("SECRETTOKEN"), "token leaked: {err}");
    rx.recv().await.unwrap();
}

// ---- PR stacks (part 6f) ----

/// Anchor #42: head `octo:feature/two` → base `feature/one`.
const STACK_ANCHOR: &str = r#"{"number":42,"title":"Middle","state":"open",
  "user":{"login":"octo","avatar_url":null},
  "head":{"ref":"feature/two","user":{"login":"octo","avatar_url":null}},
  "base":{"ref":"feature/one"},
  "created_at":"2026-12-20T09:00:00Z","updated_at":"2026-12-21T09:00:00Z",
  "html_url":"https://github.com/owner/repo/pull/42"}"#;

/// Parent search: two PRs share the head branch (re-use, not a chain) —
/// the most recently updated one (first in the response) must win.
const STACK_PARENTS: &str = r#"[
  {"number":40,"title":"Bottom (merged)","state":"closed","merged_at":"2026-12-21T08:00:00Z",
   "user":{"login":"octo","avatar_url":null},
   "head":{"ref":"feature/one"},"base":{"ref":"main"},
   "created_at":"2026-12-19T09:00:00Z","updated_at":"2026-12-21T08:30:00Z",
   "html_url":"https://github.com/owner/repo/pull/40"},
  {"number":39,"title":"Older re-use","state":"closed",
   "user":{"login":"octo","avatar_url":null},
   "head":{"ref":"feature/one"},"base":{"ref":"main"},
   "created_at":"2026-12-10T09:00:00Z","updated_at":"2026-12-11T09:00:00Z",
   "html_url":"https://github.com/owner/repo/pull/39"}
]"#;

const STACK_CHILDREN: &str = r#"[
  {"number":43,"title":"Top","state":"open",
   "user":{"login":"octo","avatar_url":null},
   "head":{"ref":"feature/three"},"base":{"ref":"feature/two"},
   "created_at":"2026-12-21T10:00:00Z","updated_at":"2026-12-21T10:00:00Z",
   "html_url":"https://github.com/owner/repo/pull/43"}
]"#;

#[tokio::test]
async fn pr_stack_derives_parent_and_children() {
    let (base, mut rx) = mock_server(vec![ok(STACK_ANCHOR), ok(STACK_PARENTS), ok(STACK_CHILDREN)]).await;
    let a = adapter(&base);
    let stack = a.pr_stack(&repo(), 42).await.unwrap();

    // Three GETs: anchor, parent search (head filter), children search.
    let r1 = rx.recv().await.unwrap();
    let r2 = rx.recv().await.unwrap();
    let r3 = rx.recv().await.unwrap();
    assert_eq!((r1.method.as_str(), r1.path.as_str()), ("GET", "/repos/owner/repo/pulls/42"));
    assert_eq!(
        r2.path,
        "/repos/owner/repo/pulls?state=all&head=octo%3Afeature%2Fone&sort=updated&direction=desc&per_page=100"
    );
    assert_eq!(
        r3.path,
        "/repos/owner/repo/pulls?state=all&base=feature%2Ftwo&sort=created&direction=asc&per_page=100"
    );
    assert_eq!(header(&r1, "authorization"), format!("Bearer {TOKEN}"));

    // Anchor mapped; parent = first hit (merged state via closed+merged_at),
    // the older re-use (#39) ignored; child mapped.
    assert_eq!(stack.anchor.number, 42);
    let parent = stack.parent.as_ref().expect("parent");
    assert_eq!(parent.number, 40);
    assert_eq!(parent.state, PrState::Merged);
    assert_eq!(stack.children.len(), 1);
    assert_eq!(stack.children[0].number, 43);
}

#[tokio::test]
async fn pr_stack_without_neighbours() {
    // Base is the long-lived branch: no parent, nothing stacked on top.
    let anchor = r#"{"number":7,"title":"Solo","state":"open",
      "user":{"login":"octo","avatar_url":null},
      "head":{"ref":"feature/solo","user":{"login":"octo","avatar_url":null}},
      "base":{"ref":"main"},
      "created_at":"2026-12-20T09:00:00Z","updated_at":"2026-12-21T09:00:00Z",
      "html_url":"https://github.com/owner/repo/pull/7"}"#;
    let (base, mut rx) = mock_server(vec![ok(anchor), ok("[]"), ok("[]")]).await;
    let a = adapter(&base);
    let stack = a.pr_stack(&repo(), 7).await.unwrap();
    assert_eq!(stack.anchor.number, 7);
    assert!(stack.parent.is_none());
    assert!(stack.children.is_empty());
    for _ in 0..3 {
        rx.recv().await.unwrap();
    }
}

/// Live smoke against the real api.github.com (needs network, NOT a
/// valid token - a bad one proves the whole stack: TLS, headers, error
/// normalization). Run explicitly:
/// `cargo test -p gud-integrations -- --ignored`.
#[tokio::test]
#[ignore = "live network call to api.github.com"]
async fn live_github_rejects_bad_token() {
    let a = GitHubAdapter::new(TOKEN).unwrap();
    let err = a.whoami().await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Auth { status: 401 }), "{err:?}");
    assert!(!err.to_string().contains("SECRETTOKEN"), "token leaked: {err}");
}

#[tokio::test]
async fn account_repos_follow_pages_until_a_short_one() {
    let page: Vec<String> = (0..100)
        .map(|n| format!(r#"{{"full_name":"o/r{n}","clone_url":"https://github.com/o/r{n}.git","private":true,"description":null}}"#))
        .collect();
    let first: &'static str = Box::leak(format!("[{}]", page.join(",")).into_boxed_str());
    let second = r#"[{"full_name":"o/last","clone_url":"https://github.com/o/last.git","private":false,"description":"d"}]"#;
    let (base, mut rx) = mock_server(vec![("200 OK", first, vec![]), ("200 OK", second, vec![])]).await;
    let repos = GitHubAdapter::with_base_url(base, TOKEN).unwrap().list_account_repos(300).await.unwrap();
    assert_eq!(repos.len(), 101);
    assert_eq!(repos[100].full_name, "o/last");
    assert!(!repos[100].private);
    assert!(rx.recv().await.unwrap().path.starts_with("/user/repos?sort=pushed&per_page=100&page=1"));
    assert!(rx.recv().await.unwrap().path.ends_with("&page=2"));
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

const CREATED: &str = r#"{"number":7,"title":"Fix a","state":"open","draft":true,"user":null,"head":{"ref":"fix/a"},"base":{"ref":"main"},"created_at":"","updated_at":"","html_url":"https://github.com/owner/repo/pull/7"}"#;

#[tokio::test]
async fn create_pr() {
    let (base, mut rx) = mock_server(vec![("201 Created", CREATED, vec![])]).await;
    let a = adapter(&base);
    let pr = a.create_pr(&repo(), &new_pull(repo())).await.unwrap();
    assert_eq!((pr.number, pr.source_branch.as_str(), pr.target_branch.as_str()), (7, "fix/a", "main"));
    let r = rx.recv().await.unwrap();
    assert_eq!((r.method.as_str(), r.path.as_str()), ("POST", "/repos/owner/repo/pulls"));
    let sent: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(
        sent,
        serde_json::json!({"title":"Fix a","body":"Because","head":"fix/a","base":"main","draft":true})
    );
}

#[tokio::test]
async fn create_pr_from_a_fork() {
    let (base, mut rx) =
        mock_server(vec![("201 Created", CREATED, vec![]), ("201 Created", CREATED, vec![])]).await;
    let a = adapter(&base);
    a.create_pr(&repo(), &new_pull(RepoRef::new("me", "fork"))).await.unwrap();
    a.create_pr(&repo(), &new_pull(RepoRef::new("owner", "fork"))).await.unwrap();
    let head = |r: Recorded| {
        let v: serde_json::Value = serde_json::from_str(&r.body).unwrap();
        (v["head"].clone(), v["head_repo"].clone())
    };
    assert_eq!(head(rx.recv().await.unwrap()), ("me:fix/a".into(), serde_json::Value::Null));
    assert_eq!(head(rx.recv().await.unwrap()), ("owner:fix/a".into(), "fork".into()));
}

#[tokio::test]
async fn create_pr_refused() {
    let (base, mut rx) = mock_server(vec![("422 Unprocessable Entity", r#"{"message":"Validation Failed","errors":[{"message":"A pull request already exists for owner:fix/a."}]}"#, vec![])]).await;
    let a = adapter(&base);
    let err = a.create_pr(&repo(), &new_pull(repo())).await.unwrap_err();
    assert!(err.to_string().ends_with(": A pull request already exists for owner:fix/a."), "{err}");
    assert!(rx.recv().await.is_some());
}

#[tokio::test]
async fn repo_info_and_branches() {
    let (base, mut rx) = mock_server(vec![
        ok(r#"{"default_branch":"main","parent":{"full_name":"up/repo"}}"#),
        ok(r#"[{"name":"main"},{"name":"fix/a"}]"#),
    ])
    .await;
    let a = adapter(&base);
    let info = a.repo_info(&repo()).await.unwrap();
    assert_eq!(info.default_branch.as_deref(), Some("main"));
    assert_eq!(info.parent, Some(RepoRef::new("up", "repo")));
    assert_eq!(a.list_branches(&repo()).await.unwrap(), ["main", "fix/a"]);
    assert_eq!(rx.recv().await.unwrap().path, "/repos/owner/repo");
    assert_eq!(rx.recv().await.unwrap().path, "/repos/owner/repo/branches?per_page=100&page=1");
}

#[tokio::test]
async fn only_the_commits_that_were_seen_are_merged_and_reviewed() {
    let (base, mut rx) = mock_server(vec![
        ok(r#"{"number":42,"title":"T","state":"open","user":null,"head":{"ref":"x","sha":"abc"},"base":{"ref":"main"},"created_at":"","updated_at":"","html_url":""}"#),
        ("409 Conflict", r#"{"message":"Head branch was modified"}"#, vec![]),
        ok(r#"{"id":1,"user":null,"state":"APPROVED"}"#),
        ("409 Conflict", "{}", vec![]),
    ])
    .await;
    let a = adapter(&base);
    let seen = a.get_pr(&repo(), 42).await.unwrap().head_commit;
    assert_eq!(seen.as_deref(), Some("abc"));
    rx.recv().await.unwrap();
    let error = a.merge_pr(&repo(), 42, MergeMethod::Merge, seen.as_deref()).await.unwrap_err();
    assert!(matches!(error, IntegrationsError::NewCommits), "{error:?}");
    assert!(rx.recv().await.unwrap().body.contains(r#""sha":"abc""#));
    a.submit_review(&repo(), 42, ReviewState::Approved, "", seen.as_deref()).await.unwrap();
    assert!(rx.recv().await.unwrap().body.contains(r#""commit_id":"abc""#));
    // Nobody said which ones.
    let error = a.merge_pr(&repo(), 42, MergeMethod::Merge, None).await.unwrap_err();
    assert!(!matches!(error, IntegrationsError::NewCommits), "{error:?}");
    assert!(!rx.recv().await.unwrap().body.contains("sha"));
}

/// So many comments, and the header that tells the last page.
fn comments(ids: std::ops::RangeInclusive<u32>, last: &str) -> Canned {
    let one = |id| format!(r#"{{"id":{id},"body":"","created_at":"","user":null}}"#);
    let page = format!("[{}]", ids.map(one).collect::<Vec<_>>().join(","));
    // Elsewhere on purpose: only the number counts.
    let link = format!(
        r#"<https://evil.invalid/?per_page=100&page=2>; rel="next", <https://evil.invalid/?per_page=100&page={last}>; rel="last""#
    );
    ("200 OK", page.leak(), vec![("Link", link.leak())])
}

/// The last page: only the way back.
fn last_comments(ids: std::ops::RangeInclusive<u32>) -> Canned {
    let (status, page, _) = comments(ids, "1");
    (status, page, vec![("Link", r#"<https://evil.invalid/?per_page=100&page=1>; rel="first""#)])
}

#[tokio::test]
async fn all_pages_of_a_discussion_are_read() {
    let (base, mut rx) = mock_server(vec![comments(1..=100, "2"), last_comments(101..=130)]).await;
    let all = adapter(&base).list_comments(&repo(), 7).await.unwrap();
    assert_eq!((all.comments.len(), all.has_more), (130, false));
    assert_eq!(all.comments.last().unwrap().id, "130");
    rx.recv().await.unwrap();
    assert_eq!(rx.recv().await.unwrap().path, "/repos/owner/repo/issues/7/comments?per_page=100&page=2");
}

#[tokio::test]
async fn of_a_very_long_discussion_the_end_is_read() {
    let mut pages = vec![comments(1..=100, "9")];
    pages.extend((3..8).map(|page| comments(page * 100 + 1..=page * 100 + 100, "9")));
    pages.push(last_comments(801..=820));
    let (base, mut rx) = mock_server(pages).await;
    let end = adapter(&base).list_comments(&repo(), 7).await.unwrap();
    assert_eq!((end.comments.len(), end.has_more), (500, true));
    let ids = [&end.comments[0], &end.comments[499]].map(|comment| comment.id.as_str());
    assert_eq!(ids, ["321", "820"]);
    let mut asked = Vec::new();
    for _ in 0..7 {
        asked.push(rx.recv().await.unwrap().path.rsplit_once('=').unwrap().1.to_owned());
    }
    assert_eq!(asked, ["1", "4", "5", "6", "7", "8", "9"]);
}

/// The end is where the pages end, whatever was said about it.
#[tokio::test]
async fn the_end_of_a_discussion_is_found_without_a_good_last_page() {
    let only_next = |ids| -> Canned {
        let (status, page, _) = comments(ids, "1");
        (status, page, vec![("Link", r#"<https://api.github.com/x?page=2>; rel="next""#)])
    };
    let no_header = |ids| -> Canned {
        let (status, page, _) = comments(ids, "1");
        (status, page, vec![])
    };
    for (name, pages, first, last) in [
        (
            "no last page",
            vec![only_next(1..=100), only_next(101..=200), last_comments(201..=230)],
            "1",
            "230",
        ),
        ("not a number", vec![comments(1..=100, "many"), last_comments(101..=130)], "1", "130"),
        ("too small", vec![comments(1..=100, "1"), last_comments(101..=130)], "1", "130"),
        (
            "too large",
            vec![comments(1..=100, "50"), ok("[]"), comments(101..=200, "50"), last_comments(201..=230)],
            "1",
            "230",
        ),
        ("no header", vec![no_header(1..=100), no_header(101..=130)], "1", "130"),
        ("some twice", vec![only_next(1..=100), last_comments(100..=130)], "1", "130"),
    ] {
        let (base, _rx) = mock_server(pages).await;
        let all = adapter(&base).list_comments(&repo(), 7).await.expect(name);
        let count = last.parse::<usize>().unwrap();
        assert_eq!((all.comments.len(), all.has_more), (count, false), "{name}");
        let ends = [&all.comments[0], all.comments.last().unwrap()].map(|comment| comment.id.as_str());
        assert_eq!(ends, [first, last], "{name}");
    }
}

/// The old ones must not pass for the newest.
#[tokio::test]
async fn a_discussion_without_an_end_is_an_error() {
    let pages = (0..60).map(|page| comments(page * 100 + 1..=page * 100 + 100, "many")).collect();
    let (base, mut rx) = mock_server(pages).await;
    let requests = tokio::spawn(async move {
        let mut count = 0;
        while rx.recv().await.is_some() {
            count += 1;
            if count == 50 {
                break;
            }
        }
        count
    });
    let error = adapter(&base).list_comments(&repo(), 7).await.unwrap_err();
    assert!(matches!(error, IntegrationsError::BadResponse(_)), "{error:?}");
    assert_eq!(requests.await.unwrap(), 50);
}

/// Nobody could tell a part from the whole.
#[tokio::test]
async fn a_page_that_fails_is_an_error() {
    let failed = ("500 Internal Server Error", "{}", vec![]);
    let (base, _rx) = mock_server(vec![comments(1..=100, "2"), failed]).await;
    let error = adapter(&base).list_comments(&repo(), 7).await.unwrap_err();
    assert!(matches!(error, IntegrationsError::Http { status: 500, .. }), "{error:?}");
}
