//! Bitbucket Cloud adapter — REST API 2.0 with a Bearer token.
//!
//! That is an Atlassian API token with Bitbucket scopes, which replaced app
//! passwords in 2026, or an access token of a repository or workspace. Bearer
//! works without the account's email, which Basic auth would need.
//! `with_base_url` exists only as the hermetic mock-test seam —
//! Bitbucket Server is out of scope (cloud-only).
//!
//! The caller owns the async runtime; this crate never spawns or blocks
//! on one.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::adapter::{HostingAdapter, MAX_BRANCHES};
use crate::error::{snippet, unreadable, IntegrationsError};
use crate::models::{
    AccountRepo, Comment, Discussion, Issue, IssueState, MergeMethod, MergeOutcome, NewPullRequest, PrState,
    PullRequest, RepoInfo, RepoRef, UserRef,
};
use crate::reading::Reading;

/// Bitbucket Cloud REST API root (the versioned path is part of the
/// base — every endpoint hangs off `/2.0`).
/// Where the interface of the server is.
pub const API: &str = "https://api.bitbucket.org/2.0";

/// Bitbucket answers without a User-Agent header in practice, but
/// sending one keeps the traffic identifiable (GitHub parity).
const USER_AGENT: &str = "GitGud";

/// 30s: api.bitbucket.org is fast; slow enough for VPN.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Page cap per list request — same precedent as the GitHub/GitLab
/// adapters.
const MAX_PER_PAGE: u64 = 100;

/// Some lists allow fewer, and refuse the request otherwise.
const PULLS_PER_PAGE: u64 = 50;

/// Percent-encode a query component (RFC3986 unreserved set kept) —
/// same helper semantics as the GitHub adapter.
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

pub struct BitbucketAdapter {
    base_url: String,
    token: String,
    client: reqwest::Client,
}

impl BitbucketAdapter {
    /// Adapter for Bitbucket Cloud (bitbucket.org) with the given
    /// token.
    pub fn new(token: impl Into<String>) -> Result<Self, IntegrationsError> {
        Self::with_base_url(API, token)
    }

    /// Adapter for an arbitrary API root. Cloud-only provider: this is
    /// the hermetic mock-server test seam, NOT Bitbucket Server support
    /// (that would be a different REST API, `/rest/api/1.0`).
    /// Trailing slash optional.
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
            return Err(IntegrationsError::Config("Bitbucket token is empty".into()));
        }
        let client = crate::http::client(TIMEOUT)?;
        Ok(Self { base_url, token, client })
    }

    fn repo_path(repo: &RepoRef) -> String {
        format!("/repositories/{}", repo.full_name())
    }

    fn pr_path(repo: &RepoRef, number: u64) -> String {
        format!("{}/pullrequests/{}", Self::repo_path(repo), number)
    }

    fn comments_path(repo: &RepoRef, number: u64) -> String {
        format!("{}/comments", Self::pr_path(repo, number))
    }

    /// Send one API request; the caller interprets the response (shared
    /// by `call` and merge_pr's 409 handling).
    async fn dispatch(
        &self,
        method: reqwest::Method,
        url: String,
        body: Option<Value>,
    ) -> Result<reqwest::Response, IntegrationsError> {
        let mut req =
            self.client.request(method, &url).bearer_auth(&self.token).header("User-Agent", USER_AGENT);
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
        let url = self.build_url(path, query);
        let resp = self.dispatch(method, url, body).await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(map_error(status.as_u16(), &text, what, &[&self.token]));
        }
        serde_json::from_str(&text).map_err(|e| unreadable(what, e, &text, &[&self.token]))
    }

    /// Reads a list page by page, up to `limit` entries.
    async fn pages<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        query: &[(String, String)],
        limit: usize,
        what: &str,
    ) -> Result<Vec<T>, IntegrationsError> {
        let mut found: Vec<T> = Vec::new();
        let mut next = Some("1".to_string());
        while let Some(page) = next.take().filter(|_| found.len() < limit) {
            let (values, following) = self.page(path, query, &page, what).await?;
            next = following.filter(|_| !values.is_empty());
            found.extend(values);
        }
        found.truncate(limit);
        Ok(found)
    }

    /// One page of a list, and which one follows. `query` can ask for fewer
    /// on each.
    async fn page<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        query: &[(String, String)],
        page: &str,
        what: &str,
    ) -> Result<(Vec<T>, Option<String>), IntegrationsError> {
        let mut query = query.to_vec();
        if !query.iter().any(|(name, _)| name == "pagelen") {
            query.push(("pagelen".into(), MAX_PER_PAGE.to_string()));
        }
        query.push(("page".into(), page.into()));
        let mut v = self.call(reqwest::Method::GET, path, &query, None, what).await?;
        let values: Vec<T> = serde_json::from_value(v["values"].take())
            .map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        let next = match v["next"].as_str() {
            // A part must not pass for the whole.
            Some(next) => Some(next_page(next, page).ok_or_else(|| {
                IntegrationsError::BadResponse(format!("{what}: the next page has no number"))
            })?),
            None => None,
        };
        Ok((values, next))
    }
}

