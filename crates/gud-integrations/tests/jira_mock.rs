//! Mock-server tests for the Jira adapter.
//!
//! Pattern: `azure_mock.rs` (raw TcpListener + scripted canned-response
//! queue + request capture). Fully hermetic — no atlassian.net calls.
//! The mock host is `127.0.0.1`, so Cloud mode must be forced through
//! the `with_base_url_cloud` seam (the hostname-suffix detection in
//! `JiraAdapter::new` is unit-tested in `jira.rs`).
//!
//! No live test here: Jira Cloud has no shared anonymous endpoint that
//! answers 401 for a bad token (sites are per-customer), so a live
//! smoke needs real user credentials.

use std::sync::Arc;

use base64::Engine;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use gud_integrations::{IntegrationsError, IssueQuery, IssueState, IssueTrackerAdapter, JiraAdapter};

/// Distinctively-recognizable token: must never appear in any error or
/// recorded response body.
const TOKEN: &str = "jira_SECRETTOKEN_do_not_leak";
const EMAIL: &str = "mia@example.com";

#[derive(Debug)]
struct Recorded {
    method: String,
    /// Path + query, e.g. `/rest/api/2/issue/GUD-1?fields=…`.
    path: String,
    /// Lowercased header names.
    headers: Vec<(String, String)>,
    body: String,
}

type Canned = (&'static str, &'static str, Vec<(&'static str, &'static str)>);

/// Scripted mock: serves one canned `(status, body, headers)` per
/// request, in order; extra requests get a 500 (detects surprise
/// calls). Returns the base URL and a receiver of recorded requests.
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

/// Cloud-mode adapter against the mock (Basic email:token, /rest/api/3,
/// POST /search/jql).
fn cloud(base: &str) -> JiraAdapter {
    JiraAdapter::with_base_url_cloud(base, EMAIL, TOKEN).unwrap()
}

/// Server-mode adapter against the mock (Bearer PAT, /rest/api/2,
/// GET /search).
fn server(base: &str) -> JiraAdapter {
    JiraAdapter::with_base_url(base, TOKEN).unwrap()
}

fn query(mine: bool, state: Option<IssueState>) -> IssueQuery {
    IssueQuery { mine, state, project: None, text: None }
}

/// The Basic header must decode to `email:token` (unlike Azure's
/// empty-username contract).
fn assert_basic_auth(rec: &Recorded) {
    let value = header(rec, "authorization");
    assert!(value.starts_with("Basic "), "{}", value);
    let decoded =
        base64::engine::general_purpose::STANDARD.decode(value.trim_start_matches("Basic ")).unwrap();
    assert_eq!(String::from_utf8(decoded).unwrap(), format!("{EMAIL}:{TOKEN}"));
}

/// A search page with two issues: open (indeterminate, assigned, with
/// labels) and done (new-category "Done" → Closed).
const SEARCH_PAGE: &str = r#"{"issues":[
  {"key":"GUD-7","fields":{
    "summary":"Login crashes","description":"stack trace",
    "status":{"name":"In Progress","statusCategory":{"key":"indeterminate","name":"In Progress"}},
    "issuetype":{"name":"Bug"},
    "project":{"key":"GUD","name":"GitGud"},
    "assignee":{"accountId":"5b10abc","displayName":"Mia","avatarUrls":{"32x32":"https://x/32.png"}},
    "creator":{"accountId":"5b10xyz","displayName":"Sam","avatarUrls":{}},
    "labels":["regression"],"created":"2026-12-01T10:00:00.000+0000","updated":"2026-12-02T11:00:00.000+0000"}},
  {"key":"GUD-8","fields":{
    "summary":"Old thing",
    "status":{"name":"Done","statusCategory":{"key":"done","name":"Done"}}}}
 ],"isLast":true}"#;

// ---- 1. Cloud mode: Basic auth, /rest/api/3, POST /search/jql ----

