//! GitLab adapter — REST API v4 (Phase 5 part 5k).
//!
//! Auth header follows the token shape: `glpat-…` PATs go as
//! `PRIVATE-TOKEN`, OAuth access tokens (opaque, from the PKCE flow) go
//! as `Authorization: Bearer`. Legacy prefix-less PATs (< 2020) would
//! misroute — accepted; current GitLab only issues `glpat-`.
//! `with_base_url` covers self-hosted instances (`<host>/api/v4`) and
//! doubles as the seam for hermetic mock-server tests. The caller owns
//! the async runtime; this crate never spawns or blocks on one.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::adapter::{HostingAdapter, MAX_BRANCHES};
use crate::error::{snippet, unreadable, IntegrationsError};
use crate::models::{
    AccountRepo, Comment, Discussion, Issue, IssueState, Label, MergeMethod, MergeOutcome, NewPullRequest,
    PrState, PullRequest, RepoInfo, RepoRef, UserRef,
};
use crate::reading::Reading;

/// gitlab.com API root (self-hosted: `<host>/api/v4`).
/// Where the interface of gitlab.com is.
pub const API: &str = "https://gitlab.com/api/v4";

/// GitLab doesn't require one; we send it anyway (polite bot identity).
const USER_AGENT: &str = "GitGud";

/// 30s: gitlab.com is fast; slow enough for self-hosted over VPN.
const TIMEOUT: Duration = Duration::from_secs(30);

/// GitLab page cap per request.
const MAX_PER_PAGE: u64 = 100;

pub struct GitLabAdapter {
    base_url: String,
    token: String,
    client: reqwest::Client,
}

impl GitLabAdapter {
    /// Adapter for gitlab.com with the given PAT.
    pub fn new(token: impl Into<String>) -> Result<Self, IntegrationsError> {
        Self::with_base_url(API, token)
    }

    /// Adapter for an arbitrary API root (self-hosted `<host>/api/v4`, or
    /// a local mock server in tests). Trailing slash optional. Consistent
    /// with [`crate::github::GitHubAdapter::with_base_url`]: the full API
    /// root, no implicit `/api/v4` appending.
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
            return Err(IntegrationsError::Config("GitLab token is empty".into()));
        }
        let client = crate::http::client(TIMEOUT)?;
        Ok(Self { base_url, token, client })
    }

    /// REST project path: URL-encoded `namespace/project` (nested groups
    /// fold into the owner — `RepoRef::full_name()` reproduces the path).
    fn project_path(repo: &RepoRef) -> String {
        format!("/projects/{}", encode_project_path(&repo.full_name()))
    }

    fn mr_path(repo: &RepoRef, iid: u64) -> String {
        format!("{}/merge_requests/{}", Self::project_path(repo), iid)
    }

    /// Send one API request; the caller interprets the response (shared
    /// by `call` and merge_pr's 405 handling).
    async fn dispatch(
        &self,
        method: reqwest::Method,
        url: String,
        body: Option<Value>,
    ) -> Result<reqwest::Response, IntegrationsError> {
        // PATs (glpat-…) authenticate with PRIVATE-TOKEN; OAuth
        // access tokens (opaque) require Bearer.
        let mut req = self.client.request(method, &url);
        if self.token.starts_with("glpat-") {
            req = req.header("PRIVATE-TOKEN", &self.token);
        } else {
            req = req.bearer_auth(&self.token);
        }
        let mut req = req.header("User-Agent", USER_AGENT);
        if let Some(body) = body {
            req = req.json(&body);
        }
        Ok(req.send().await?)
    }

    fn build_url(&self, path: &str, query: &[(String, String)]) -> String {
        let mut url = format!("{}{}", self.base_url.trim_end_matches('/'), path);
        if !query.is_empty() {
            url.push('?');
            let pairs: Vec<String> = query.iter().map(|(k, v)| format!("{k}={v}")).collect();
            url.push_str(&pairs.join("&"));
        }
        url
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
        Ok(self.call_for_page(method, path, query, body, what).await?.0)
    }

    /// Also whether the answer says that it is the last page. None when it does
    /// not say.
    async fn call_for_page(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &[(String, String)],
        body: Option<Value>,
        what: &str,
    ) -> Result<(Value, Option<bool>), IntegrationsError> {
        let url = self.build_url(path, query);
        let resp = self.dispatch(method, url, body).await?;
        let status = resp.status();
        let headers = resp.headers().clone();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(map_error(status.as_u16(), &headers, &text, what, &[&self.token]));
        }
        let json = serde_json::from_str(&text).map_err(|e| unreadable(what, e, &text, &[&self.token]))?;
        Ok((json, headers.get("x-next-page").map(|next| next.is_empty())))
    }

    /// Notes live on two endpoints (merge-request vs issue notes) and the
    /// trait signature doesn't say which the number refers to — try the
    /// MR endpoint, fall back to the issue endpoint on 404 (worst case two
    /// requests). A number that exists
    /// as both an MR iid and an issue iid is ambiguous on GitLab; the MR
    /// always wins (GitHub shares one number space, so it has no such
    /// ambiguity).
    async fn note_call(
        &self,
        method: reqwest::Method,
        repo: &RepoRef,
        iid: u64,
        query: &[(String, String)],
        body: Option<Value>,
        what: &str,
    ) -> Result<(Value, Option<bool>), IntegrationsError> {
        let mr = format!("{}/notes", Self::mr_path(repo, iid));
        match self.call_for_page(method.clone(), &mr, query, body.clone(), what).await {
            Ok(v) => Ok(v),
            Err(IntegrationsError::NotFound { .. }) => {
                let issue = format!("{}/issues/{}/notes", Self::project_path(repo), iid);
                self.call_for_page(method, &issue, query, body, what).await
            }
            Err(e) => Err(e),
        }
    }
}

