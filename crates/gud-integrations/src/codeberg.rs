//! Codeberg adapter. Codeberg runs Forgejo, whose REST API (`/api/v1`) is
//! close to GitHub's; the differences are what this module is about.
//! `with_base_url` accepts any Forgejo or Gitea API root and is what the
//! mock-server tests use.

use std::time::Duration;

use reqwest::header::HeaderMap;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::adapter::{HostingAdapter, MAX_BRANCHES};
use crate::error::{snippet, IntegrationsError};
use crate::models::{
    AccountRepo, Comment, Discussion, Issue, IssueState, Label, MergeMethod, NewPullRequest, PrState,
    PullRequest, RepoInfo, RepoRef, Review, ReviewState, UserRef,
};
use crate::paging::newest_pages;

/// Where the interface of the server is.
pub const API: &str = "https://codeberg.org/api/v1";
const USER_AGENT: &str = "GitGud";
const TIMEOUT: Duration = Duration::from_secs(30);

/// Forgejo never returns more per page, whatever is asked for.
const PAGE: usize = 50;

/// Merged pull requests are listed among the closed ones. Looking for either
/// kind gives up after this many pages.
const MAX_PAGES: usize = 3;

pub struct CodebergAdapter {
    base_url: String,
    token: String,
    client: reqwest::Client,
}

impl CodebergAdapter {
    pub fn new(token: impl Into<String>) -> Result<Self, IntegrationsError> {
        Self::with_base_url(API, token)
    }

    pub fn with_base_url(
        base_url: impl Into<String>,
        token: impl Into<String>,
    ) -> Result<Self, IntegrationsError> {
        let (base_url, token) = (base_url.into(), token.into());
        if base_url.trim().is_empty() {
            return Err(IntegrationsError::Config("base_url is empty".into()));
        }
        if token.trim().is_empty() {
            return Err(IntegrationsError::Config("Codeberg token is empty".into()));
        }
        let client = crate::http::client(TIMEOUT)?;
        Ok(Self { base_url: base_url.trim_end_matches('/').to_string(), token, client })
    }

    /// Sends one request and returns the body of a successful answer.
    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
        what: &str,
    ) -> Result<String, IntegrationsError> {
        Ok(self.answer(method, path, body, what).await?.1)
    }

    /// The same with the headers of the answer.
    async fn answer(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
        what: &str,
    ) -> Result<(HeaderMap, String), IntegrationsError> {
        let mut request = self
            .client
            .request(method, format!("{}{path}", self.base_url))
            .header("Authorization", format!("token {}", self.token))
            .header("User-Agent", USER_AGENT);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await?;
        let (status, headers) = (response.status(), response.headers().clone());
        let text = response.text().await?;
        if status.is_success() {
            return Ok((headers, text));
        }
        Err(match status.as_u16() {
            status @ (401 | 403) => IntegrationsError::Auth { status },
            404 => IntegrationsError::NotFound { what: what.to_string() },
            429 => IntegrationsError::RateLimited { reset: None },
            status => IntegrationsError::Http { status, body: snippet(&text) },
        })
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
        what: &str,
    ) -> Result<T, IntegrationsError> {
        read(&self.send(method, path, body, what).await?, what)
    }

    /// The newest of a list that comes with the oldest first and in no other
    /// order, and whether there are older ones. When one page fails all of it
    /// does: a part must not pass for the whole.
    async fn newest<T: DeserializeOwned>(
        &self,
        path: &str,
        what: &str,
    ) -> Result<(Vec<T>, bool), IntegrationsError> {
        let page = |page: u64| format!("{path}?limit={PAGE}&page={page}");
        let (headers, text) = self.answer(reqwest::Method::GET, &page(1), None, what).await?;
        let mut found: Vec<T> = read(&text, what)?;
        let total = headers.get("x-total-count").and_then(|total| total.to_str().ok()?.parse().ok());
        // Not every list has pages: some come as a whole, whatever was asked.
        let last = total.filter(|_| found.len() == PAGE).map_or(1, |total: u64| total.div_ceil(PAGE as u64));
        let (pages, has_older) = newest_pages(last, PAGE);
        if has_older {
            found.clear();
        }
        for at in pages {
            found.extend(self.call::<Vec<T>>(reqwest::Method::GET, &page(at), None, what).await?);
        }
        Ok((found, has_older))
    }

    /// Reads pages of `path` (which ends in its query) until `limit` items
    /// that `keep` accepts are found or the list ends. Codeberg can take too
    /// long over the later pages of a big repository; what came before counts.
    async fn pages<T>(
        &self,
        path: &str,
        limit: usize,
        keep: impl Fn(&T) -> bool + Send,
        what: &str,
    ) -> Result<Vec<T>, IntegrationsError>
    where
        T: DeserializeOwned + Send,
    {
        let mut found = Vec::new();
        for page in 1..=MAX_PAGES {
            let url = format!("{path}&limit={PAGE}&page={page}");
            let items: Vec<T> = match self.call(reqwest::Method::GET, &url, None, what).await {
                Ok(items) => items,
                Err(_) if !found.is_empty() => break,
                Err(e) => return Err(e),
            };
            let last = items.len() < PAGE;
            found.extend(items.into_iter().filter(&keep));
            if last || found.len() >= limit {
                break;
            }
        }
        found.truncate(limit);
        Ok(found)
    }
}

