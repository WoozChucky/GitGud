//! Mock-server tests for the Codeberg (Forgejo) adapter. The answers are cut
//! down from what codeberg.org returns.

use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use gud_integrations::{
    CodebergAdapter, HostingAdapter, IntegrationsError, IssueState, MergeMethod, NewPullRequest, PrState,
    RepoRef, ReviewState,
};

const TOKEN: &str = "cb_SECRETTOKEN_do_not_leak";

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

fn adapter(base: &str) -> CodebergAdapter {
    CodebergAdapter::with_base_url(base, TOKEN).unwrap()
}

fn repo() -> RepoRef {
    RepoRef::new("owner", "repo")
}

const PULLS: &str = r#"[
  {"number":9,"title":"Merged","state":"closed","merged":true,"draft":false,"user":{"login":"ann","avatar_url":"https://a/x"},
   "head":{"label":"fix/bug","ref":"refs/pull/9/head"},"base":{"label":"main","ref":"main"},
   "created_at":"2026-01-01T00:00:00+01:00","updated_at":"2026-01-02T00:00:00+01:00","html_url":"https://codeberg.org/owner/repo/pulls/9",
   "labels":[{"id":1,"name":"bug","color":"ee0701"}]},
  {"number":8,"title":"Dropped","state":"closed","merged":false,"user":null,
   "head":{"label":"x","ref":"x"},"base":{"label":"main","ref":"main"},
   "created_at":"","updated_at":"","html_url":"","labels":null}
]"#;

