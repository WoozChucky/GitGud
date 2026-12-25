//! GitHub adapter — REST API v3 with bearer-token (PAT) auth.
//!
//! PAT-first is the v1 path: no app registration, no OAuth
//! dance; fine-grained or classic tokens both work as `Authorization:
//! Bearer`. `with_base_url` covers GitHub Enterprise and doubles as the
//! seam for hermetic mock-server tests. The caller owns the async
//! runtime; this crate never spawns or blocks on one.

use std::time::Duration;

use reqwest::header::HeaderMap;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::adapter::{HostingAdapter, MAX_BRANCHES};
use crate::error::{snippet, IntegrationsError};
use crate::models::{
    AccountRepo, Comment, Discussion, Issue, IssueState, Label, MergeMethod, NewPullRequest, PrStack,
    PrState, PullRequest, RepoInfo, RepoRef, Review, ReviewState, UserRef,
};
use crate::paging::{last_page, newest_pages};

/// GitHub's current REST API version header (stable since 2022-11-28).
const API_VERSION: &str = "2022-11-28";

/// GitHub rejects requests without a User-Agent.
const USER_AGENT: &str = "GitGud";

/// Where the interface of github.com is.
pub const API: &str = "https://api.github.com";

/// 30s: api.github.com is fast; slow enough for GHE over VPN.
const TIMEOUT: Duration = Duration::from_secs(30);

/// GitHub REST page cap per request.
const MAX_PER_PAGE: u64 = 100;