fn read<T: DeserializeOwned>(text: &str, what: &str) -> Result<T, IntegrationsError> {
    serde_json::from_str(text)
        .map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}: {}", snippet(text))))
}

fn repo_path(repo: &RepoRef) -> String {
    format!("/repos/{}", repo.full_name())
}

// ---- wire shapes ----

#[derive(Deserialize)]
struct CbUser {
    login: String,
    avatar_url: Option<String>,
}

#[derive(Deserialize)]
struct CbLabel {
    name: String,
    #[serde(default)]
    color: String,
}

#[derive(Deserialize)]
struct CbBranch {
    #[serde(rename = "ref")]
    name: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    sha: Option<String>,
}

#[derive(Deserialize)]
struct CbName {
    name: String,
}

#[derive(Deserialize)]
struct CbPull {
    number: u64,
    title: String,
    state: String,
    user: Option<CbUser>,
    head: CbBranch,
    base: CbBranch,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    merged: bool,
    created_at: String,
    updated_at: String,
    html_url: String,
    labels: Option<Vec<CbLabel>>,
    #[serde(default)]
    body: String,
}

#[derive(Deserialize)]
struct CbIssue {
    number: u64,
    title: String,
    state: String,
    user: Option<CbUser>,
    created_at: String,
    updated_at: String,
    html_url: String,
    labels: Option<Vec<CbLabel>>,
    #[serde(default)]
    body: String,
    assignees: Option<Vec<CbUser>>,
}

#[derive(Deserialize)]
struct CbComment {
    id: u64,
    #[serde(default)]
    body: String,
    created_at: String,
    user: Option<CbUser>,
}

#[derive(Deserialize)]
struct CbReview {
    id: u64,
    #[serde(default)]
    body: String,
    state: String,
    submitted_at: Option<String>,
    user: Option<CbUser>,
}

#[derive(Deserialize)]
struct CbRepo {
    full_name: String,
    clone_url: String,
    #[serde(default)]
    private: bool,
    description: Option<String>,
}

fn user_ref(user: Option<CbUser>) -> UserRef {
    user.map(|u| UserRef { login: u.login, avatar_url: u.avatar_url })
        .unwrap_or_else(|| UserRef { login: "ghost".into(), avatar_url: None })
}

fn labels_ref(labels: Option<Vec<CbLabel>>) -> Vec<Label> {
    labels.unwrap_or_default().into_iter().map(|l| Label { name: l.name, color: l.color }).collect()
}

fn pull_state(pull: &CbPull) -> PrState {
    match (pull.merged, pull.state.as_str()) {
        (true, _) => PrState::Merged,
        (_, "closed") => PrState::Closed,
        _ => PrState::Open,
    }
}

fn pull_from_cb(pull: CbPull) -> PullRequest {
    let state = pull_state(&pull);
    PullRequest {
        number: pull.number,
        title: pull.title,
        state,
        author: user_ref(pull.user),
        // Once the branch is deleted, `ref` turns into `refs/pull/N/head`.
        source_branch: if pull.head.name.starts_with("refs/") { pull.head.label } else { pull.head.name },
        target_branch: pull.base.name,
        draft: pull.draft,
        created_at: pull.created_at,
        updated_at: pull.updated_at,
        url: pull.html_url,
        labels: labels_ref(pull.labels),
        body: pull.body,
        head_commit: pull.head.sha,
    }
}