#[tokio::test]
async fn whoami_sends_the_token_the_forgejo_way() {
    let (base, mut rx) = mock_server(vec![ok(r#"{"login":"ann","avatar_url":"https://a/x"}"#)]).await;
    assert_eq!(adapter(&base).whoami().await.unwrap().login, "ann");
    let request = rx.recv().await.unwrap();
    assert_eq!(request.path, "/user");
    assert_eq!(header(&request, "authorization"), format!("token {TOKEN}"));
}

#[tokio::test]
async fn closed_pulls_are_told_apart_from_merged_ones() {
    let (base, mut rx) = mock_server(vec![ok(PULLS), ok(PULLS)]).await;
    let merged = adapter(&base).list_prs(&repo(), PrState::Merged, 50).await.unwrap();
    assert_eq!(merged.iter().map(|p| p.number).collect::<Vec<_>>(), [9]);
    // The branch is gone, so only the label still has its name.
    assert_eq!((merged[0].source_branch.as_str(), merged[0].target_branch.as_str()), ("fix/bug", "main"));
    assert_eq!(merged[0].labels[0].color, "ee0701");
    let path = rx.recv().await.unwrap().path;
    assert!(path.starts_with("/repos/owner/repo/pulls?state=closed"), "{path}");
    let closed = adapter(&base).list_prs(&repo(), PrState::Closed, 50).await.unwrap();
    assert_eq!((closed.len(), closed[0].number, closed[0].author.login.as_str()), (1, 8, "ghost"));
}

#[tokio::test]
async fn lists_go_on_past_the_page_limit_of_the_server() {
    let issue = |n: usize| {
        format!(
            r#"{{"number":{n},"title":"t","state":"open","user":null,"created_at":"","updated_at":"","html_url":"","labels":[]}}"#
        )
    };
    let page = |range: std::ops::Range<usize>| -> &'static str {
        Box::leak(format!("[{}]", range.map(issue).collect::<Vec<_>>().join(",")).into_boxed_str())
    };
    let (base, mut rx) = mock_server(vec![
        ok(page(0..50)),
        ok(page(50..70)),
        ok(page(0..50)),
        ("504 Gateway Timeout", "", vec![]),
    ])
    .await;
    let issues = adapter(&base).list_issues(&repo(), IssueState::Open, 100).await.unwrap();
    assert_eq!(issues.len(), 70);
    // A page that fails does not take the earlier ones with it.
    assert_eq!(adapter(&base).list_issues(&repo(), IssueState::Open, 100).await.unwrap().len(), 50);
    let first = rx.recv().await.unwrap().path;
    assert!(first.contains("type=issues") && first.ends_with("limit=50&page=1"), "{first}");
    assert!(rx.recv().await.unwrap().path.ends_with("page=2"));
}

#[tokio::test]
async fn merge_names_the_method_and_accepts_an_empty_answer() {
    let (base, mut rx) =
        mock_server(vec![ok(""), ("405 Method Not Allowed", "{}", vec![]), ("409 Conflict", "{}", vec![])])
            .await;
    let a = adapter(&base);
    a.merge_pr(&repo(), 9, MergeMethod::Squash, None).await.unwrap();
    let request = rx.recv().await.unwrap();
    assert_eq!((request.method.as_str(), request.path.as_str()), ("POST", "/repos/owner/repo/pulls/9/merge"));
    assert_eq!(request.body, r#"{"Do":"squash"}"#);
    for _ in 0..2 {
        let error = a.merge_pr(&repo(), 9, MergeMethod::Merge, None).await.unwrap_err();
        assert!(matches!(error, IntegrationsError::NotMergeable), "{error:?}");
    }
}

#[tokio::test]
async fn reviews_map_both_ways_and_requests_are_not_reviews() {
    let (base, mut rx) = mock_server(vec![
        ok(r#"[{"id":1,"body":"","state":"REQUEST_REVIEW","submitted_at":"2026-01-01T00:00:00Z","user":{"login":"bob"}},
               {"id":2,"body":"no","state":"REQUEST_CHANGES","submitted_at":"2026-01-01T00:00:00Z","user":{"login":"bob"}}]"#),
        ok("[]"),
        ok(r#"{"id":3,"body":"","state":"APPROVED","submitted_at":"2026-01-01T00:00:00Z","user":{"login":"ann"}}"#),
    ])
    .await;
    let a = adapter(&base);
    let reviews = a.list_reviews(&repo(), 9).await.unwrap();
    assert_eq!(reviews.iter().map(|r| r.state).collect::<Vec<_>>(), [ReviewState::ChangesRequested]);
    rx.recv().await.unwrap();
    rx.recv().await.unwrap();
    assert_eq!(
        a.submit_review(&repo(), 9, ReviewState::Approved, "", None).await.unwrap().state,
        ReviewState::Approved
    );
    assert!(rx.recv().await.unwrap().body.contains(r#""event":"APPROVED""#));
}

#[tokio::test]
async fn comments_and_errors() {
    let (base, mut rx) = mock_server(vec![
        ok(r#"[{"id":5,"body":"hi","created_at":"2026-01-01T00:00:00Z","user":{"login":"bob"}}]"#),
        ok("[]"),
        ok(r#"{"id":6,"body":"yo","created_at":"2026-01-01T00:00:00Z","user":{"login":"ann"}}"#),
        ("401 Unauthorized", "{}", vec![]),
        ("403 Forbidden", "{}", vec![]),
        ("404 Not Found", "{}", vec![]),
        ("500 Internal Server Error", "broken", vec![]),
    ])
    .await;
    let a = adapter(&base);
    assert_eq!(a.list_comments(&repo(), 7).await.unwrap().comments[0].body, "hi");
    assert_eq!(rx.recv().await.unwrap().path, "/repos/owner/repo/issues/7/comments?limit=50&page=1");
    assert_eq!(a.add_comment(&repo(), 7, "yo").await.unwrap().id, "6");
    let mut errors = Vec::new();
    for _ in 0..4 {
        errors.push(a.get_pr(&repo(), 1).await.unwrap_err());
    }
    assert!(
        matches!(
            errors[..],
            [
                IntegrationsError::Auth { status: 401 },
                IntegrationsError::Auth { status: 403 },
                IntegrationsError::NotFound { .. },
                IntegrationsError::Http { status: 500, .. }
            ]
        ),
        "{errors:?}"
    );
    assert!(errors.iter().all(|e| !e.to_string().contains(TOKEN)));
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

const CREATED: &str = r#"{"number":7,"title":"WIP: Fix a","state":"open","draft":true,"user":null,"head":{"ref":"fix/a"},"base":{"ref":"main"},"created_at":"","updated_at":"","html_url":"https://codeberg.org/owner/repo/pulls/7","labels":null}"#;

#[tokio::test]
async fn create_pr() {
    let (base, mut rx) = mock_server(vec![("201 Created", CREATED, vec![])]).await;
    let a = adapter(&base);
    let pr = a.create_pr(&repo(), &new_pull(repo())).await.unwrap();
    assert_eq!((pr.number, pr.source_branch.as_str(), pr.target_branch.as_str()), (7, "fix/a", "main"));
    let r = rx.recv().await.unwrap();
    assert_eq!((r.method.as_str(), r.path.as_str()), ("POST", "/repos/owner/repo/pulls"));
    let sent: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(sent, serde_json::json!({"title":"WIP: Fix a","body":"Because","head":"fix/a","base":"main"}));
}

#[tokio::test]
async fn create_pr_from_a_fork() {
    let (base, mut rx) = mock_server(vec![("201 Created", CREATED, vec![])]).await;
    let a = adapter(&base);
    a.create_pr(&repo(), &new_pull(RepoRef::new("me", "fork"))).await.unwrap();
    assert!(rx.recv().await.unwrap().body.contains("\"head\":\"me:fix/a\""));
}

#[tokio::test]
async fn repo_info_and_branches() {
    let (base, mut rx) = mock_server(vec![
        ok(r#"{"default_branch":"main","parent":null}"#),
        ok(r#"[{"name":"main"},{"name":"fix/a"}]"#),
    ])
    .await;
    let a = adapter(&base);
    let info = a.repo_info(&repo()).await.unwrap();
    assert_eq!(info.default_branch.as_deref(), Some("main"));
    assert_eq!(info.parent, None);
    assert_eq!(a.list_branches(&repo()).await.unwrap(), ["main", "fix/a"]);
    assert_eq!(rx.recv().await.unwrap().path, "/repos/owner/repo");
    assert_eq!(rx.recv().await.unwrap().path, "/repos/owner/repo/branches?limit=50&page=1");
}

/// It says 409 to a conflict too.
#[tokio::test]
async fn only_the_commits_that_were_seen_are_merged_and_reviewed() {
    let now = r#"{"number":9,"title":"T","state":"open","user":null,"head":{"ref":"x","sha":"abc"},"base":{"ref":"main"},"created_at":"","updated_at":"","html_url":"","labels":null}"#;
    let conflict = || ("409 Conflict", "{}", vec![]);
    let (base, mut rx) = mock_server(vec![
        conflict(),
        ok(now),
        conflict(),
        ok(now),
        ok(r#"{"id":3,"body":"","state":"APPROVED","submitted_at":"","user":{"login":"ann"}}"#),
    ])
    .await;
    let a = adapter(&base);
    let error = a.merge_pr(&repo(), 9, MergeMethod::Merge, Some("before")).await.unwrap_err();
    assert!(matches!(error, IntegrationsError::NewCommits), "{error:?}");
    assert!(rx.recv().await.unwrap().body.contains(r#""head_commit_id":"before""#));
    rx.recv().await.unwrap();
    let error = a.merge_pr(&repo(), 9, MergeMethod::Merge, Some("abc")).await.unwrap_err();
    assert!(matches!(error, IntegrationsError::NotMergeable), "{error:?}");
    rx.recv().await.unwrap();
    rx.recv().await.unwrap();
    a.submit_review(&repo(), 9, ReviewState::Approved, "", Some("abc")).await.unwrap();
    assert!(rx.recv().await.unwrap().body.contains(r#""commit_id":"abc""#));
}

/// So many comments, and how many there are.
fn some_comments(ids: std::ops::RangeInclusive<u32>, total: &'static str) -> Canned {
    let one = |id| format!(r#"{{"id":{id},"body":"","created_at":"","user":{{"login":"ann"}}}}"#);
    let page = format!("[{}]", ids.map(one).collect::<Vec<_>>().join(","));
    ("200 OK", page.leak(), vec![("X-Total-Count", total)])
}

#[tokio::test]
async fn all_pages_of_a_discussion_are_read_and_of_a_very_long_one_the_end() {
    let mut pages = vec![some_comments(1..=50, "70"), some_comments(51..=70, "70"), ok("[]")];
    // It gives them all at once, whatever page is asked for.
    pages.extend([some_comments(1..=130, "130"), some_comments(1..=130, "130")]);
    pages.push(some_comments(1..=50, "710"));
    pages.extend((4..14).map(|page| some_comments(page * 50 + 1..=page * 50 + 50, "710")));
    pages.extend([some_comments(701..=710, "710"), ok("[]")]);
    pages.extend([some_comments(1..=50, "70"), ("504 Gateway Timeout", "", vec![])]);
    let (base, mut rx) = mock_server(pages).await;
    let a = adapter(&base);
    for (requests, count, first, last, has_more) in
        [(3, 70, "1", "70", false), (2, 130, "1", "130", false), (13, 500, "211", "710", true)]
    {
        let all = a.list_comments(&repo(), 7).await.unwrap();
        assert_eq!((all.comments.len(), all.has_more), (count, has_more));
        let ends = [&all.comments[0], all.comments.last().unwrap()].map(|comment| comment.id.as_str());
        assert_eq!(ends, [first, last]);
        for _ in 0..requests {
            let path = rx.recv().await.unwrap().path;
            assert!(path.starts_with("/repos/owner/repo/issues/7/comments?limit=50&page="), "{path}");
        }
    }
    assert!(a.list_comments(&repo(), 7).await.is_err(), "a part is not the whole");
}

/// The end is where the pages end, whatever the total says and however few a
/// server puts on a page.
#[tokio::test]
async fn the_end_of_a_discussion_is_found_without_a_good_total() {
    let two = |total| vec![some_comments(1..=50, total), some_comments(51..=70, total), ok("[]")];
    let mut none = two("0");
    none.iter_mut().for_each(|page| page.2.clear());
    let small = |total| (0..3).map(move |at| some_comments(at * 30 + 1..=(at * 30 + 30).min(70), total));
    for (name, pages, count) in [
        ("none", none, 70),
        ("not a number", two("many"), 70),
        ("too small", two("50"), 70),
        ("nothing", two("0"), 70),
        ("too large", [vec![some_comments(1..=50, "9000"), ok("[]")], two("9000").split_off(1)].concat(), 70),
        ("30 a page", small("70").chain([ok("[]")]).collect(), 70),
        ("30 a page and too small", small("30").chain([ok("[]")]).collect(), 70),
        // Jumps to the fifth of what are said to be 15, and there are only 6.
        (
            "a bit too large",
            [0, 4, 5, 6, 3, 2, 1]
                .into_iter()
                .map(|at| if at == 6 { ok("[]") } else { some_comments(at * 50 + 1..=at * 50 + 50, "750") })
                .collect(),
            300,
        ),
    ] {
        let (base, _rx) = mock_server(pages).await;
        let all = adapter(&base).list_comments(&repo(), 7).await.expect(name);
        assert_eq!((all.comments.len(), all.has_more), (count, false), "{name}");
        let ids: Vec<usize> = all.comments.iter().map(|comment| comment.id.parse().unwrap()).collect();
        assert_eq!(ids, Vec::from_iter(1..=count), "{name}");
    }
}