#[tokio::test]
async fn cloud_search_posts_jql_to_search_jql_with_basic_auth() {
    let (base, mut rx) = mock_server(vec![ok(SEARCH_PAGE)]).await;
    let a = cloud(&base);
    let issues = a.list_issues(&query(true, Some(IssueState::Open)), 50).await.unwrap();
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "POST");
    assert_eq!(r.path, "/rest/api/3/search/jql");
    assert_basic_auth(&r);
    assert_eq!(header(&r, "user-agent"), "GitGud");
    let body: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(body["jql"], "assignee = currentUser() AND statusCategory != Done");
    assert_eq!(body["maxResults"], 50);
    let fields = body["fields"].as_array().unwrap();
    assert!(fields.contains(&serde_json::json!("summary")));
    assert!(fields.contains(&serde_json::json!("status")));
    // Mapping: indeterminate → Open, done → Closed, fields parsed.
    assert_eq!(issues.len(), 2);
    assert_eq!(issues[0].key, "GUD-7");
    assert_eq!(issues[0].state, IssueState::Open);
    assert_eq!(issues[0].status, "In Progress");
    assert_eq!(issues[0].status_category, "indeterminate");
    assert_eq!(issues[0].issue_type, "Bug");
    assert_eq!(issues[0].project_key, "GUD");
    assert_eq!(issues[0].assignee.as_ref().unwrap().login, "Mia");
    assert_eq!(issues[0].author.login, "Sam");
    assert_eq!(issues[0].labels[0].name, "regression");
    assert_eq!(issues[0].url, format!("http://{}/browse/GUD-7", &base[7..]));
    assert_eq!(issues[1].state, IssueState::Closed);
    assert_eq!(issues[1].status_category, "done");
}

#[tokio::test]
async fn cloud_search_caps_max_results_at_100() {
    let (base, mut rx) = mock_server(vec![ok(r#"{"issues":[],"isLast":true}"#)]).await;
    let a = cloud(&base);
    let _ = a.list_issues(&query(false, None), 500).await.unwrap();
    let r = rx.recv().await.unwrap();
    let body: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(body["maxResults"], 100);
}

#[tokio::test]
async fn cloud_without_email_is_config_error() {
    // No server needed: the error fires before any request.
    let err = JiraAdapter::with_base_url_cloud("http://127.0.0.1:1", "  ", TOKEN).unwrap_err();
    assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
}

// ---- 2. Server mode: Bearer, /rest/api/2, GET /search ----

#[tokio::test]
async fn server_search_uses_bearer_and_classic_get_search() {
    let (base, mut rx) = mock_server(vec![ok(r#"{"issues":[],"startAt":0,"total":0}"#)]).await;
    let a = server(&base);
    let _ = a.list_issues(&query(false, Some(IssueState::Closed)), 25).await.unwrap();
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "GET");
    assert!(r.path.starts_with("/rest/api/2/search?"), "{}", r.path);
    assert!(r.path.contains("jql=statusCategory%20%3D%20Done"), "{}", r.path);
    assert!(r.path.contains("maxResults=25"), "{}", r.path);
    assert_eq!(header(&r, "authorization"), format!("Bearer {TOKEN}"));
    assert!(!header(&r, "authorization").contains("Basic"));
}

#[tokio::test]
async fn server_whoami_uses_name_username() {
    let (base, mut rx) = mock_server(vec![ok(
        r#"{"name":"admin","displayName":"Administrator","avatarUrls":{"32x32":"https://x/a.png"}}"#,
    )])
    .await;
    let a = server(&base);
    let u = a.whoami().await.unwrap();
    assert_eq!(u.login, "admin");
    assert_eq!(u.avatar_url.as_deref(), Some("https://x/a.png"));
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "GET");
    assert_eq!(r.path, "/rest/api/2/myself");
    assert_eq!(header(&r, "authorization"), format!("Bearer {TOKEN}"));
}

#[tokio::test]
async fn cloud_whoami_uses_the_name() {
    let (base, mut rx) = mock_server(vec![ok(
        r#"{"accountId":"5b10abc","name":"","key":"","displayName":"Mia","avatarUrls":{"32x32":"https://x/32.png"}}"#,
    )])
    .await;
    let a = cloud(&base);
    let u = a.whoami().await.unwrap();
    assert_eq!(u.login, "Mia");
    assert_eq!(u.avatar_url.as_deref(), Some("https://x/32.png"));
    let r = rx.recv().await.unwrap();
    assert_eq!(r.path, "/rest/api/3/myself");
    assert_basic_auth(&r);
}

// ---- 7. get_issue: expand=transitions rides the detail read ----

#[tokio::test]
async fn get_issue_expands_transitions() {
    let (base, mut rx) =
        mock_server(vec![ok(
            r#"{"key":"GUD-7","fields":{"summary":"Login crashes",
             "status":{"name":"To Do","statusCategory":{"key":"new"}}},
             "transitions":[
               {"id":"11","name":"Start Progress","to":{"name":"In Progress","statusCategory":{"key":"indeterminate"}}},
               {"id":"21","name":"Done","to":{"name":"Done","statusCategory":{"key":"done"}}}
             ]}"#,
        )])
        .await;
    let a = server(&base);
    let issue = a.get_issue("GUD-7").await.unwrap();
    assert_eq!(issue.key, "GUD-7");
    assert_eq!(issue.state, IssueState::Open);
    assert_eq!(issue.transitions.len(), 2);
    assert_eq!(issue.transitions[0].id, "11");
    assert_eq!(issue.transitions[0].to_status, "In Progress");
    assert_eq!(issue.transitions[0].to_category, "indeterminate");
    assert_eq!(issue.transitions[1].to_category, "done");
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "GET");
    assert!(r.path.starts_with("/rest/api/2/issue/GUD-7?"), "{}", r.path);
    assert!(r.path.contains("expand=transitions"), "{}", r.path);
    assert!(r.path.contains("fields="), "{}", r.path);
}

#[tokio::test]
async fn get_issue_rejects_path_escape_keys() {
    // No server needed: the guard fires before any request.
    let a = server("http://127.0.0.1:1");
    let err = a.get_issue("GUD-1/../secret").await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
}

// ---- list_transitions ----

#[tokio::test]
async fn list_transitions_parses_workflow_moves() {
    let (base, mut rx) =
        mock_server(vec![ok(
            r#"{"transitions":[
              {"id":"11","name":"Start Progress","to":{"id":"3","name":"In Progress","statusCategory":{"key":"indeterminate"}}}
            ]}"#,
        )])
        .await;
    let a = server(&base);
    let ts = a.list_transitions("GUD-7").await.unwrap();
    assert_eq!(ts.len(), 1);
    assert_eq!(ts[0].id, "11");
    assert_eq!(ts[0].name, "Start Progress");
    assert_eq!(ts[0].to_status, "In Progress");
    assert_eq!(ts[0].to_category, "indeterminate");
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "GET");
    assert_eq!(r.path, "/rest/api/2/issue/GUD-7/transitions");
}