/// What the address of the next page says about it. Only that: the address
/// could lead to another server. It need not be a number.
fn next_page(address: &str, page: &str) -> Option<String> {
    let address = reqwest::Url::parse(address).ok();
    let named = address.and_then(|address| {
        address.query_pairs().find(|(name, _)| name == "page").map(|(_, page)| page.into_owned())
    });
    named.or_else(|| Some(page.parse::<u64>().ok()?.checked_add(1)?.to_string()))
}

/// The scopes Bitbucket asks for in a refusal and the token does not have.
fn missing_scopes(body: &str) -> Vec<String> {
    let answer: Value = serde_json::from_str(body).unwrap_or_default();
    let scopes = |name: &str| -> Vec<String> {
        let list = answer["error"]["detail"][name].as_array();
        list.into_iter().flatten().filter_map(|scope| scope.as_str().map(String::from)).collect()
    };
    let granted = scopes("granted");
    scopes("required").into_iter().filter(|scope| !granted.contains(scope)).collect()
}

/// Status → `IntegrationsError` (normalization layer).
/// Bitbucket signals permissions with 401/403 and rate limits with 429
/// (no reset header convention worth parsing — `reset: None`).
fn map_error(status: u16, body: &str, what: &str, secrets: &[&str]) -> IntegrationsError {
    match status {
        403 if !missing_scopes(body).is_empty() => IntegrationsError::Config(format!(
            "Bitbucket: the token lacks permissions this needs: {}",
            missing_scopes(body).join(", ")
        )),
        401 | 403 => IntegrationsError::Auth { status },
        429 => IntegrationsError::RateLimited { reset: None },
        404 => IntegrationsError::NotFound { what: what.to_string() },
        _ => IntegrationsError::Http { status, body: snippet(body, secrets) },
    }
}

// ---- Bitbucket wire shapes (subset of REST API 2.0) ----

#[derive(Debug, Deserialize)]
struct BbHref {
    href: String,
}

#[derive(Debug, Deserialize)]
struct BbUserLinks {
    #[serde(default)]
    avatar: Option<BbHref>,
}

/// User object as it appears on `/user`, PR authors and comments. All
/// fields optional/defensive: the API has reshaped user objects over
/// time (`account_id` vs `uuid`, `nickname` removals).
#[derive(Debug, Deserialize)]
struct BbUser {
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    links: Option<BbUserLinks>,
}

impl BbUser {
    /// Human-facing name: display name first, account id as fallback
    /// (the id is the stable machine key).
    fn login(&self) -> Option<String> {
        self.display_name.clone().or_else(|| self.account_id.clone())
    }

    fn avatar(&self) -> Option<String> {
        self.links.as_ref().and_then(|l| l.avatar.as_ref()).map(|a| a.href.clone())
    }
}

/// More than anybody is a member of.
const MAX_WORKSPACES: usize = 100;

#[derive(Debug, Deserialize)]
struct BbWorkspaceAccess {
    workspace: BbWorkspace,
}

#[derive(Debug, Deserialize)]
struct BbWorkspace {
    slug: String,
}

#[derive(Debug, Deserialize)]
struct BbRepo {
    full_name: String,
    is_private: bool,
    description: Option<String>,
    links: BbRepoLinks,
}

#[derive(Debug, Deserialize)]
struct BbRepoLinks {
    #[serde(default)]
    clone: Vec<BbCloneLink>,
}

#[derive(Debug, Deserialize)]
struct BbCloneLink {
    name: String,
    href: String,
}

impl BbRepo {
    fn into_account_repo(self) -> Option<AccountRepo> {
        let https = self.links.clone.into_iter().find(|link| link.name == "https")?;
        Some(AccountRepo {
            full_name: self.full_name,
            clone_url: https.href,
            private: self.is_private,
            description: self.description.filter(|text| !text.is_empty()),
        })
    }
}

