//! Mock-server tests for the Azure DevOps adapter.
//!
//! Pattern: `bitbucket_mock.rs` (raw TcpListener + scripted canned-
//! response queue + request capture). Fully hermetic — no dev.azure.com
//! calls. The auth-header assertion decodes the captured Basic header
//! and checks the EMPTY-username contract (`:<PAT>`).

use std::sync::Arc;

use base64::Engine;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use gud_integrations::{
    AzureDevOpsAdapter, HostingAdapter, IntegrationsError, IssueState, MergeMethod, NewPullRequest, PrState,
    RepoRef,
};

/// A distinctively-recognizable PAT: must never appear in any error or
/// recorded response body.
const TOKEN: &str = "azp_SECRETTOKEN_do_not_leak";

#[derive(Debug)]
struct Recorded {
    method: String,
    /// Path + query, e.g. `/myorg/myproject/_apis/git/repositories/myrepo/pullrequests?…`.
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

fn adapter(base: &str) -> AzureDevOpsAdapter {
    AzureDevOpsAdapter::with_base_url(base, TOKEN).unwrap()
}

fn in_organization(base: &str) -> AzureDevOpsAdapter {
    adapter(base).for_organization("https://dev.azure.com/myorg").unwrap()
}

fn repo() -> RepoRef {
    // owner folds org + project.
    RepoRef::new("myorg/myproject", "myrepo")
}

/// The Basic header must decode to the empty-username contract
/// (`:<PAT>` — unlike Bitbucket's `x-token-auth`).
fn assert_basic_auth(rec: &Recorded) {
    let value = header(rec, "authorization");
    assert!(value.starts_with("Basic "), "{}", value);
    let decoded =
        base64::engine::general_purpose::STANDARD.decode(value.trim_start_matches("Basic ")).unwrap();
    assert_eq!(String::from_utf8(decoded).unwrap(), format!(":{TOKEN}"));
}

/// List envelope with four PRs: active (full fields + label), completed
/// (author with id-only → id fallback, closedDate → updated_at),
/// abandoned (null author → "unknown", draft), and notSet (defensive →
/// Open). Branch refs carry the `refs/heads/` prefix.
const PR_PAGE: &str = r#"{"count":4,"value":[
  {"pullRequestId":41,"title":"Open one","status":"active",
   "createdBy":{"displayName":"Alice","uniqueName":"alice@x.com","id":"aaa","imageUrl":"https://example.com/a.png"},
   "sourceRefName":"refs/heads/feature/a","targetRefName":"refs/heads/main",
   "isDraft":false,"labels":[{"name":"bug","id":"l1","url":"https://example.com/l1"}],
   "lastMergeSourceCommit":{"commitId":"sha-a"},
   "creationDate":"2026-12-19T09:00:00Z","closedDate":null},
  {"pullRequestId":42,"title":"Merged one","status":"completed",
   "createdBy":{"id":"bbb"},
   "sourceRefName":"refs/heads/feature/b","targetRefName":"refs/heads/main",
   "isDraft":false,"labels":[],
   "creationDate":"2026-12-18T09:00:00Z","closedDate":"2026-12-20T10:00:00Z"},
  {"pullRequestId":43,"title":"Abandoned one","status":"abandoned",
   "createdBy":null,
   "sourceRefName":"refs/heads/feature/c","targetRefName":"refs/heads/main",
   "isDraft":true,"labels":[],
   "creationDate":"2026-12-17T09:00:00Z","closedDate":"2026-12-19T10:00:00Z"},
  {"pullRequestId":44,"title":"NotSet one","status":"notSet",
   "createdBy":{"displayName":"Carol"},
   "sourceRefName":"refs/heads/feature/d","targetRefName":"refs/heads/main",
   "isDraft":false,"labels":[],
   "creationDate":"2026-12-16T09:00:00Z","closedDate":null}
]}"#;

/// An active PR with a source commit, for merge_pr's GET-before-PATCH.
const ACTIVE_PR: &str =
    r#"{"pullRequestId":42,"title":"T","status":"active","lastMergeSourceCommit":{"commitId":"deadbeef"}}"#;