// ---- 8. transition_issue: POST body, 204 → Ok, 400 → Http ----

#[tokio::test]
async fn transition_issue_posts_id_and_accepts_204() {
    let (base, mut rx) = mock_server(vec![("204 No Content", "", vec![])]).await;
    let a = server(&base);
    a.transition_issue("GUD-7", "21").await.unwrap();
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "POST");
    assert_eq!(r.path, "/rest/api/2/issue/GUD-7/transitions");
    let body: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(body, serde_json::json!({"transition": {"id": "21"}}));
    assert_eq!(header(&r, "authorization"), format!("Bearer {TOKEN}"));
}

#[tokio::test]
async fn transition_issue_400_surfaces_error_messages() {
    let (base, _rx) = mock_server(vec![(
        "400 Bad Request",
        r#"{"errorMessages":["Transition value is not valid"]}"#,
        vec![],
    )])
    .await;
    let a = server(&base);
    let err = a.transition_issue("GUD-7", "999").await.unwrap_err();
    let msg = err.to_string();
    match err {
        IntegrationsError::Http { status, body } => {
            assert_eq!(status, 400);
            assert!(body.contains("Transition value is not valid"), "{body}");
        }
        other => panic!("{other:?}"),
    }
    assert!(!msg.contains("SECRETTOKEN"));
}

#[tokio::test]
async fn transition_issue_rejects_empty_id() {
    let a = server("http://127.0.0.1:1");
    let err = a.transition_issue("GUD-7", "  ").await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
}

// ---- 9. comments: GET (orderBy=-created) + POST parse ----