#[derive(Debug, Deserialize)]
struct BbBranch {
    name: String,
}

#[derive(Debug, Default, Deserialize)]
struct BbBranchRef {
    #[serde(default)]
    branch: Option<BbBranch>,
    /// Null when it is not there any more.
    #[serde(default)]
    commit: Option<BbCommit>,
}

#[derive(Debug, Deserialize)]
struct BbCommit {
    hash: Option<String>,
}

#[derive(Debug, Deserialize)]
struct BbHtmlLink {
    href: String,
}

#[derive(Debug, Default, Deserialize)]
struct BbPrLinks {
    #[serde(default)]
    html: Option<BbHtmlLink>,
}

/// Its description says of no field that it is always there. Without its number
/// and state one is not worth showing.
#[derive(Debug, Deserialize)]
struct BbPr {
    id: u64,
    #[serde(default)]
    title: String,
    /// OPEN | MERGED | DECLINED | SUPERSEDED (mapped defensively).
    state: String,
    #[serde(default)]
    author: Option<BbUser>,
    #[serde(default)]
    source: BbBranchRef,
    #[serde(default)]
    destination: BbBranchRef,
    /// Bitbucket Cloud draft PRs (newer field — absent on older
    /// responses; `default` covers both).
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    created_on: String,
    #[serde(default)]
    updated_on: String,
    #[serde(default)]
    links: BbPrLinks,
    /// Not in its description, which has the same text in `summary`.
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    summary: Option<BbContent>,
}

#[derive(Debug, Default, Deserialize)]
struct BbContent {
    #[serde(default)]
    raw: String,
}

#[derive(Debug, Deserialize)]
struct BbComment {
    id: u64,
    #[serde(default)]
    content: Option<BbContent>,
    #[serde(default)]
    created_on: String,
    #[serde(default)]
    user: Option<BbUser>,
    /// Its place stays when it has answers.
    #[serde(default)]
    deleted: bool,
    /// Of a review that is not sent yet: only who writes it can see it.
    #[serde(default)]
    pending: bool,
}

#[derive(Debug, Serialize)]
struct CommentBody<'a> {
    content: ContentBody<'a>,
}

#[derive(Debug, Serialize)]
struct ContentBody<'a> {
    raw: &'a str,
}

fn user_ref(user: Option<BbUser>) -> UserRef {
    // Missing user objects (deleted accounts, API quirks) read as
    // "unknown" rather than breaking the list (GitHub's "ghost" pattern).
    let u = user.unwrap_or(BbUser { display_name: None, account_id: None, links: None });
    UserRef { login: u.login().unwrap_or_else(|| "unknown".into()), avatar_url: u.avatar() }
}

fn pr_from_bb(pr: BbPr) -> PullRequest {
    let state = match pr.state.as_str() {
        "MERGED" => PrState::Merged,
        // SUPERSEDED PRs (superseded by a newer one) read as closed;
        // the list filter cannot request them.
        "DECLINED" | "SUPERSEDED" => PrState::Closed,
        // OPEN — and anything unrecognized, defensively (GitHub pattern).
        _ => PrState::Open,
    };
    let branch = |branch: Option<BbBranch>| branch.map(|branch| branch.name).unwrap_or_default();
    PullRequest {
        number: pr.id,
        title: pr.title,
        state,
        author: user_ref(pr.author),
        source_branch: branch(pr.source.branch),
        target_branch: branch(pr.destination.branch),
        draft: pr.draft,
        created_at: pr.created_on,
        updated_at: pr.updated_on,
        url: pr.links.html.map(|link| link.href).unwrap_or_default(),
        // Bitbucket pull requests carry no labels.
        labels: Vec::new(),
        body: pr.description.or(pr.summary.map(|text| text.raw)).unwrap_or_default(),
        head_commit: pr.source.commit.and_then(|commit| commit.hash),
    }
}

fn comment_from_bb(c: BbComment) -> Comment {
    Comment {
        id: c.id.to_string(),
        author: user_ref(c.user),
        body: c.content.unwrap_or_default().raw,
        created_at: c.created_on,
    }
}

/// Unified state → the API's `state` filter values.
fn pr_state_query(state: PrState) -> &'static [&'static str] {
    match state {
        PrState::Open => &["OPEN"],
        PrState::Merged => &["MERGED"],
        PrState::Closed => &["DECLINED", "SUPERSEDED"],
    }
}