/// Percent-encode a query component (RFC3986 unreserved set kept).
/// Branch names may legally contain `%` — a raw `%41`-looking name would
/// otherwise corrupt the query — and stack lookups send `:` / `/` inside
/// values. Neutral for the existing constant values
/// (`open`, `100`, `updated`, …), so recorded mock paths stay unchanged.
fn qv(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub struct GitHubAdapter {
    base_url: String,
    token: String,
    client: reqwest::Client,
}

impl GitHubAdapter {
    /// Adapter for github.com with the given PAT.
    pub fn new(token: impl Into<String>) -> Result<Self, IntegrationsError> {
        Self::with_base_url(API, token)
    }

    /// Adapter for an arbitrary REST root (GitHub Enterprise, or a local
    /// mock server in tests). Trailing slash optional.
    pub fn with_base_url(
        base_url: impl Into<String>,
        token: impl Into<String>,
    ) -> Result<Self, IntegrationsError> {
        let base_url = base_url.into();
        let token = token.into();
        if base_url.trim().is_empty() {
            return Err(IntegrationsError::Config("base_url is empty".into()));
        }
        if token.trim().is_empty() {
            return Err(IntegrationsError::Config("GitHub token is empty".into()));
        }
        let client = crate::http::client(TIMEOUT)?;
        Ok(Self { base_url, token, client })
    }

    fn repo_path(repo: &RepoRef) -> String {
        format!("/repos/{}", repo.full_name())
    }

    /// Send one API request; the caller interprets the response (shared
    /// by `call` and merge_pr's 405 handling).
    async fn dispatch(
        &self,
        method: reqwest::Method,
        url: String,
        body: Option<Value>,
    ) -> Result<reqwest::Response, IntegrationsError> {
        let mut req = self
            .client
            .request(method, &url)
            .bearer_auth(&self.token)
            .header("User-Agent", USER_AGENT)
            .header("X-GitHub-Api-Version", API_VERSION);
        if let Some(body) = body {
            req = req.json(&body);
        }
        Ok(req.send().await?)
    }

    fn build_url(&self, path: &str, query: &[(String, String)]) -> String {
        let mut url = format!("{}{}", self.base_url.trim_end_matches('/'), path);
        if !query.is_empty() {
            url.push('?');
            let pairs: Vec<String> = query.iter().map(|(k, v)| format!("{}={}", qv(k), qv(v))).collect();
            url.push_str(&pairs.join("&"));
        }
        url
    }

    /// The newest of a list that comes with the oldest first and in no other
    /// order, and whether there are older ones. When one page fails all of it
    /// does: a part must not pass for the whole.
    async fn newest<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        what: &str,
    ) -> Result<(Vec<T>, bool), IntegrationsError> {
        let query =
            |page: u64| [("per_page", MAX_PER_PAGE), ("page", page)].map(|(k, v)| (k.into(), v.to_string()));
        let read = |page: Value| -> Result<Vec<T>, IntegrationsError> {
            serde_json::from_value(page).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))
        };
        let (headers, first) = self.answer(reqwest::Method::GET, path, &query(1), None, what).await?;
        let (pages, has_older) = newest_pages(last_page(&headers).unwrap_or(1), MAX_PER_PAGE as usize);
        let mut found = if has_older { Vec::new() } else { read(first)? };
        for page in pages {
            found.extend(read(self.call(reqwest::Method::GET, path, &query(page), None, what).await?)?);
        }
        Ok((found, has_older))
    }

    /// Request + error normalization + JSON parse. `what` names the
    /// resource for NotFound/BadResponse messages.
    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &[(String, String)],
        body: Option<Value>,
        what: &str,
    ) -> Result<Value, IntegrationsError> {
        Ok(self.answer(method, path, query, body, what).await?.1)
    }

    /// The same with the headers of the answer.
    async fn answer(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &[(String, String)],
        body: Option<Value>,
        what: &str,
    ) -> Result<(HeaderMap, Value), IntegrationsError> {
        let url = self.build_url(path, query);
        let resp = self.dispatch(method, url, body).await?;
        let status = resp.status();
        let headers = resp.headers().clone();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(map_error(status.as_u16(), &headers, &text, what));
        }
        let answer = serde_json::from_str(&text)
            .map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}: {}", snippet(&text))))?;
        Ok((headers, answer))
    }

    /// The most recently updated entries of a repository's `issues` or
    /// `pullRequests` in one state, shaped like the REST answers.
    ///
    /// REST cannot ask for these: its issues come mixed with pull requests
    /// and its closed pull requests with merged ones, so in a busy repository
    /// a whole page may hold nothing of the wanted kind.
    async fn list_in_state<T: serde::de::DeserializeOwned>(
        &self,
        repo: &RepoRef,
        connection: &str,
        state: &str,
        extra: &str,
        limit: usize,
        what: &str,
    ) -> Result<Vec<T>, IntegrationsError> {
        let query = format!(
            "query($owner: String!, $name: String!, $first: Int!) {{ repository(owner: $owner, name: $name) {{ \
             list: {connection}(states: [{state}], first: $first, orderBy: {{field: UPDATED_AT, direction: DESC}}) {{ nodes {{ \
             number title state body created_at: createdAt updated_at: updatedAt html_url: url \
             user: author {{ __typename login avatar_url: avatarUrl }} labels(first: 20) {{ nodes {{ name color }} }} {extra} }} }} }} }}"
        );
        let variables =
            json!({ "owner": repo.owner, "name": repo.name, "first": limit.clamp(1, MAX_PER_PAGE as usize) });
        // GitHub Enterprise: `/api/v3` for REST, `/api/graphql` for this.
        let root = self.base_url.trim_end_matches('/');
        let url = format!("{}/graphql", root.strip_suffix("/v3").unwrap_or(root));
        let resp = self
            .dispatch(reqwest::Method::POST, url, Some(json!({ "query": query, "variables": variables })))
            .await?;
        let (status, headers) = (resp.status(), resp.headers().clone());
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(map_error(status.as_u16(), &headers, &text, what));
        }
        let bad = |e: String| IntegrationsError::BadResponse(format!("{what}: {e}"));
        let mut answer: Value = serde_json::from_str(&text).map_err(|e| bad(e.to_string()))?;
        let Value::Array(nodes) = answer["data"]["repository"]["list"]["nodes"].take() else {
            // Failures arrive with status 200.
            let error = &answer["errors"][0];
            return Err(match error["type"].as_str() {
                Some("NOT_FOUND") => IntegrationsError::NotFound { what: what.to_string() },
                Some("FORBIDDEN" | "INSUFFICIENT_SCOPES") => IntegrationsError::Auth { status: 403 },
                Some("RATE_LIMITED" | "RATE_LIMIT") => IntegrationsError::RateLimited { reset: None },
                _ => bad(error["message"].as_str().unwrap_or("no answer").to_string()),
            });
        };
        nodes
            .into_iter()
            .filter(|node| !node.is_null())
            .map(|mut node| {
                for list in ["labels", "assignees"] {
                    node[list] = match node[list]["nodes"].take() {
                        Value::Array(items) => Value::Array(items),
                        _ => json!([]),
                    };
                }
                node["state"] = json!(if node["state"] == "OPEN" { "open" } else { "closed" });
                if node["user"]["__typename"] == "Bot" {
                    let login = format!("{}[bot]", node["user"]["login"].as_str().unwrap_or_default());
                    node["user"]["login"] = json!(login);
                }
                serde_json::from_value(node).map_err(|e| bad(e.to_string()))
            })
            .collect()
    }
}