#[tokio::test]
async fn list_comments_requests_created_order_and_parses() {
    let (base, mut rx) = mock_server(vec![ok(r#"{"comments":[
              {"id":"10002","body":"second","created":"2026-12-20T09:00:00.000+0000",
               "author":{"name":"admin","displayName":"Admin","avatarUrls":{}}},
              {"id":"10001","body":"first","created":"2026-12-19T09:00:00.000+0000",
               "author":{"accountId":"5b10abc","displayName":"Mia","avatarUrls":{}}}
             ],"maxResults":100,"startAt":0,"total":2}"#)])
    .await;
    let a = server(&base);
    let cs = a.list_comments("GUD-7").await.unwrap().comments;
    assert_eq!(cs.len(), 2);
    assert_eq!(cs[0].id, "10001");
    assert_eq!(cs[0].body, "first");
    assert_eq!(cs[0].author.login, "Mia");
    assert_eq!(cs[1].author.login, "admin");
    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "GET");
    assert!(r.path.starts_with("/rest/api/2/issue/GUD-7/comment?"), "{}", r.path);
    assert!(r.path.contains("orderBy=-created"), "{}", r.path);
    assert!(r.path.contains("maxResults=100"), "{}", r.path);
}

/// The comments with these numbers. The server says that there are `total`.
fn page(numbers: impl Iterator<Item = usize>, total: Option<usize>) -> Canned {
    let comment = |id: usize| {
        let created = format!("2026-12-19T{:02}:{:02}:00.000+0000", id / 60 % 24, id % 60);
        serde_json::json!({ "id": id.to_string(), "body": format!("No. {id}"), "created": created })
    };
    let comments: Vec<_> = numbers.map(comment).collect();
    let mut body = serde_json::json!({ "maxResults": 100, "comments": comments });
    if let Some(total) = total {
        body["total"] = total.into();
    }
    ok(body.to_string().leak())
}

fn ends(found: &gud_integrations::Discussion) -> (usize, &str, &str, bool) {
    let id = |comment: Option<&gud_integrations::Comment>| comment.unwrap().id.clone().leak() as &str;
    (found.comments.len(), id(found.comments.first()), id(found.comments.last()), found.has_more)
}

/// What is shown of these pages.
async fn read(pages: Vec<Canned>) -> gud_integrations::Discussion {
    let (base, _rx) = mock_server(pages).await;
    server(&base).list_comments("GUD-7").await.unwrap()
}

#[tokio::test]
async fn all_pages_of_comments_are_read() {
    // A server of one's own may give fewer than it was asked for.
    let of = Some(230);
    let pages = vec![page((131..=230).rev(), of), page((81..=130).rev(), of), page((1..=80).rev(), of)];
    let (base, mut rx) = mock_server(pages).await;
    let found = server(&base).list_comments("GUD-7").await.unwrap();
    assert_eq!(ends(&found), (230, "1", "230", false));
    for start in ["startAt=0&", "startAt=100&", "startAt=150&"] {
        let path = format!("{}&", rx.recv().await.unwrap().path);
        assert!(path.contains(start), "{path}");
    }
}

#[tokio::test]
async fn of_very_many_comments_the_newest_are_read() {
    let pages = (0..6).map(|at| page((1104 - at * 100..=1203 - at * 100).rev(), Some(1203)));
    assert_eq!(ends(&read(pages.collect()).await), (500, "704", "1203", true));
}

/// Its number of comments is wrong, or not there.
#[tokio::test]
async fn the_pages_count_and_not_what_the_server_says_of_them() {
    let none = || page(std::iter::empty(), None);
    for total in [Some(9000), Some(4), Some(100), None] {
        let pages = vec![page((4..=103).rev(), total), page((1..=3).rev(), total), none()];
        assert_eq!(ends(&read(pages).await), (103, "1", "103", false), "{total:?}");
    }
    assert_eq!(ends(&read(vec![page((1..=3).rev(), Some(9000)), none()]).await), (3, "1", "3", false));
}

#[tokio::test]
async fn a_server_whose_comments_have_no_end_is_left() {
    // Full pages, and one comment for each request.
    for (each, found) in [(100, 500), (1, 50)] {
        let first = |at: usize| 100_000 - at * each;
        let pages = (0..90).map(|at| page((first(at)..first(at) + each).rev(), None)).collect();
        let discussion = read(pages).await;
        assert_eq!((discussion.comments.len(), discussion.has_more), (found, true), "{each}");
    }
    // The same page again and again.
    let pages = (0..90).map(|_| page((1..=100).rev(), None)).collect();
    assert_eq!(ends(&read(pages).await), (100, "1", "100", true));
}