fn issue_from_cb(issue: CbIssue) -> Issue {
    Issue {
        number: issue.number,
        title: issue.title,
        state: if issue.state == "closed" { IssueState::Closed } else { IssueState::Open },
        status: None,
        kind: None,
        author: user_ref(issue.user),
        assignees: issue.assignees.unwrap_or_default().into_iter().map(|user| user_ref(Some(user))).collect(),
        body: issue.body,
        created_at: issue.created_at,
        updated_at: issue.updated_at,
        url: issue.html_url,
        labels: labels_ref(issue.labels),
    }
}

fn comment_from_cb(comment: CbComment) -> Comment {
    Comment {
        id: comment.id.to_string(),
        author: user_ref(comment.user),
        body: comment.body,
        created_at: comment.created_at,
    }
}

/// `None` for a request to review, which is listed among the reviews.
fn review_from_cb(review: CbReview) -> Option<Review> {
    let state = match review.state.as_str() {
        "REQUEST_REVIEW" => return None,
        "APPROVED" => ReviewState::Approved,
        "REQUEST_CHANGES" => ReviewState::ChangesRequested,
        "PENDING" => ReviewState::Pending,
        _ => ReviewState::Commented,
    };
    Some(Review {
        id: review.id,
        author: user_ref(review.user),
        state,
        body: review.body,
        submitted_at: review.submitted_at.unwrap_or_default(),
    })
}