/// Unified merge method → Bitbucket strategy wire values. All three are
/// current API strategies (merge queues accept `merge_commit`/`squash`/
/// `rebase_merge`; support.atlassian.com documents the full set). If a
/// repo's settings disallow a strategy the API answers 400 → `Http`
/// error with the provider's message.
fn merge_strategy_wire(method: MergeMethod) -> &'static str {
    match method {
        MergeMethod::Merge => "merge_commit",
        MergeMethod::Squash => "squash",
        MergeMethod::Rebase => "rebase_merge",
    }
}

#[async_trait::async_trait]
impl HostingAdapter for BitbucketAdapter {
    fn provider_id(&self) -> &'static str {
        "bitbucket"
    }

    async fn whoami(&self) -> Result<UserRef, IntegrationsError> {
        let v = self.call(reqwest::Method::GET, "/user", &[], None, "user").await?;
        let user: BbUser =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("user: {e}")))?;
        let login = user.login().ok_or_else(|| {
            IntegrationsError::BadResponse("/user without display_name or account_id".into())
        })?;
        Ok(UserRef { login, avatar_url: user.avatar() })
    }

    /// Bitbucket no longer lists across workspaces, so each one is asked for
    /// its most recently changed repositories, up to `limit`.
    async fn list_account_repos(&self, limit: usize) -> Result<Vec<AccountRepo>, IntegrationsError> {
        let workspaces: Vec<BbWorkspaceAccess> =
            self.pages("/user/workspaces", &[], MAX_WORKSPACES, "workspaces").await?;
        let query =
            [("role".to_string(), "member".to_string()), ("sort".to_string(), "-updated_on".to_string())];
        let mut repos = Vec::new();
        for BbWorkspaceAccess { workspace } in workspaces {
            let what = format!("repositories of {}", workspace.slug);
            let found: Vec<BbRepo> =
                self.pages(&format!("/repositories/{}", qv(&workspace.slug)), &query, limit, &what).await?;
            repos.extend(found.into_iter().filter_map(BbRepo::into_account_repo));
        }
        Ok(repos)
    }

    async fn list_prs(
        &self,
        repo: &RepoRef,
        state: PrState,
        limit: usize,
    ) -> Result<Vec<PullRequest>, IntegrationsError> {
        let what = format!("pull requests for {}", repo.full_name());
        let mut query: Vec<(String, String)> =
            pr_state_query(state).iter().map(|state| ("state".into(), (*state).into())).collect();
        query.push(("sort".into(), "-updated_on".into()));
        query.push(("pagelen".into(), limit.clamp(1, PULLS_PER_PAGE as usize).to_string()));
        let path = format!("{}/pullrequests", Self::repo_path(repo));
        let pulls: Vec<BbPr> = self.pages(&path, &query, limit, &what).await?;
        Ok(pulls.into_iter().map(pr_from_bb).collect())
    }

    async fn get_pr(&self, repo: &RepoRef, number: u64) -> Result<PullRequest, IntegrationsError> {
        let what = format!("pull request #{} of {}", number, repo.full_name());
        let v = self.call(reqwest::Method::GET, &Self::pr_path(repo, number), &[], None, &what).await?;
        let pr: BbPr =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(pr_from_bb(pr))
    }

    async fn repo_info(&self, repo: &RepoRef) -> Result<RepoInfo, IntegrationsError> {
        let v = self.call(reqwest::Method::GET, &Self::repo_path(repo), &[], None, &repo.full_name()).await?;
        Ok(RepoInfo {
            default_branch: v["mainbranch"]["name"].as_str().map(String::from),
            parent: v["parent"]["full_name"].as_str().and_then(RepoRef::parse),
        })
    }

    async fn list_branches(&self, repo: &RepoRef) -> Result<Vec<String>, IntegrationsError> {
        let what = format!("branches of {}", repo.full_name());
        let path = format!("{}/refs/branches", Self::repo_path(repo));
        let branches: Vec<BbBranch> = self.pages(&path, &[], MAX_BRANCHES, &what).await?;
        Ok(branches.into_iter().map(|branch| branch.name).collect())
    }

    async fn create_pr(&self, repo: &RepoRef, pr: &NewPullRequest) -> Result<PullRequest, IntegrationsError> {
        let what = format!("new pull request in {}", repo.full_name());
        let body = json!({
            "title": pr.title, "description": pr.body, "draft": pr.draft,
            "source": { "branch": { "name": pr.head }, "repository": { "full_name": pr.head_repo.full_name() } },
            "destination": { "branch": { "name": pr.base } },
        });
        let path = format!("{}/pullrequests", Self::repo_path(repo));
        let v = self.call(reqwest::Method::POST, &path, &[], Some(body), &what).await?;
        let pr: BbPr =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(pr_from_bb(pr))
    }

    async fn merge_pr(
        &self,
        repo: &RepoRef,
        number: u64,
        method: MergeMethod,
        seen: Option<&str>,
    ) -> Result<MergeOutcome, IntegrationsError> {
        // Its API cannot be told which commit is meant, so this looks right
        // before. What comes in the moment between is merged with the rest.
        if seen.is_some() && self.get_pr(repo, number).await?.is_ahead_of(seen) {
            return Err(IntegrationsError::NewCommits);
        }
        let body = json!({
            "merge_strategy": merge_strategy_wire(method),
            // Keep the source branch (GitHub default parity); Bitbucket's
            // PR-level close-source-branch preference is not surfaced.
            "close_source_branch": false,
        });
        let what = format!("merge of pull request #{} of {}", number, repo.full_name());
        let path = format!("{}/merge", Self::pr_path(repo, number));
        let url = self.build_url(&path, &[]);
        let resp = self.dispatch(reqwest::Method::POST, url, Some(body)).await?;
        let status = resp.status();
        // One of the branches changed right then. What cannot be merged at all
        // is a 400 with the reason.
        if status.as_u16() == 409 {
            if seen.is_some() && self.get_pr(repo, number).await.is_ok_and(|pull| pull.is_ahead_of(seen)) {
                return Err(IntegrationsError::NewCommits);
            }
            let body = "one of its branches changed meanwhile, so nothing was merged".into();
            return Err(IntegrationsError::Http { status: 409, body });
        }
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(map_error(status.as_u16(), &text, &what, &[&self.token]));
        }
        // 202: it goes on there, behind others or because it takes long. The pull
        // request can say that it is queued, too.
        let is_queued = || {
            let pull = serde_json::from_str::<Value>(&text).unwrap_or_default();
            pull["queued"] == true && pull["state"] != "MERGED"
        };
        Ok(if status.as_u16() == 202 || is_queued() { MergeOutcome::Queued } else { MergeOutcome::Merged })
    }

    async fn list_issues(
        &self,
        _repo: &RepoRef,
        _state: IssueState,
        _limit: usize,
    ) -> Result<Vec<Issue>, IntegrationsError> {
        // Out of 6h scope ("PRs + merge with strategy choice");
        // Bitbucket's issues feature is legacy. Same capability-gap
        // shape as the trait defaults.
        Err(IntegrationsError::Config("Bitbucket no longer has an issue tracker.".into()))
    }

    async fn add_comment(
        &self,
        repo: &RepoRef,
        number: u64,
        body: &str,
    ) -> Result<Comment, IntegrationsError> {
        let what = format!("comment on #{} of {}", number, repo.full_name());
        let v = self
            .call(
                reqwest::Method::POST,
                &Self::comments_path(repo, number),
                &[],
                Some(json!(CommentBody { content: ContentBody { raw: body } })),
                &what,
            )
            .await?;
        let c: BbComment =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(comment_from_bb(c))
    }

    async fn list_comments(&self, repo: &RepoRef, number: u64) -> Result<Discussion, IntegrationsError> {
        let what = format!("comments on #{} of {}", number, repo.full_name());
        // The newest first: of a long discussion the end is wanted.
        let newest = [("sort".into(), "-created_on".into())];
        let path = Self::comments_path(repo, number);
        let mut reading = Reading::new();
        let mut page = "1".to_string();
        loop {
            let (comments, next) = self.page::<BbComment>(&path, &newest, &page, &what).await?;
            let next = next.filter(|_| !comments.is_empty());
            let comments = comments.into_iter().map(|comment| {
                let is_shown = !comment.deleted && !comment.pending;
                (comment.id.to_string(), is_shown.then(|| comment_from_bb(comment)))
            });
            match (reading.goes_on(comments), next) {
                (true, Some(next)) => page = next,
                (_, next) => return Ok(reading.end(next.is_none())),
            }
        }
    }
}