/// Atlassian documents the order for Jira Cloud only.
#[tokio::test]
async fn a_server_that_cannot_give_the_newest_first_is_read_to_the_end() {
    let pages = || (0..7).map(|at| page(at * 100 + 1..=(at * 100 + 100).min(650), Some(650)));
    assert_eq!(ends(&read(pages().collect()).await), (500, "151", "650", true));
    let refusal = ("400 Bad Request", r#"{"errorMessages":["orderBy"]}"#, vec![]);
    let (base, mut rx) = mock_server(std::iter::once(refusal).chain(pages()).collect()).await;
    let found = server(&base).list_comments("GUD-7").await.unwrap();
    assert_eq!(ends(&found), (500, "151", "650", true));
    assert!(rx.recv().await.unwrap().path.contains("orderBy=-created"));
    assert!(rx.recv().await.unwrap().path.contains("orderBy=created"));
}

#[tokio::test]
async fn a_page_of_comments_that_fails_is_no_shorter_list() {
    let (base, _rx) = mock_server(vec![page((51..=150).rev(), Some(150))]).await;
    assert!(server(&base).list_comments("GUD-7").await.is_err());
}

/// What Jira Cloud answers for a comment, by its documentation.
const CLOUD_COMMENT: &str = r#"{"id":"10003","created":"2026-12-21T08:00:00.000+0000",
  "author":{"accountId":"5b10abc","displayName":"Mia","avatarUrls":{}},
  "body":{"type":"doc","version":1,"content":[{"type":"paragraph","content":[{"type":"text","text":"lgtm"}]}]}}"#;