#[async_trait::async_trait]
impl HostingAdapter for CodebergAdapter {
    fn provider_id(&self) -> &'static str {
        "codeberg"
    }

    async fn whoami(&self) -> Result<UserRef, IntegrationsError> {
        let user: CbUser = self.call(reqwest::Method::GET, "/user", None, "user").await?;
        Ok(user_ref(Some(user)))
    }

    async fn list_account_repos(&self, limit: usize) -> Result<Vec<AccountRepo>, IntegrationsError> {
        let repos: Vec<CbRepo> =
            self.pages("/user/repos?order_by=recentupdate", limit, |_| true, "repositories").await?;
        Ok(repos
            .into_iter()
            .map(|r| AccountRepo {
                full_name: r.full_name,
                clone_url: r.clone_url,
                private: r.private,
                description: r.description.filter(|text| !text.is_empty()),
            })
            .collect())
    }

    async fn list_prs(
        &self,
        repo: &RepoRef,
        state: PrState,
        limit: usize,
    ) -> Result<Vec<PullRequest>, IntegrationsError> {
        let filter = if state == PrState::Open { "open" } else { "closed" };
        let path = format!("{}/pulls?state={filter}&sort=recentupdate", repo_path(repo));
        let what = format!("pull requests for {}", repo.full_name());
        let pulls = self.pages(&path, limit, |pull| pull_state(pull) == state, &what).await?;
        Ok(pulls.into_iter().map(pull_from_cb).collect())
    }

    async fn get_pr(&self, repo: &RepoRef, number: u64) -> Result<PullRequest, IntegrationsError> {
        let path = format!("{}/pulls/{number}", repo_path(repo));
        let what = format!("pull request #{number} of {}", repo.full_name());
        Ok(pull_from_cb(self.call(reqwest::Method::GET, &path, None, &what).await?))
    }

    async fn repo_info(&self, repo: &RepoRef) -> Result<RepoInfo, IntegrationsError> {
        let v: Value = self.call(reqwest::Method::GET, &repo_path(repo), None, &repo.full_name()).await?;
        Ok(RepoInfo {
            default_branch: v["default_branch"].as_str().map(String::from),
            parent: v["parent"]["full_name"].as_str().and_then(RepoRef::parse),
        })
    }

    async fn list_branches(&self, repo: &RepoRef) -> Result<Vec<String>, IntegrationsError> {
        let what = format!("branches of {}", repo.full_name());
        let mut names = Vec::new();
        for page in 1..=MAX_BRANCHES / PAGE {
            let path = format!("{}/branches?limit={PAGE}&page={page}", repo_path(repo));
            let found: Vec<CbName> = self.call(reqwest::Method::GET, &path, None, &what).await?;
            let last = found.len() < PAGE;
            names.extend(found.into_iter().map(|branch| branch.name));
            if last {
                break;
            }
        }
        Ok(names)
    }

    async fn create_pr(&self, repo: &RepoRef, pr: &NewPullRequest) -> Result<PullRequest, IntegrationsError> {
        let what = format!("new pull request in {}", repo.full_name());
        let head = if pr.head_repo == *repo {
            pr.head.clone()
        } else {
            format!("{}:{}", pr.head_repo.owner, pr.head)
        };
        // Forgejo marks drafts by their title only.
        let title = if pr.draft { format!("WIP: {}", pr.title) } else { pr.title.clone() };
        let body = json!({ "title": title, "body": pr.body, "head": head, "base": pr.base });
        let path = format!("{}/pulls", repo_path(repo));
        Ok(pull_from_cb(self.call(reqwest::Method::POST, &path, Some(body), &what).await?))
    }

    async fn merge_pr(
        &self,
        repo: &RepoRef,
        number: u64,
        method: MergeMethod,
        seen: Option<&str>,
    ) -> Result<(), IntegrationsError> {
        let path = format!("{}/pulls/{number}/merge", repo_path(repo));
        let what = format!("merge of pull request #{number} of {}", repo.full_name());
        let mut body = json!({ "Do": method.wire() });
        if let Some(seen) = seen {
            body["head_commit_id"] = seen.into();
        }
        // Success has no body. 405 = not allowed or not ready, 409 = conflict
        // or new commits.
        match self.send(reqwest::Method::POST, &path, Some(body), &what).await {
            Ok(_) => Ok(()),
            Err(IntegrationsError::Http { status: 405, .. }) => Err(IntegrationsError::NotMergeable),
            Err(IntegrationsError::Http { status: 409, .. }) => {
                Err(self.why_not_merged(repo, number, seen).await)
            }
            Err(e) => Err(e),
        }
    }

    async fn list_issues(
        &self,
        repo: &RepoRef,
        state: IssueState,
        limit: usize,
    ) -> Result<Vec<Issue>, IntegrationsError> {
        let filter = if state == IssueState::Open { "open" } else { "closed" };
        let path = format!("{}/issues?type=issues&state={filter}&sort=recentupdate", repo_path(repo));
        let issues = self.pages(&path, limit, |_| true, &format!("issues for {}", repo.full_name())).await?;
        Ok(issues.into_iter().map(issue_from_cb).collect())
    }

    async fn add_comment(
        &self,
        repo: &RepoRef,
        number: u64,
        body: &str,
    ) -> Result<Comment, IntegrationsError> {
        let path = format!("{}/issues/{number}/comments", repo_path(repo));
        let what = format!("comment on #{number} of {}", repo.full_name());
        Ok(comment_from_cb(
            self.call(reqwest::Method::POST, &path, Some(json!({ "body": body })), &what).await?,
        ))
    }

    async fn list_comments(&self, repo: &RepoRef, number: u64) -> Result<Discussion, IntegrationsError> {
        let path = format!("{}/issues/{number}/comments", repo_path(repo));
        let what = format!("comments on #{number} of {}", repo.full_name());
        let (comments, has_older) = self.newest::<CbComment>(&path, &what).await?;
        Ok(Discussion::newest(comments.into_iter().map(comment_from_cb).collect(), has_older))
    }

    async fn list_reviews(&self, repo: &RepoRef, number: u64) -> Result<Vec<Review>, IntegrationsError> {
        let path = format!("{}/pulls/{number}/reviews", repo_path(repo));
        let what = format!("reviews on #{number} of {}", repo.full_name());
        let (reviews, _) = self.newest::<CbReview>(&path, &what).await?;
        Ok(reviews.into_iter().filter_map(review_from_cb).collect())
    }

    async fn submit_review(
        &self,
        repo: &RepoRef,
        number: u64,
        state: ReviewState,
        body: &str,
        seen: Option<&str>,
    ) -> Result<Review, IntegrationsError> {
        let event = match state {
            ReviewState::Approved => "APPROVED",
            ReviewState::ChangesRequested => "REQUEST_CHANGES",
            _ => "COMMENT",
        };
        let path = format!("{}/pulls/{number}/reviews", repo_path(repo));
        let what = format!("review on #{number} of {}", repo.full_name());
        let mut sent = json!({ "event": event, "body": body });
        if let Some(seen) = seen {
            sent["commit_id"] = seen.into();
        }
        let review = self.call(reqwest::Method::POST, &path, Some(sent), &what).await?;
        review_from_cb(review).ok_or_else(|| IntegrationsError::BadResponse(format!("{what}: not a review")))
    }
}