#[tokio::test]
async fn whoami_parses_connection_data_and_sends_basic_auth() {
    let (base, mut rx) = mock_server(vec![ok(
        r#"{"user":{"displayName":"Azure User","imageUrl":"https://example.com/avatar.png"},
        "authenticatedUser":{"name":"azure.user"}}"#,
    )])
    .await;
    let a = in_organization(&base);
    let u = a.whoami().await.unwrap();
    assert_eq!(u.login, "Azure User");
    assert_eq!(u.avatar_url.as_deref(), Some("https://example.com/avatar.png"));
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "GET");
    // Tokens are made for one organization and refused everywhere else.
    assert_eq!(r.path, "/myorg/_apis/connectionData");
    assert_basic_auth(&r);
    assert_eq!(header(&r, "user-agent"), "GitGud");
}

#[tokio::test]
async fn whoami_degrades_to_id_when_no_display_name() {
    let (base, mut rx) =
        mock_server(vec![ok(r#"{"authenticatedUser":{"id":"guid-123","providerDisplayName":""}}"#)]).await;
    let a = in_organization(&base);
    let u = a.whoami().await.unwrap();
    // providerDisplayName empty → skipped; authenticatedUser.id used.
    assert_eq!(u.login, "guid-123");
    assert_eq!(u.avatar_url, None);
    rx.recv().await.unwrap();
}

#[tokio::test]
async fn list_prs_query_state_mapping_and_field_mapping() {
    let (base, mut rx) = mock_server(vec![ok(PR_PAGE), ok(r#"{"value":[]}"#), ok(r#"{"value":[]}"#)]).await;
    let a = adapter(&base);

    let prs = a.list_prs(&repo(), PrState::Open, 50).await.unwrap();
    let r1 = rx.recv().await.unwrap();
    assert_eq!(r1.method, "GET");
    assert!(
        r1.path.starts_with("/myorg/myproject/_apis/git/repositories/myrepo/pullrequests?"),
        "{}",
        r1.path
    );
    assert!(r1.path.contains("searchCriteria.status=active"), "{}", r1.path);
    assert!(r1.path.contains("$top=50"), "{}", r1.path);
    assert!(r1.path.contains("api-version=7.1"), "{}", r1.path);
    assert_basic_auth(&r1);
    assert_eq!(prs.len(), 4);
    // active: display_name author + avatar + refs/heads stripped + label
    // name (no colour) + built web url + updated_at falls back to
    // creationDate (closedDate null).
    assert_eq!(prs[0].number, 41);
    assert_eq!(prs[0].state, PrState::Open);
    assert_eq!(prs[0].author.login, "Alice");
    assert_eq!(prs[0].author.avatar_url.as_deref(), Some("https://example.com/a.png"));
    assert_eq!(prs[0].source_branch, "feature/a");
    assert_eq!(prs[0].target_branch, "main");
    assert_eq!(prs[0].labels.len(), 1);
    assert_eq!(prs[0].labels[0].name, "bug");
    assert_eq!(prs[0].labels[0].color, "");
    assert!(prs[0].url.ends_with("/myorg/myproject/_git/myrepo/pullrequest/41"), "{}", prs[0].url);
    assert_eq!(prs[0].created_at, "2026-12-19T09:00:00Z");
    assert_eq!(prs[0].updated_at, "2026-12-19T09:00:00Z");
    // completed: author with id-only falls back to the id; closedDate →
    // updated_at.
    assert_eq!(prs[1].state, PrState::Merged);
    assert_eq!(prs[1].author.login, "bbb");
    assert_eq!(prs[1].updated_at, "2026-12-20T10:00:00Z");
    // abandoned reads as Closed; null author → "unknown"; draft passthrough.
    assert_eq!(prs[2].state, PrState::Closed);
    assert!(prs[2].draft);
    assert_eq!(prs[2].author.login, "unknown");
    // notSet is defensive-Open.
    assert_eq!(prs[3].state, PrState::Open);

    // The filter values are the API's searchCriteria.status wire states.
    let _ = a.list_prs(&repo(), PrState::Merged, 50).await.unwrap();
    let r2 = rx.recv().await.unwrap();
    assert!(r2.path.contains("searchCriteria.status=completed"), "{}", r2.path);
    let _ = a.list_prs(&repo(), PrState::Closed, 50).await.unwrap();
    let r3 = rx.recv().await.unwrap();
    assert!(r3.path.contains("searchCriteria.status=abandoned"), "{}", r3.path);
}

#[tokio::test]
async fn list_prs_caps_top_at_100() {
    let (base, mut rx) = mock_server(vec![ok(r#"{"value":[]}"#)]).await;
    let a = adapter(&base);
    let _ = a.list_prs(&repo(), PrState::Open, 500).await.unwrap();
    let r = rx.recv().await.unwrap();
    assert!(r.path.contains("$top=100"), "{}", r.path);
}

#[tokio::test]
async fn list_prs_encodes_project_and_repo_spaces() {
    let (base, mut rx) = mock_server(vec![ok(r#"{"value":[]}"#)]).await;
    let a = adapter(&base);
    let spaced = RepoRef::new("myorg/my project", "my repo");
    let _ = a.list_prs(&spaced, PrState::Open, 50).await.unwrap();
    let r = rx.recv().await.unwrap();
    assert!(
        r.path.starts_with("/myorg/my%20project/_apis/git/repositories/my%20repo/pullrequests?"),
        "{}",
        r.path
    );
}

#[tokio::test]
async fn bad_owner_is_config_error() {
    // owner without "org/project" → Config error before any request.
    let a = AzureDevOpsAdapter::new(TOKEN).unwrap();
    let err = a.list_prs(&RepoRef::new("noSlash", "repo"), PrState::Open, 50).await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
}

#[tokio::test]
async fn get_pr_parses_single_object() {
    let (base, mut rx) =
        mock_server(vec![ok(r#"{"pullRequestId":42,"title":"Merged one","status":"completed",
        "createdBy":{"displayName":"Bob","id":"bbb"},
        "sourceRefName":"refs/heads/feature/b","targetRefName":"refs/heads/main",
        "isDraft":false,"labels":[{"name":"enhancement"}],
        "creationDate":"2026-12-18T09:00:00Z","closedDate":"2026-12-20T10:00:00Z"}"#)])
        .await;
    let a = adapter(&base);
    let pr = a.get_pr(&repo(), 42).await.unwrap();
    assert_eq!(pr.number, 42);
    assert_eq!(pr.title, "Merged one");
    assert_eq!(pr.state, PrState::Merged);
    assert_eq!(pr.source_branch, "feature/b");
    assert_eq!(pr.target_branch, "main");
    assert_eq!(pr.updated_at, "2026-12-20T10:00:00Z");
    assert_eq!(pr.labels.len(), 1);
    assert_eq!(pr.labels[0].name, "enhancement");
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "GET");
    assert!(
        r.path.starts_with("/myorg/myproject/_apis/git/repositories/myrepo/pullrequests/42?"),
        "{}",
        r.path
    );
    assert!(r.path.contains("api-version=7.1"), "{}", r.path);
}

#[tokio::test]
async fn merge_pr_gets_then_patches_with_strategy() {
    // GET the PR (read lastMergeSourceCommit), then PATCH to complete.
    let (base, mut rx) =
        mock_server(vec![ok(ACTIVE_PR), ok(r#"{"pullRequestId":42,"status":"completed"}"#)]).await;
    let a = adapter(&base);

    a.merge_pr(&repo(), 42, MergeMethod::Merge, None).await.unwrap();
    let r1 = rx.recv().await.unwrap();
    assert_eq!(r1.method, "GET");
    assert!(
        r1.path.starts_with("/myorg/myproject/_apis/git/repositories/myrepo/pullrequests/42?"),
        "{}",
        r1.path
    );
    assert_basic_auth(&r1);

    let r2 = rx.recv().await.unwrap();
    assert_eq!(r2.method, "PATCH");
    assert!(
        r2.path.starts_with("/myorg/myproject/_apis/git/repositories/myrepo/pullrequests/42?"),
        "{}",
        r2.path
    );
    assert!(r2.path.contains("api-version=7.1"), "{}", r2.path);
    assert!(r2.body.contains("\"status\":\"completed\""), "{}", r2.body);
    assert!(r2.body.contains("\"commitId\":\"deadbeef\""), "{}", r2.body);
    // Merge → noFastForward (the two-parent merge commit).
    assert!(r2.body.contains("\"mergeStrategy\":\"noFastForward\""), "{}", r2.body);
    assert!(r2.body.contains("\"deleteSourceBranch\":false"), "{}", r2.body);
    assert_basic_auth(&r2);
}

#[tokio::test]
async fn merge_pr_strategy_wire_values() {
    // Squash → squash, Rebase → rebase (the `sqaush` typo is
    // gone; Rebase maps to rebase + fast-forward).
    for (method, wire) in [(MergeMethod::Squash, "squash"), (MergeMethod::Rebase, "rebase")] {
        let (base, mut rx) = mock_server(vec![ok(ACTIVE_PR), ok(r#"{"status":"completed"}"#)]).await;
        let a = adapter(&base);
        a.merge_pr(&repo(), 42, method, None).await.unwrap();
        let _get = rx.recv().await.unwrap();
        let patch = rx.recv().await.unwrap();
        assert!(patch.body.contains(&format!("\"mergeStrategy\":\"{wire}\"")), "{}", patch.body);
    }
}

#[tokio::test]
async fn merge_pr_precheck_non_active_is_not_mergeable() {
    // A completed/abandoned PR cannot be completed → NotMergeable after
    // the GET (no PATCH is sent).
    let (base, mut rx) = mock_server(vec![ok(
        r#"{"pullRequestId":42,"title":"T","status":"completed","lastMergeSourceCommit":{"commitId":"x"}}"#,
    )])
    .await;
    let a = adapter(&base);
    let err = a.merge_pr(&repo(), 42, MergeMethod::Merge, None).await.unwrap_err();
    assert!(matches!(err, IntegrationsError::NotMergeable), "{err:?}");
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "GET");
}

#[tokio::test]
async fn merge_pr_409_is_not_mergeable_and_400_is_http() {
    // 409 (conflict / cannot complete) → NotMergeable (GitHub 405 /
    // Bitbucket 409 parity).
    let (base, _rx) = mock_server(vec![ok(ACTIVE_PR), ("409 Conflict", "{}", vec![])]).await;
    let a = adapter(&base);
    let err = a.merge_pr(&repo(), 42, MergeMethod::Merge, None).await.unwrap_err();
    assert!(matches!(err, IntegrationsError::NotMergeable), "{err:?}");
    assert!(!err.to_string().contains("SECRETTOKEN"));

    // 400 (repo policy / bad strategy) → Http with the snippet.
    let (base, _rx) = mock_server(vec![
        ok(ACTIVE_PR),
        ("400 Bad Request", r#"{"message":"strategy not allowed"}"#, vec![]),
    ])
    .await;
    let a = adapter(&base);
    let err = a.merge_pr(&repo(), 42, MergeMethod::Rebase, None).await.unwrap_err();
    match err {
        IntegrationsError::Http { status, body } => {
            assert_eq!(status, 400);
            assert!(body.contains("strategy not allowed"), "{body}");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn add_comment_posts_thread_and_parses() {
    let (base, mut rx) = mock_server(vec![ok(
        r#"{"id":99,"comments":[{"id":1001,"content":"lgtm","publishedDate":"2026-12-21T08:00:00Z",
        "author":{"displayName":"Carol","id":"ccc"},"commentType":1}]}"#,
    )])
    .await;
    let a = adapter(&base);
    let c = a.add_comment(&repo(), 7, "lgtm").await.unwrap();
    assert_eq!(c.id, "99/1001");
    assert_eq!(c.body, "lgtm");
    assert_eq!(c.author.login, "Carol");
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "POST");
    assert!(
        r.path.starts_with("/myorg/myproject/_apis/git/repositories/myrepo/pullrequests/7/threads?"),
        "{}",
        r.path
    );
    assert!(r.body.contains("\"parentCommentId\":0"), "{}", r.body);
    assert!(r.body.contains("\"content\":\"lgtm\""), "{}", r.body);
    assert!(r.body.contains("\"commentType\":1"), "{}", r.body);
    assert_basic_auth(&r);
}

#[tokio::test]
async fn list_comments_flattens_threads_oldest_first() {
    // Threads arrive out of chronological order; the adapter flattens
    // and sorts by publishedDate (oldest first, trait contract).
    let (base, mut rx) = mock_server(vec![ok(
        r#"{"value":[
          {"id":1,"comments":[
            {"id":1,"content":"second","publishedDate":"2026-12-20T09:00:00Z","author":{"displayName":"Alice"},"commentType":1}
          ]},
          {"id":3,"comments":[
            {"id":1,"content":"first","publishedDate":"2026-12-19T09:00:00Z","author":{"displayName":"Bob"},"commentType":1}
          ]}
        ]}"#,
    )])
    .await;
    let a = adapter(&base);
    let cs = a.list_comments(&repo(), 7).await.unwrap().comments;
    assert_eq!(cs.len(), 2);
    assert_eq!(cs[0].body, "first");
    assert_eq!(cs[0].author.login, "Bob");
    assert_eq!(cs[1].body, "second");
    // Each thread begins with 1.
    assert_eq!([&cs[0].id, &cs[1].id], ["3/1", "1/1"]);
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "GET");
    assert!(
        r.path.starts_with("/myorg/myproject/_apis/git/repositories/myrepo/pullrequests/7/threads?"),
        "{}",
        r.path
    );
}

/// Two types that disagree on "Resolved", and one that is no backlog item.
const WORK_ITEM_TYPES: &str = r#"{"count":3,"value":[
  {"name":"Bug","fields":[{"referenceName":"Microsoft.VSTS.TCM.ReproSteps"}],"states":[
    {"name":"New","category":"Proposed"},{"name":"Resolved","category":"Completed"},{"name":"Won't fix","category":"Removed"}]},
  {"name":"Epic","fields":[],"states":[{"name":"New","category":"Proposed"},{"name":"Resolved","category":"InProgress"}]},
  {"name":"Test Case","fields":[],"states":[{"name":"New","category":"Proposed"}]}
]}"#;

const WORK_ITEMS: &str = r#"{"count":3,"value":[
  {"id":5,"fields":{"System.Title":"Crash","System.State":"New","System.WorkItemType":"Bug",
    "System.CreatedBy":{"displayName":"Ann","uniqueName":"ann@x"},"System.CreatedDate":"2026-01-01T00:00:00Z",
    "System.ChangedDate":"2026-01-02T00:00:00Z","System.Tags":"ui; slow",
    "Microsoft.VSTS.TCM.ReproSteps":"<div>Click <b>twice</b></div>"}},
  {"id":4,"fields":{"System.Title":"Done bug","System.State":"Resolved","System.WorkItemType":"Bug"}},
  {"id":7,"multilineFieldsFormat":{"System.Description":"Markdown"},"fields":{"System.Title":"Big thing","System.State":"Resolved",
    "System.WorkItemType":"Epic","System.AssignedTo":{"displayName":"Bob"},"System.Description":"- a <T>"}}
]}"#;

#[tokio::test]
async fn work_items_are_the_issues() {
    let (base, mut rx) = mock_server(vec![
        ok(WORK_ITEM_TYPES),
        ok(r#"{"workItems":[{"id":7},{"id":4},{"id":5}]}"#),
        ok(WORK_ITEMS),
    ])
    .await;
    let issues = adapter(&base).list_issues(&repo(), IssueState::Open, 100).await.unwrap();
    // Query order; "Resolved" is closed for a bug and open for an epic.
    assert_eq!(issues.iter().map(|i| i.number).collect::<Vec<_>>(), [7, 5]);
    let (epic, bug) = (&issues[0], &issues[1]);
    assert_eq!((epic.kind.as_deref(), epic.status.as_deref()), (Some("Epic"), Some("Resolved")));
    assert_eq!((epic.assignees[0].login.as_str(), epic.body.as_str()), ("Bob", "- a <T>"));
    assert_eq!((bug.author.login.as_str(), bug.body.as_str()), ("Ann", "Click **twice**"));
    assert_eq!(bug.labels.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["ui", "slow"]);
    assert!(bug.url.ends_with("/myorg/myproject/_workitems/edit/5"), "{}", bug.url);

    assert!(rx.recv().await.unwrap().path.starts_with("/myorg/myproject/_apis/wit/workitemtypes?"));
    let query = rx.recv().await.unwrap();
    assert_eq!(
        (query.method.as_str(), query.path.as_str()),
        ("POST", "/myorg/myproject/_apis/wit/wiql?$top=100&api-version=7.1")
    );
    assert!(query.body.contains("[System.State] IN ('New', 'Resolved')"), "{}", query.body);
    assert!(query.body.contains("NOT IN ('Test Case')"), "{}", query.body);
    let batch = rx.recv().await.unwrap();
    assert!(batch.path.contains("/wit/workitemsbatch?") && batch.body.contains("ReproSteps"), "{batch:?}");
}

#[tokio::test]
async fn closed_work_items_quote_their_states_and_may_be_none() {
    let (base, mut rx) = mock_server(vec![ok(WORK_ITEM_TYPES), ok(r#"{"workItems":[]}"#)]).await;
    assert!(adapter(&base).list_issues(&repo(), IssueState::Closed, 100).await.unwrap().is_empty());
    rx.recv().await.unwrap();
    assert!(rx.recv().await.unwrap().body.contains("IN ('Resolved', 'Won''t fix')"));
}

#[tokio::test]
async fn work_item_comments_have_their_own_endpoint() {
    let (base, mut rx) = mock_server(vec![
        ok(r#"{"comments":[{"commentId":3,"text":"**md** <T>","format":"markdown"},{"id":2,"text":"gone","isDeleted":true},
              {"id":1,"text":"<div>Hi <i>all</i></div>","createdBy":{"displayName":"Ann"},"createdDate":"2026-01-01T00:00:00Z"}]}"#),
        ok(r#"{"commentId":4,"text":"a &lt; b<br>c"}"#),
    ])
    .await;
    let a = adapter(&base);
    let comments = a.list_issue_comments(&repo(), 5).await.unwrap().comments;
    assert_eq!(
        comments.iter().map(|c| (c.id.as_str(), c.body.as_str())).collect::<Vec<_>>(),
        [("1", "Hi *all*"), ("3", "**md** <T>")]
    );
    let path = rx.recv().await.unwrap().path;
    assert_eq!(
        path,
        "/myorg/myproject/_apis/wit/workItems/5/comments?order=desc&$top=200&api-version=7.1-preview.4"
    );
    assert_eq!(a.add_issue_comment(&repo(), 5, "a < b\nc").await.unwrap().body, "a < b\nc");
    assert!(rx.recv().await.unwrap().body.contains("a &lt; b<br>c"));
}

/// These comments, newest first, and the mark by which the next ones are found.
fn work_item_page(numbers: std::ops::RangeInclusive<usize>, next: impl Into<serde_json::Value>) -> Canned {
    let next = next.into();
    let comments: Vec<_> = numbers.rev().map(|id| serde_json::json!({ "id": id, "text": "hi" })).collect();
    let body = serde_json::json!({
        "comments": comments, "continuationToken": next, "nextPage": "https://elsewhere.invalid/steal",
    });
    ok(body.to_string().leak())
}

async fn work_item_comments(pages: Vec<Canned>) -> (Vec<usize>, bool) {
    let (base, _rx) = mock_server(pages).await;
    let found = adapter(&base).list_issue_comments(&repo(), 5).await.unwrap();
    (found.comments.iter().map(|comment| comment.id.parse().unwrap()).collect(), found.has_more)
}

#[tokio::test]
async fn all_pages_of_work_item_comments_are_read() {
    // Its documentation says that the mark is a text. A number would do too.
    let pages = vec![
        work_item_page(301..=400, "a b&c"),
        work_item_page(201..=300, 77),
        work_item_page(1..=200, serde_json::Value::Null),
    ];
    let (base, mut rx) = mock_server(pages).await;
    let found = adapter(&base).list_issue_comments(&repo(), 5).await.unwrap();
    let ids: Vec<_> = found.comments.iter().map(|comment| comment.id.parse::<usize>().unwrap()).collect();
    assert_eq!((ids, found.has_more), (Vec::from_iter(1..=400), false));
    // Asked at the same place, whatever address comes with it, and with the last
    // mark alone.
    let first =
        "/myorg/myproject/_apis/wit/workItems/5/comments?order=desc&$top=200&api-version=7.1-preview.4";
    for mark in ["", "&continuationToken=a%20b%26c", "&continuationToken=77"] {
        assert_eq!(rx.recv().await.unwrap().path, format!("{first}{mark}"));
    }
}

#[tokio::test]
async fn of_very_many_work_item_comments_the_newest_are_read() {
    let page = |first: usize| work_item_page(first..=first + 199, format!("before {first}"));
    let found = work_item_comments(vec![page(801), page(601), page(401)]).await;
    assert_eq!(found, (Vec::from_iter(501..=1000), true));
    let (base, _rx) = mock_server(vec![page(801)]).await;
    assert!(adapter(&base).list_issue_comments(&repo(), 5).await.is_err(), "no shorter list");
}

#[tokio::test]
async fn a_work_item_whose_comments_have_no_end_is_left() {
    let single = |at: usize| work_item_page(1000 - at..=1000 - at, at + 1);
    let found = work_item_comments((0..90).map(single).collect()).await;
    assert_eq!(found, (Vec::from_iter(951..=1000), true));
    let same = |_| work_item_page(1..=200, "again");
    assert_eq!(work_item_comments((0..90).map(same).collect()).await, (Vec::from_iter(1..=200), true));
}

#[tokio::test]
async fn a_token_without_work_item_access_is_told_what_it_lacks() {
    let (base, _rx) = mock_server(vec![("401 Unauthorized", "", vec![])]).await;
    let error = adapter(&base).list_issues(&repo(), IssueState::Open, 20).await.unwrap_err().to_string();
    assert!(error.contains("Work Items (Read & write)"), "{error}");
}

#[tokio::test]
async fn error_normalization() {
    // 401 → Auth; 403 → Auth; 429 → RateLimited; 404 → NotFound;
    // 200-garbage → BadResponse; 418 → Http.
    let (base, mut rx) = mock_server(vec![
        ("401 Unauthorized", "{}", vec![]),
        ("403 Forbidden", "{}", vec![]),
        ("429 Too Many Requests", "{}", vec![]),
        ("404 Not Found", "{}", vec![]),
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

#[test]
fn constructors_reject_empty_token_and_base_url() {
    assert!(matches!(AzureDevOpsAdapter::new(""), Err(IntegrationsError::Config(_))));
    assert!(matches!(AzureDevOpsAdapter::with_base_url("", TOKEN), Err(IntegrationsError::Config(_))));
    assert!(AzureDevOpsAdapter::new(TOKEN).is_ok());
}

#[tokio::test]
async fn adapter_is_usable_as_trait_object() {
    // The UI/CLI hold `Box<dyn HostingAdapter>` — prove Send+Sync boxing.
    let (base, mut rx) = mock_server(vec![ok(r#"{"user":{"displayName":"Azure User"}}"#)]).await;
    let boxed: Box<dyn HostingAdapter> = Box::new(in_organization(&base));
    assert_eq!(boxed.provider_id(), "azure-devops");
    let u = boxed.whoami().await.unwrap();
    assert_eq!(u.login, "Azure User");
    rx.recv().await.unwrap();
}

/// Azure sends a rejected token to its sign-in page, which loads with 200.
#[tokio::test]
async fn sign_in_page_means_the_token_was_rejected() {
    let page = "\r\n\r\n<!DOCTYPE html><html><title>Azure DevOps Services | Sign In</title></html>";
    let (base, _rx) = mock_server(vec![ok(page), ok(ACTIVE_PR), ok(page)]).await;
    let a = adapter(&base);
    let rejected = |e: IntegrationsError| matches!(e, IntegrationsError::Auth { status: 401 });
    assert!(rejected(a.list_prs(&repo(), PrState::Open, 50).await.unwrap_err()));
    assert!(rejected(a.merge_pr(&repo(), 42, MergeMethod::Merge, None).await.unwrap_err()));
}

#[tokio::test]
async fn connecting_says_which_organization_did_not_take_the_token() {
    // The answer of an organization with public projects to a wrong token.
    let anonymous = r#"{"authenticatedUser":{"id":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa","providerDisplayName":"Anonymous"}}"#;
    let missing = ("404 Not Found", "<html>", vec![]);
    let (base, _rx) = mock_server(vec![
        ok(anonymous),
        ok("<html>Sign In</html>"),
        ("401 Unauthorized", "", vec![]),
        missing,
    ])
    .await;
    let a = in_organization(&base);
    for _ in 0..3 {
        let error = a.whoami().await.unwrap_err().to_string();
        assert!(error.contains("did not accept this token for the organization \"myorg\""), "{error}");
    }
    assert_eq!(a.whoami().await.unwrap_err().to_string(), "not found: Azure DevOps organization \"myorg\"");
    assert!(adapter(&base).whoami().await.unwrap_err().to_string().contains("organization"));
}

/// Live smoke against the real dev.azure.com (needs network, NOT a valid
/// PAT — a bad one proves the whole stack: TLS, empty-username Basic
/// auth, error normalization). Run explicitly:
/// `cargo test -p gud-integrations -- --ignored`.
#[tokio::test]
#[ignore = "live network call to dev.azure.com"]
async fn live_azure_rejects_bad_pat() {
    // The second one has public projects.
    for organization in ["microsoft", "dnceng-public"] {
        let a = AzureDevOpsAdapter::new(TOKEN).unwrap().for_organization(organization).unwrap();
        let err = a.whoami().await.unwrap_err().to_string();
        assert!(err.contains("did not accept this token"), "{err}");
        assert!(!err.contains("SECRETTOKEN"), "token leaked: {err}");
    }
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

const CREATED: &str = r#"{"pullRequestId":7,"title":"Fix a","status":"active","sourceRefName":"refs/heads/fix/a","targetRefName":"refs/heads/main","isDraft":true}"#;

#[tokio::test]
async fn create_pr() {
    let (base, mut rx) = mock_server(vec![("201 Created", CREATED, vec![])]).await;
    let a = adapter(&base);
    let pr = a.create_pr(&repo(), &new_pull(repo())).await.unwrap();
    assert_eq!((pr.number, pr.source_branch.as_str(), pr.target_branch.as_str()), (7, "fix/a", "main"));
    assert!(pr.url.ends_with("/myorg/myproject/_git/myrepo/pullrequest/7"), "{}", pr.url);
    assert!(a.create_pr(&repo(), &new_pull(RepoRef::new("me/x", "fork"))).await.is_err());
    let r = rx.recv().await.unwrap();
    assert_eq!(
        (r.method.as_str(), r.path.as_str()),
        ("POST", "/myorg/myproject/_apis/git/repositories/myrepo/pullrequests?api-version=7.1")
    );
    let sent: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(
        sent,
        serde_json::json!({"title":"Fix a","description":"Because","isDraft":true,"sourceRefName":"refs/heads/fix/a","targetRefName":"refs/heads/main"})
    );
}

#[tokio::test]
async fn repo_info_and_branches() {
    let (base, mut rx) = mock_server(vec![
        ok(r#"{"defaultBranch":"refs/heads/main"}"#),
        ok(r#"{"value":[{"name":"refs/heads/main"},{"name":"refs/heads/fix/a"}]}"#),
    ])
    .await;
    let a = adapter(&base);
    let info = a.repo_info(&repo()).await.unwrap();
    assert_eq!(info.default_branch.as_deref(), Some("main"));
    assert_eq!(info.parent, None);
    assert_eq!(a.list_branches(&repo()).await.unwrap(), ["main", "fix/a"]);
    assert_eq!(
        rx.recv().await.unwrap().path,
        "/myorg/myproject/_apis/git/repositories/myrepo?api-version=7.1"
    );
    assert_eq!(
        rx.recv().await.unwrap().path,
        "/myorg/myproject/_apis/git/repositories/myrepo/refs?filter=heads%2F&$top=1000&api-version=7.1"
    );
}

#[tokio::test]
async fn account_repos_are_those_of_the_organization_by_project() {
    let (base, mut rx) = mock_server(vec![ok(r#"{"count":3,"value":[
        {"id":"1","name":"web","remoteUrl":"https://myorg@dev.azure.com/myorg/Shop/_git/web","project":{"name":"Shop","visibility":"private"}},
        {"id":"2","name":"old","remoteUrl":"https://x","isDisabled":true,"project":{"name":"Shop","visibility":"private"}},
        {"id":"3","name":"docs","remoteUrl":"https://myorg@dev.azure.com/myorg/My%20Site/_git/docs","project":{"name":"My Site","visibility":"public"}}]}"#)])
    .await;
    let repos = in_organization(&base).list_account_repos(1).await.unwrap();
    let r = rx.recv().await.unwrap();
    assert_eq!(r.path, "/myorg/_apis/git/repositories?api-version=7.1");
    let found: Vec<_> = repos.iter().map(|repo| (repo.full_name.as_str(), repo.private)).collect();
    assert_eq!(found, [("My Site/docs", false), ("Shop/web", true)]);
    assert_eq!(repos[1].clone_url, "https://myorg@dev.azure.com/myorg/Shop/_git/web");
    // Without the organization there is nothing to ask for.
    assert!(matches!(adapter(&base).list_account_repos(1).await, Err(IntegrationsError::Config(_))));
}

#[tokio::test]
async fn only_the_commits_that_were_seen_are_merged() {
    let moved = r#"{"pullRequestId":42,"title":"T","status":"active","lastMergeSourceCommit":{"commitId":"0ddba11"}}"#;
    let conflict = || ("409 Conflict", "{}", vec![]);
    let (base, mut rx) = mock_server(vec![
        ok(moved),
        // They come between the look and the merge.
        ok(ACTIVE_PR),
        conflict(),
        ok(moved),
        // It is something else.
        ok(ACTIVE_PR),
        conflict(),
        ok(ACTIVE_PR),
    ])
    .await;
    let a = adapter(&base);
    let mut methods = Vec::new();
    for (is_ahead, requests) in [(true, 1), (true, 3), (false, 3)] {
        let error = a.merge_pr(&repo(), 42, MergeMethod::Merge, Some("deadbeef")).await.unwrap_err();
        assert_eq!(matches!(error, IntegrationsError::NewCommits), is_ahead, "{error:?}");
        for _ in 0..requests {
            methods.push(rx.recv().await.unwrap().method);
        }
    }
    assert_eq!(methods, ["GET", "GET", "PATCH", "GET", "GET", "PATCH", "GET"]);
}