#[tokio::test]
async fn cloud_gets_comments_as_documents_and_a_server_as_text() {
    let (base, mut rx) = mock_server(vec![ok(CLOUD_COMMENT)]).await;
    let c = cloud(&base).add_comment("GUD-7", "lgtm").await.unwrap();
    assert_eq!((c.id.as_str(), c.body.as_str()), ("10003", "lgtm"));
    let r = rx.recv().await.unwrap();
    assert_eq!((r.method.as_str(), r.path.as_str()), ("POST", "/rest/api/3/issue/GUD-7/comment"));
    let body: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    let text = serde_json::json!([{ "type": "text", "text": "lgtm" }]);
    let document = serde_json::json!({
        "type": "doc", "version": 1, "content": [{ "type": "paragraph", "content": text }],
    });
    assert_eq!(body, serde_json::json!({ "body": document }));
    assert_basic_auth(&r);

    let (base, mut rx) = mock_server(vec![ok(r#"{"id":"10004","body":"lgtm"}"#)]).await;
    let c = server(&base).add_comment("GUD-7", "lgtm").await.unwrap();
    assert_eq!(c.body, "lgtm");
    let r = rx.recv().await.unwrap();
    assert_eq!(r.path, "/rest/api/2/issue/GUD-7/comment");
    let body: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(body, serde_json::json!({"body": "lgtm"}));
}

#[tokio::test]
async fn a_comment_that_arrived_is_no_error_whatever_comes_back() {
    // Else it would be sent a second time.
    let (base, _rx) = mock_server(vec![("201 Created", r#"{"id":7,"author":"?","body":[]}"#, vec![])]).await;
    let c = cloud(&base).add_comment("GUD-7", "lgtm").await.unwrap();
    assert_eq!(c.body, "lgtm");
}

#[tokio::test]
async fn cloud_comments_are_read_as_text() {
    let page = format!(
        r#"{{"comments":[{CLOUD_COMMENT},{{"id":"10004","body":{{"type":"doc","content":7}}}}],"total":2}}"#
    );
    let (base, _rx) = mock_server(vec![ok(page.leak())]).await;
    let comments = cloud(&base).list_comments("GUD-7").await.unwrap();
    let bodies: Vec<_> = comments.comments.iter().map(|comment| comment.body.as_str()).collect();
    assert_eq!(bodies, ["", "lgtm"]);
}

#[tokio::test]
async fn cloud_descriptions_are_read_as_text() {
    let document = r#"{"type":"doc","version":1,"content":[{"type":"paragraph","content":[{"type":"text","text":"Main order flow broken"}]}]}"#;
    let issue = format!(r#"{{"key":"ED-1","fields":{{"summary":"Orders","description":{document}}}}}"#);
    let (base, _rx) = mock_server(vec![ok(issue.leak())]).await;
    let issue = cloud(&base).get_issue("ED-1").await.unwrap();
    assert_eq!(issue.description.as_deref(), Some("Main order flow broken"));
}

#[tokio::test]
async fn one_strange_issue_does_not_hide_the_list() {
    let mut page = String::from(
        r#"{"issues":[{"key":"ED-1","fields":{"summary":"Deep","description":{"type":"doc","content":["#,
    );
    page.push_str(&r#"{"type":"blockquote","content":["#.repeat(1000));
    page.push_str(&"]}".repeat(1000));
    page.push_str(
        r#"]}}},
      {"key":"ED-2","fields":{"summary":"Odd","description":{"type":7},"labels":null,"status":"?"}},
      {"key":"ED-3","fields":{"summary":"Usual","description":{"type":"doc","version":1,"content":[]}}}]}"#,
    );
    let (base, _rx) = mock_server(vec![ok(page.leak())]).await;
    let issues = cloud(&base).list_issues(&query(true, None), 50).await.unwrap();
    let keys: Vec<_> =
        issues.iter().map(|issue| (issue.key.as_str(), issue.description.as_deref())).collect();
    assert_eq!(keys, [("ED-1", None), ("ED-2", None), ("ED-3", None)]);
}

#[tokio::test]
async fn cloud_is_never_asked_for_everything_without_a_limit() {
    // Its documentation: an empty or unbounded query is a 400.
    let empty = r#"{"issues":[]}"#;
    let (base, mut rx) = mock_server(vec![ok(empty)]).await;
    cloud(&base).list_issues(&query(false, None), 50).await.unwrap();
    let body: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap().body).unwrap();
    assert_eq!(body["jql"], "project is not EMPTY");
    let (base, mut rx) = mock_server(vec![ok(empty)]).await;
    server(&base).list_issues(&query(false, None), 50).await.unwrap();
    assert!(rx.recv().await.unwrap().path.contains("jql=&"));
}

#[tokio::test]
async fn add_comment_rejects_empty_body() {
    let a = server("http://127.0.0.1:1");
    let err = a.add_comment("GUD-7", "   ").await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
}

// ---- 11. error normalization (token never leaks) ----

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
    let a = server(&base);

    let e = a.get_issue("GUD-1").await.unwrap_err();
    assert!(matches!(e, IntegrationsError::Auth { status: 401 }), "{e:?}");
    assert!(!e.to_string().contains("SECRETTOKEN"));

    let e = a.get_issue("GUD-2").await.unwrap_err();
    assert!(matches!(e, IntegrationsError::Auth { status: 403 }), "{e:?}");

    let e = a.get_issue("GUD-3").await.unwrap_err();
    assert!(matches!(e, IntegrationsError::RateLimited { reset: None }), "{e:?}");

    let e = a.get_issue("GUD-4").await.unwrap_err();
    assert!(matches!(e, IntegrationsError::NotFound { .. }), "{e:?}");
    assert!(e.to_string().contains("issue GUD-4"), "{e}");

    let e = a.get_issue("GUD-5").await.unwrap_err();
    assert!(matches!(e, IntegrationsError::BadResponse(_)), "{e:?}");

    let e = a.get_issue("GUD-6").await.unwrap_err();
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

// ---- trait object + provider id ----

#[tokio::test]
async fn adapter_is_usable_as_trait_object() {
    // The UI/CLI hold `Arc<dyn IssueTrackerAdapter>` — prove Send+Sync
    // boxing and the keyring target id.
    let (base, mut rx) =
        mock_server(vec![ok(r#"{"accountId":"5b10abc","displayName":"Mia","avatarUrls":{}}"#)]).await;
    let boxed: Box<dyn IssueTrackerAdapter> = Box::new(cloud(&base));
    assert_eq!(boxed.provider_id(), "jira");
    let u = boxed.whoami().await.unwrap();
    assert_eq!(u.login, "Mia");
    rx.recv().await.unwrap();
}

#[test]
fn constructors_reject_empty_inputs() {
    assert!(JiraAdapter::with_base_url("http://127.0.0.1:1", "").is_err());
    assert!(JiraAdapter::with_base_url("", TOKEN).is_err());
    assert!(JiraAdapter::with_base_url_cloud("http://127.0.0.1:1", EMAIL, "").is_err());
    // The seam constructors succeed (no network at construction).
    let _ = server("http://127.0.0.1:1");
    let _ = cloud("http://127.0.0.1:1");
}