/// Status → `IntegrationsError` (normalization layer).
fn map_error(status: u16, headers: &reqwest::header::HeaderMap, body: &str, what: &str) -> IntegrationsError {
    let reset = || headers.get("x-ratelimit-reset").and_then(|v| v.to_str().ok()).map(str::to_string);
    match status {
        401 => IntegrationsError::Auth { status },
        403 => {
            // GitHub signals rate limits with the header; a bare 403 is
            // usually insufficient scopes for the token.
            let limited = headers.get("x-ratelimit-remaining").and_then(|v| v.to_str().ok()) == Some("0");
            if limited {
                IntegrationsError::RateLimited { reset: reset() }
            } else {
                IntegrationsError::Auth { status }
            }
        }
        429 => IntegrationsError::RateLimited { reset: reset() },
        404 => IntegrationsError::NotFound { what: what.to_string() },
        _ => IntegrationsError::Http { status, body: snippet(body) },
    }
}

// ---- GitHub wire shapes (subset of REST v3) ----

#[derive(Debug, Deserialize)]
struct GhUser {
    login: String,
    avatar_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GhLabel {
    name: String,
    #[serde(default)]
    color: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GhRef {
    #[serde(rename = "ref")]
    name: String,
    #[serde(default)]
    sha: Option<String>,
    /// Owner of the branch — forks carry their own. The stack's parent
    /// lookup needs it for the `owner:branch` head filter.
    #[serde(default)]
    user: Option<GhUser>,
}

#[derive(Debug, Deserialize)]
struct GhName {
    name: String,
}

#[derive(Debug, Deserialize)]
struct GhPr {
    number: u64,
    title: String,
    state: String,
    user: Option<GhUser>,
    head: GhRef,
    base: GhRef,
    #[serde(default)]
    draft: bool,
    created_at: String,
    updated_at: String,
    html_url: String,
    #[serde(default)]
    labels: Vec<GhLabel>,
    /// Present when the PR was merged (GitHub reports state=closed for
    /// both merged and closed-unmerged).
    merged_at: Option<String>,
    #[serde(default)]
    body: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GhIssue {
    number: u64,
    title: String,
    state: String,
    user: Option<GhUser>,
    created_at: String,
    updated_at: String,
    html_url: String,
    #[serde(default)]
    labels: Vec<GhLabel>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assignees: Vec<GhUser>,
}

#[derive(Debug, Deserialize)]
struct GhComment {
    id: u64,
    body: String,
    created_at: String,
    user: Option<GhUser>,
}

#[derive(Debug, Deserialize)]
struct GhReview {
    id: u64,
    /// Nullable on the wire (pending reviews may carry none).
    #[serde(default)]
    body: Option<String>,
    /// SCREAMING_SNAKE wire state; mapped defensively (unknown → commented).
    state: String,
    /// Absent while a review is still pending.
    #[serde(default)]
    submitted_at: Option<String>,
    user: Option<GhUser>,
}

#[derive(Debug, Serialize)]
struct CommentBody<'a> {
    body: &'a str,
}

#[derive(Debug, Serialize)]
struct ReviewBody<'a> {
    event: &'static str,
    body: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    commit_id: Option<&'a str>,
}

fn user_ref(user: Option<GhUser>) -> UserRef {
    user.map(|u| UserRef { login: u.login, avatar_url: u.avatar_url })
        // Deleted/spam accounts: GitHub substitutes "ghost".
        .unwrap_or_else(|| UserRef { login: "ghost".into(), avatar_url: None })
}

fn labels_ref(labels: Vec<GhLabel>) -> Vec<Label> {
    labels.into_iter().map(|l| Label { name: l.name, color: l.color.unwrap_or_default() }).collect()
}

fn pr_from_gh(pr: GhPr) -> PullRequest {
    let state = match (pr.state.as_str(), pr.merged_at.as_deref()) {
        ("closed", Some(_)) => PrState::Merged,
        ("closed", None) => PrState::Closed,
        _ => PrState::Open,
    };
    PullRequest {
        number: pr.number,
        title: pr.title,
        state,
        author: user_ref(pr.user),
        source_branch: pr.head.name,
        target_branch: pr.base.name,
        draft: pr.draft,
        created_at: pr.created_at,
        updated_at: pr.updated_at,
        url: pr.html_url,
        labels: labels_ref(pr.labels),
        body: pr.body.unwrap_or_default(),
        head_commit: pr.head.sha,
    }
}

fn issue_from_gh(issue: GhIssue) -> Issue {
    Issue {
        number: issue.number,
        title: issue.title,
        state: if issue.state == "open" { IssueState::Open } else { IssueState::Closed },
        status: None,
        kind: None,
        author: user_ref(issue.user),
        assignees: issue.assignees.into_iter().map(|user| user_ref(Some(user))).collect(),
        body: issue.body.unwrap_or_default(),
        created_at: issue.created_at,
        updated_at: issue.updated_at,
        url: issue.html_url,
        labels: labels_ref(issue.labels),
    }
}

fn comment_from_gh(c: GhComment) -> Comment {
    Comment { id: c.id.to_string(), author: user_ref(c.user), body: c.body, created_at: c.created_at }
}

/// Unified state → the three POST-event GitHub accepts (dismissals and
/// pending drafts are not user-submittable events).
fn review_event_wire(state: ReviewState) -> &'static str {
    match state {
        ReviewState::Approved => "APPROVE",
        ReviewState::ChangesRequested => "REQUEST_CHANGES",
        _ => "COMMENT",
    }
}