/// Percent-encode a GitLab project path for use as a REST `:id`:
/// everything except unreserved ASCII (`[A-Za-z0-9\-_.~]`) becomes `%XX`
/// (over the UTF-8 bytes), so `/` → `%2F`. Hand-rolled to avoid a dep for
/// ~15 lines; unit-tested below.
fn encode_project_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Status → `IntegrationsError` (normalization layer; GitHub
/// parity except GitLab has no 403-rate-limit header convention — 403 is
/// insufficient scopes, rate limits are 429 + `RateLimit-Reset`).
fn map_error(
    status: u16,
    headers: &reqwest::header::HeaderMap,
    body: &str,
    what: &str,
    secrets: &[&str],
) -> IntegrationsError {
    let reset = || {
        headers
            .get("ratelimit-reset")
            .or_else(|| headers.get("retry-after"))
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    match status {
        401 | 403 => IntegrationsError::Auth { status },
        429 => IntegrationsError::RateLimited { reset: reset() },
        404 => IntegrationsError::NotFound { what: what.to_string() },
        _ => IntegrationsError::Http { status, body: snippet(body, secrets) },
    }
}

// ---- GitLab wire shapes (subset of REST v4) ----

#[derive(Debug, Deserialize)]
struct GlUser {
    username: String,
    avatar_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GlBranch {
    name: String,
}

#[derive(Debug, Deserialize)]
struct GlMr {
    iid: u64,
    title: String,
    /// `opened | merged | closed | locked`.
    state: String,
    /// Null when the author's account was deleted.
    author: Option<GlUser>,
    source_branch: String,
    target_branch: String,
    #[serde(default)]
    draft: bool,
    /// Null while the source branch has no commit.
    #[serde(default)]
    sha: Option<String>,
    created_at: String,
    updated_at: String,
    web_url: String,
    /// GitLab labels are plain names (no colors).
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GlIssue {
    iid: u64,
    title: String,
    /// `opened | closed` (a reopen reports `opened`).
    state: String,
    author: Option<GlUser>,
    created_at: String,
    updated_at: String,
    web_url: String,
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    assignees: Vec<GlUser>,
}

#[derive(Debug, Deserialize)]
struct GlNote {
    id: u64,
    body: String,
    created_at: String,
    author: Option<GlUser>,
    /// Written by GitLab itself: "changed the description", "assigned to".
    #[serde(default)]
    system: bool,
}

#[derive(Debug, Serialize)]
struct NoteBody<'a> {
    body: &'a str,
}

fn user_ref(user: Option<GlUser>) -> UserRef {
    user.map(|u| UserRef { login: u.username, avatar_url: u.avatar_url })
        // Deleted accounts: GitLab reports author null.
        .unwrap_or_else(|| UserRef { login: "ghost".into(), avatar_url: None })
}

fn labels_ref(labels: Vec<String>) -> Vec<Label> {
    labels.into_iter().map(|name| Label { name, color: String::new() }).collect()
}

fn mr_state(state: &str) -> PrState {
    match state {
        "merged" => PrState::Merged,
        "opened" => PrState::Open,
        // closed | locked | unexpected: treated as closed (a locked MR is
        // closed-like; we never query for locked).
        _ => PrState::Closed,
    }
}

fn pr_state_query(state: PrState) -> &'static str {
    // GitLab knows opened/merged/closed exactly — no GitHub-style
    // client-side post-filter needed.
    match state {
        PrState::Open => "opened",
        PrState::Merged => "merged",
        PrState::Closed => "closed",
    }
}

fn pr_from_gl(mr: GlMr) -> PullRequest {
    PullRequest {
        number: mr.iid,
        title: mr.title,
        state: mr_state(&mr.state),
        author: user_ref(mr.author),
        source_branch: mr.source_branch,
        target_branch: mr.target_branch,
        draft: mr.draft,
        created_at: mr.created_at,
        updated_at: mr.updated_at,
        url: mr.web_url,
        labels: labels_ref(mr.labels),
        body: mr.description.unwrap_or_default(),
        head_commit: mr.sha,
    }
}

fn issue_from_gl(issue: GlIssue) -> Issue {
    Issue {
        number: issue.iid,
        title: issue.title,
        state: if issue.state == "opened" { IssueState::Open } else { IssueState::Closed },
        status: None,
        kind: None,
        author: user_ref(issue.author),
        assignees: issue.assignees.into_iter().map(|user| user_ref(Some(user))).collect(),
        body: issue.description.unwrap_or_default(),
        created_at: issue.created_at,
        updated_at: issue.updated_at,
        url: issue.web_url,
        labels: labels_ref(issue.labels),
    }
}

fn note_from_gl(n: GlNote) -> Comment {
    Comment { id: n.id.to_string(), author: user_ref(n.author), body: n.body, created_at: n.created_at }
}

#[async_trait::async_trait]
impl HostingAdapter for GitLabAdapter {
    fn provider_id(&self) -> &'static str {
        "gitlab"
    }

    async fn whoami(&self) -> Result<UserRef, IntegrationsError> {
        let v = self.call(reqwest::Method::GET, "/user", &[], None, "user").await?;
        let login = v
            .get("username")
            .and_then(Value::as_str)
            .ok_or_else(|| IntegrationsError::BadResponse("/user without username".into()))?;
        Ok(UserRef {
            login: login.to_string(),
            avatar_url: v.get("avatar_url").and_then(Value::as_str).map(str::to_string),
        })
    }

    async fn list_account_repos(&self, limit: usize) -> Result<Vec<AccountRepo>, IntegrationsError> {
        #[derive(serde::Deserialize)]
        struct Project {
            path_with_namespace: String,
            http_url_to_repo: String,
            /// Absent for some tokens; treated as private then.
            visibility: Option<String>,
            description: Option<String>,
        }
        let mut out = Vec::new();
        for page in 1.. {
            let query = vec![
                ("membership".into(), "true".into()),
                ("order_by".into(), "last_activity_at".into()),
                ("per_page".into(), MAX_PER_PAGE.to_string()),
                ("page".into(), page.to_string()),
            ];
            let v = self.call(reqwest::Method::GET, "/projects", &query, None, "projects").await?;
            let projects: Vec<Project> = serde_json::from_value(v)
                .map_err(|e| IntegrationsError::BadResponse(format!("projects: {e}")))?;
            let last = projects.len() < MAX_PER_PAGE as usize;
            out.extend(projects.into_iter().map(|p| AccountRepo {
                full_name: p.path_with_namespace,
                clone_url: p.http_url_to_repo,
                private: p.visibility.as_deref() != Some("public"),
                description: p.description,
            }));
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
        let what = format!("merge requests for {}", repo.full_name());
        let query = vec![
            ("state".into(), pr_state_query(state).into()),
            ("per_page".into(), limit.min(MAX_PER_PAGE as usize).to_string()),
            ("order_by".into(), "updated_at".into()),
            ("sort".into(), "desc".into()),
        ];
        let path = format!("{}/merge_requests", Self::project_path(repo));
        let v = self.call(reqwest::Method::GET, &path, &query, None, &what).await?;
        let mrs: Vec<GlMr> =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(mrs.into_iter().map(pr_from_gl).collect())
    }

    async fn get_pr(&self, repo: &RepoRef, number: u64) -> Result<PullRequest, IntegrationsError> {
        let what = format!("merge request !{} of {}", number, repo.full_name());
        let v = self.call(reqwest::Method::GET, &Self::mr_path(repo, number), &[], None, &what).await?;
        let mr: GlMr =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(pr_from_gl(mr))
    }

    async fn repo_info(&self, repo: &RepoRef) -> Result<RepoInfo, IntegrationsError> {
        let v =
            self.call(reqwest::Method::GET, &Self::project_path(repo), &[], None, &repo.full_name()).await?;
        Ok(RepoInfo {
            default_branch: v["default_branch"].as_str().map(String::from),
            parent: v["forked_from_project"]["path_with_namespace"].as_str().and_then(RepoRef::parse),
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
                    &format!("{}/repository/branches", Self::project_path(repo)),
                    &query,
                    None,
                    &what,
                )
                .await?;
            let found: Vec<GlBranch> = serde_json::from_value(v)
                .map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
            let last = found.len() < 100;
            names.extend(found.into_iter().map(|branch| branch.name));
            if last {
                break;
            }
        }
        Ok(names)
    }

    /// Made in the project the branch is in, which names the target by number.
    async fn create_pr(&self, repo: &RepoRef, pr: &NewPullRequest) -> Result<PullRequest, IntegrationsError> {
        let what = format!("new merge request in {}", repo.full_name());
        // The API marks drafts by their title only.
        let title = if pr.draft { format!("Draft: {}", pr.title) } else { pr.title.clone() };
        let mut body = json!({
            "title": title, "description": pr.body, "source_branch": pr.head, "target_branch": pr.base,
        });
        if pr.head_repo != *repo {
            let target = self
                .call(reqwest::Method::GET, &Self::project_path(repo), &[], None, &repo.full_name())
                .await?;
            body["target_project_id"] = target["id"].clone();
        }
        let path = format!("{}/merge_requests", Self::project_path(&pr.head_repo));
        let v = self.call(reqwest::Method::POST, &path, &[], Some(body), &what).await?;
        let mr: GlMr =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(pr_from_gl(mr))
    }

    async fn merge_pr(
        &self,
        repo: &RepoRef,
        number: u64,
        method: MergeMethod,
        seen: Option<&str>,
    ) -> Result<MergeOutcome, IntegrationsError> {
        // GitLab's merge endpoint takes no per-request method parameter
        // (verified against docs.gitlab.com 2026-12-22): the project's
        // configured merge method applies server-side. Squash is the only
        // per-MR choice; rebase-merge cannot be requested.
        let mut body = match method {
            MergeMethod::Merge => json!({}),
            MergeMethod::Squash => json!({ "squash": true }),
            MergeMethod::Rebase => {
                return Err(IntegrationsError::Config(
                    "GitLab applies the project's merge method; per-request rebase-merge is not supported by its API".into(),
                ));
            }
        };
        if let Some(seen) = seen {
            body["sha"] = seen.into();
        }
        let what = format!("merge of merge request !{} of {}", number, repo.full_name());
        let path = format!("{}/merge", Self::mr_path(repo, number));
        let url = self.build_url(&path, &[]);
        let resp = self.dispatch(reqwest::Method::PUT, url, Some(body)).await?;
        let status = resp.status();
        if seen.is_some() && status.as_u16() == 409 {
            return Err(IntegrationsError::NewCommits);
        }
        // GitLab answers 405 when the MR cannot be merged (conflicts,
        // pipeline, approvals, already merged) — same convention as GitHub.
        if status.as_u16() == 405 {
            return Err(IntegrationsError::NotMergeable);
        }
        let headers = resp.headers().clone();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(map_error(status.as_u16(), &headers, &text, &what, &[&self.token]));
        }
        Ok(MergeOutcome::Merged)
    }

    async fn list_issues(
        &self,
        repo: &RepoRef,
        state: IssueState,
        limit: usize,
    ) -> Result<Vec<Issue>, IntegrationsError> {
        let what = format!("issues for {}", repo.full_name());
        let query = vec![
            ("state".into(), if state == IssueState::Open { "opened" } else { "closed" }.into()),
            ("per_page".into(), limit.min(MAX_PER_PAGE as usize).to_string()),
            ("order_by".into(), "updated_at".into()),
            ("sort".into(), "desc".into()),
        ];
        let path = format!("{}/issues", Self::project_path(repo));
        let v = self.call(reqwest::Method::GET, &path, &query, None, &what).await?;
        let items: Vec<GlIssue> =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        // GitLab's issues endpoint does not mix MRs in — no filter needed
        // (unlike GitHub; adapter contract: issues only).
        Ok(items.into_iter().map(issue_from_gl).collect())
    }

    async fn add_comment(
        &self,
        repo: &RepoRef,
        number: u64,
        body: &str,
    ) -> Result<Comment, IntegrationsError> {
        let what = format!("comment on #{} of {}", number, repo.full_name());
        let (v, _) = self
            .note_call(
                reqwest::Method::POST,
                repo,
                number,
                &[],
                Some(serde_json::to_value(NoteBody { body }).expect("serialize body")),
                &what,
            )
            .await?;
        let n: GlNote =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(note_from_gl(n))
    }

    async fn list_comments(&self, repo: &RepoRef, number: u64) -> Result<Discussion, IntegrationsError> {
        let what = format!("comments on #{} of {}", number, repo.full_name());
        let mut reading = Reading::new();
        let mut page = 0;
        loop {
            page += 1;
            let query = [
                ("order_by", "created_at".into()),
                ("sort", "desc".into()),
                ("per_page", MAX_PER_PAGE.to_string()),
                ("page", page.to_string()),
            ];
            let query = query.map(|(k, v)| (k.to_string(), v));
            let (v, is_last) =
                self.note_call(reqwest::Method::GET, repo, number, &query, None, &what).await?;
            let notes: Vec<GlNote> = serde_json::from_value(v)
                .map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
            // A page can have fewer than it was asked for.
            let is_last = notes.is_empty() || is_last == Some(true);
            let notes = notes.into_iter().map(|note| (note.id.to_string(), Some(note_from_gl(note))));
            if !reading.goes_on(notes) || is_last {
                return Ok(reading.end(is_last));
            }
        }
    }

    // An issue and a merge request can have the same number, so these never
    // go through `note_call`, which prefers the merge request.

    async fn list_issue_comments(
        &self,
        repo: &RepoRef,
        number: u64,
    ) -> Result<Discussion, IntegrationsError> {
        let what = format!("comments on issue #{} of {}", number, repo.full_name());
        let path = format!("{}/issues/{number}/notes", Self::project_path(repo));
        let mut reading = Reading::new();
        let mut page = 0;
        loop {
            page += 1;
            let query = [
                ("order_by".into(), "created_at".into()),
                ("sort".into(), "desc".into()),
                ("per_page".into(), MAX_PER_PAGE.to_string()),
                ("page".into(), page.to_string()),
            ];
            let (v, is_last) = self.call_for_page(reqwest::Method::GET, &path, &query, None, &what).await?;
            let notes: Vec<GlNote> = serde_json::from_value(v)
                .map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
            // A page can have fewer than it was asked for.
            let is_last = notes.is_empty() || is_last == Some(true);
            // What GitLab writes itself comes between the comments, and can be
            // much more than those.
            let notes = notes
                .into_iter()
                .map(|note| (note.id.to_string(), (!note.system).then(|| note_from_gl(note))));
            if !reading.goes_on(notes) || is_last {
                return Ok(reading.end(is_last));
            }
        }
    }

    async fn add_issue_comment(
        &self,
        repo: &RepoRef,
        number: u64,
        body: &str,
    ) -> Result<Comment, IntegrationsError> {
        let what = format!("comment on issue #{} of {}", number, repo.full_name());
        let path = format!("{}/issues/{number}/notes", Self::project_path(repo));
        let note = serde_json::to_value(NoteBody { body }).expect("serialize body");
        let v = self.call(reqwest::Method::POST, &path, &[], Some(note), &what).await?;
        let note: GlNote =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(note_from_gl(note))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_project_path_rules() {
        // `/` is the separator that must be encoded.
        assert_eq!(encode_project_path("owner/repo"), "owner%2Frepo");
        assert_eq!(encode_project_path("group/sub/project"), "group%2Fsub%2Fproject");
        // Unreserved ASCII passes through.
        assert_eq!(encode_project_path("a-b_c.d~e"), "a-b_c.d~e");
        // Everything else is %XX over the UTF-8 bytes.
        assert_eq!(encode_project_path("a b"), "a%20b");
        assert_eq!(encode_project_path("100%"), "100%25");
        assert_eq!(encode_project_path("ünïcode"), "%C3%BCn%C3%AFcode");
        assert_eq!(encode_project_path(""), "");
    }
}