/// Wire state → unified. Defensive: anything unrecognized (a future
/// GitHub state, an Enterprise variant) reads as a plain comment rather
/// than breaking the list.
fn review_state_from_wire(s: &str) -> ReviewState {
    match s {
        "APPROVED" => ReviewState::Approved,
        "CHANGES_REQUESTED" => ReviewState::ChangesRequested,
        "DISMISSED" => ReviewState::Dismissed,
        "PENDING" => ReviewState::Pending,
        _ => ReviewState::Commented,
    }
}

fn review_from_gh(r: GhReview) -> Review {
    Review {
        id: r.id,
        author: user_ref(r.user),
        state: review_state_from_wire(&r.state),
        body: r.body.unwrap_or_default(),
        submitted_at: r.submitted_at.unwrap_or_default(),
    }
}

#[async_trait::async_trait]
impl HostingAdapter for GitHubAdapter {
    fn provider_id(&self) -> &'static str {
        "github"
    }

    async fn whoami(&self) -> Result<UserRef, IntegrationsError> {
        let v = self.call(reqwest::Method::GET, "/user", &[], None, "user").await?;
        let login = v
            .get("login")
            .and_then(Value::as_str)
            .ok_or_else(|| IntegrationsError::BadResponse("/user without login".into()))?;
        Ok(UserRef {
            login: login.to_string(),
            avatar_url: v.get("avatar_url").and_then(Value::as_str).map(str::to_string),
        })
    }

    async fn list_account_repos(&self, limit: usize) -> Result<Vec<AccountRepo>, IntegrationsError> {
        let mut out = Vec::new();
        for page in 1.. {
            let query = vec![
                ("sort".into(), "pushed".into()),
                ("per_page".into(), MAX_PER_PAGE.to_string()),
                ("page".into(), page.to_string()),
            ];
            let v = self.call(reqwest::Method::GET, "/user/repos", &query, None, "repositories").await?;
            let repos: Vec<AccountRepo> = serde_json::from_value(v)
                .map_err(|e| IntegrationsError::BadResponse(format!("repositories: {e}")))?;
            let last = repos.len() < MAX_PER_PAGE as usize;
            out.extend(repos);
            if last || out.len() >= limit {
                break;
            }
        }
        out.truncate(limit);
        Ok(out)
    }

    async fn list_prs(
        &self,
        repo: &RepoRef,
        state: PrState,
        limit: usize,
    ) -> Result<Vec<PullRequest>, IntegrationsError> {
        let what = format!("pull requests for {}", repo.full_name());
        if state != PrState::Open {
            let name = if state == PrState::Merged { "MERGED" } else { "CLOSED" };
            let extra = "draft: isDraft merged_at: mergedAt head_name: headRefName base_name: baseRefName";
            let prs: Vec<Value> = self.list_in_state(repo, "pullRequests", name, extra, limit, &what).await?;
            return prs
                .into_iter()
                .map(|mut pr| {
                    // The branches themselves may be deleted by now.
                    pr["head"] = json!({ "ref": pr["head_name"].take() });
                    pr["base"] = json!({ "ref": pr["base_name"].take() });
                    let pr = serde_json::from_value(pr)
                        .map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
                    Ok(pr_from_gh(pr))
                })
                .collect();
        }
        let query = vec![
            ("state".into(), "open".into()),
            ("per_page".into(), limit.min(MAX_PER_PAGE as usize).to_string()),
            ("sort".into(), "updated".into()),
            ("direction".into(), "desc".into()),
        ];
        let path = format!("{}/pulls", Self::repo_path(repo));
        let v = self.call(reqwest::Method::GET, &path, &query, None, &what).await?;
        let prs: Vec<GhPr> =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(prs.into_iter().map(pr_from_gh).collect())
    }

    async fn get_pr(&self, repo: &RepoRef, number: u64) -> Result<PullRequest, IntegrationsError> {
        let what = format!("pull request #{} of {}", number, repo.full_name());
        let path = format!("{}/pulls/{}", Self::repo_path(repo), number);
        let v = self.call(reqwest::Method::GET, &path, &[], None, &what).await?;
        let pr: GhPr =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(pr_from_gh(pr))
    }

    async fn repo_info(&self, repo: &RepoRef) -> Result<RepoInfo, IntegrationsError> {
        let v = self.call(reqwest::Method::GET, &Self::repo_path(repo), &[], None, &repo.full_name()).await?;
        Ok(RepoInfo {
            default_branch: v["default_branch"].as_str().map(String::from),
            parent: v["parent"]["full_name"].as_str().and_then(RepoRef::parse),
        })
    }

    async fn list_branches(&self, repo: &RepoRef) -> Result<Vec<String>, IntegrationsError> {
        let what = format!("branches of {}", repo.full_name());
        let mut names = Vec::new();
        for page in 1..=MAX_BRANCHES / 100 {
            let query = [("per_page".to_string(), "100".to_string()), ("page".to_string(), page.to_string())];
            let v = self
                .call(
                    reqwest::Method::GET,
                    &format!("{}/branches", Self::repo_path(repo)),
                    &query,
                    None,
                    &what,
                )
                .await?;
            let found: Vec<GhName> = serde_json::from_value(v)
                .map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
            let last = found.len() < 100;
            names.extend(found.into_iter().map(|branch| branch.name));
            if last {
                break;
            }
        }
        Ok(names)
    }

    async fn create_pr(&self, repo: &RepoRef, pr: &NewPullRequest) -> Result<PullRequest, IntegrationsError> {
        let what = format!("new pull request in {}", repo.full_name());
        let mut body = json!({
            "title": pr.title, "body": pr.body, "head": pr.head, "base": pr.base, "draft": pr.draft,
        });
        if pr.head_repo != *repo {
            body["head"] = json!(format!("{}:{}", pr.head_repo.owner, pr.head));
            // The owner alone does not tell two repositories of one owner apart.
            if pr.head_repo.owner == repo.owner {
                body["head_repo"] = json!(pr.head_repo.name);
            }
        }
        let path = format!("{}/pulls", Self::repo_path(repo));
        let v = self.call(reqwest::Method::POST, &path, &[], Some(body), &what).await?;
        let pr: GhPr =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(pr_from_gh(pr))
    }

    async fn merge_pr(
        &self,
        repo: &RepoRef,
        number: u64,
        method: MergeMethod,
        seen: Option<&str>,
    ) -> Result<(), IntegrationsError> {
        let what = format!("merge of pull request #{} of {}", number, repo.full_name());
        let path = format!("{}/pulls/{}/merge", Self::repo_path(repo), number);
        let url = self.build_url(&path, &[]);
        let mut body = json!({ "merge_method": method.wire() });
        if let Some(seen) = seen {
            body["sha"] = seen.into();
        }
        let resp = self.dispatch(reqwest::Method::PUT, url, Some(body)).await?;
        let status = resp.status();
        if seen.is_some() && status.as_u16() == 409 {
            return Err(IntegrationsError::NewCommits);
        }
        // GitHub answers 405 when the PR cannot be merged (conflicts,
        // checks, already merged) — a distinct variant for the UI.
        if status.as_u16() == 405 {
            return Err(IntegrationsError::NotMergeable);
        }
        let headers = resp.headers().clone();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(map_error(status.as_u16(), &headers, &text, &what));
        }
        Ok(())
    }

    async fn list_issues(
        &self,
        repo: &RepoRef,
        state: IssueState,
        limit: usize,
    ) -> Result<Vec<Issue>, IntegrationsError> {
        let what = format!("issues for {}", repo.full_name());
        let name = if state == IssueState::Open { "OPEN" } else { "CLOSED" };
        let extra = "assignees(first: 10) { nodes { login avatar_url: avatarUrl } }";
        let issues: Vec<GhIssue> = self.list_in_state(repo, "issues", name, extra, limit, &what).await?;
        Ok(issues.into_iter().map(issue_from_gh).collect())
    }

    async fn add_comment(
        &self,
        repo: &RepoRef,
        number: u64,
        body: &str,
    ) -> Result<Comment, IntegrationsError> {
        let what = format!("comment on #{} of {}", number, repo.full_name());
        let path = format!("{}/issues/{}/comments", Self::repo_path(repo), number);
        let v = self
            .call(
                reqwest::Method::POST,
                &path,
                &[],
                Some(serde_json::to_value(CommentBody { body }).expect("serialize body")),
                &what,
            )
            .await?;
        let c: GhComment =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(comment_from_gh(c))
    }

    async fn list_comments(&self, repo: &RepoRef, number: u64) -> Result<Discussion, IntegrationsError> {
        let what = format!("comments on #{} of {}", number, repo.full_name());
        let path = format!("{}/issues/{}/comments", Self::repo_path(repo), number);
        let (comments, has_older) = self.newest::<GhComment>(&path, &what).await?;
        Ok(Discussion::newest(comments.into_iter().map(comment_from_gh).collect(), has_older))
    }

    async fn list_reviews(&self, repo: &RepoRef, number: u64) -> Result<Vec<Review>, IntegrationsError> {
        let what = format!("reviews on #{} of {}", number, repo.full_name());
        let path = format!("{}/pulls/{}/reviews", Self::repo_path(repo), number);
        let (reviews, _) = self.newest::<GhReview>(&path, &what).await?;
        Ok(reviews.into_iter().map(review_from_gh).collect())
    }

    async fn submit_review(
        &self,
        repo: &RepoRef,
        number: u64,
        state: ReviewState,
        body: &str,
        seen: Option<&str>,
    ) -> Result<Review, IntegrationsError> {
        let what = format!("review on #{} of {}", number, repo.full_name());
        let path = format!("{}/pulls/{}/reviews", Self::repo_path(repo), number);
        let payload = ReviewBody { event: review_event_wire(state), body, commit_id: seen };
        let v = self
            .call(
                reqwest::Method::POST,
                &path,
                &[],
                Some(serde_json::to_value(payload).expect("serialize review body")),
                &what,
            )
            .await?;
        let r: GhReview =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(review_from_gh(r))
    }

    /// Stack membership from branch topology: the parent is the
    /// PR whose head is this PR's base (searched under the anchor's head
    /// owner — forks carry their own), the children are the PRs whose
    /// base is this PR's head. `state=all` both ways: in a stack the
    /// parent is often already merged.
    async fn pr_stack(&self, repo: &RepoRef, number: u64) -> Result<PrStack, IntegrationsError> {
        let what = format!("stack of pull request #{} of {}", number, repo.full_name());
        let path = format!("{}/pulls/{}", Self::repo_path(repo), number);
        let v = self.call(reqwest::Method::GET, &path, &[], None, &what).await?;
        let anchor_gh: GhPr =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        // The head filter wants `owner:branch`; fall back to the repo
        // owner when the wire omits the branch owner (it should not).
        let head_owner =
            anchor_gh.head.user.as_ref().map(|u| u.login.clone()).unwrap_or_else(|| repo.owner.clone());
        let anchor = pr_from_gh(anchor_gh);

        // Parent: PRs whose head is the anchor's base branch. A head
        // branch can back several PRs over time (re-use, not a chain) —
        // the most recently updated one wins.
        let parent_query = vec![
            ("state".into(), "all".into()),
            ("head".into(), format!("{head_owner}:{}", anchor.target_branch)),
            ("sort".into(), "updated".into()),
            ("direction".into(), "desc".into()),
            ("per_page".into(), MAX_PER_PAGE.to_string()),
        ];
        let parent_path = format!("{}/pulls", Self::repo_path(repo));
        let v = self.call(reqwest::Method::GET, &parent_path, &parent_query, None, &what).await?;
        let candidates: Vec<GhPr> =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        let parent = candidates.into_iter().next().map(pr_from_gh);

        // Children: PRs whose base is the anchor's head branch, creation
        // order. A stack can fork — keep them all.
        let child_query = vec![
            ("state".into(), "all".into()),
            ("base".into(), anchor.source_branch.clone()),
            ("sort".into(), "created".into()),
            ("direction".into(), "asc".into()),
            ("per_page".into(), MAX_PER_PAGE.to_string()),
        ];
        let v = self.call(reqwest::Method::GET, &parent_path, &child_query, None, &what).await?;
        let kids: Vec<GhPr> =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(PrStack { anchor, parent, children: kids.into_iter().map(pr_from_gh).collect() })
    }
}
