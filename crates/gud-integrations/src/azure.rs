//! Azure DevOps adapter — REST API 7.1 with a PAT over HTTP Basic auth.
//!
//! PAT-first is the v1 path: a personal access token
//! authenticates as HTTP Basic with an EMPTY username and the PAT as the
//! password (`Authorization: Basic base64(":"+PAT)` — confirmed by
//! microsoft/azure-devops-dotnet-samples #253). OAuth 2.0 exists but is
//! deferred; the `oauth` module rejects `Provider::AzureDevOps`
//! with an actionable error. `with_base_url` exists only as the hermetic
//! mock-test seam — Azure DevOps Server (on-prem) is out of scope
//! (cloud-only).
//!
//! Azure repos are addressed by three segments (`org/project/repo`). The
//! unified `RepoRef` is two segments, so org + project fold into the
//! owner (`owner = "org/project"`, the GitLab nested-owner precedent);
//! this adapter splits the owner back into `(org, project)` per request.
//!
//! Its issues are the project's work items, which are not tied to a repo.
//!
//! The caller owns the async runtime; this crate never spawns or blocks
//! on one.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::adapter::{HostingAdapter, MAX_BRANCHES};
use crate::error::{snippet, unreadable, IntegrationsError};
use crate::html::html_to_markdown;
use crate::models::{
    AccountRepo, Comment, Discussion, Issue, IssueState, Label, MergeMethod, MergeOutcome, NewPullRequest,
    PrState, PullRequest, RepoInfo, RepoRef, UserRef,
};
use crate::reading::Reading;

/// Azure DevOps Services REST API root. Every repo call hangs off
/// `/{org}/{project}/_apis/git/...` and carries `api-version=7.1`.
/// Where the interface of the server is.
pub const API: &str = "https://dev.azure.com";

/// Who Azure says is asking when it ignores a token: organizations with public
/// projects answer anybody instead of refusing.
const ANONYMOUS: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";

/// Basic-auth username is the EMPTY string; the PAT is the password
/// (Azure DevOps convention — unlike Bitbucket's literal `x-token-auth`).
const AUTH_USER: &str = "";

/// Azure answers without a User-Agent header in practice, but sending one
/// keeps the traffic identifiable (GitHub parity).
const USER_AGENT: &str = "GitGud";

/// 30s: dev.azure.com is fast; slow enough for VPN.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Page cap per list request (`$top`) — same precedent as the
/// GitHub/GitLab/Bitbucket adapters (no pagination loop).
const MAX_PER_PAGE: u64 = 100;

/// Percent-encode a query component / path segment (RFC3986 unreserved
/// set kept, plus `$` so `$top`/`$skip` stay literal). Project names may
/// contain spaces (→ `%20`).
fn qv(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'$' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// `contoso` from `contoso`, `https://dev.azure.com/contoso/project` or
/// `https://contoso.visualstudio.com`.
fn organization_name(given: &str) -> Option<String> {
    let given = given.trim();
    let rest = given.split_once("://").map_or(given, |(_, rest)| rest);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, rest)| rest);
    let mut parts = rest.split(['/', '?', '#']);
    let first = parts.next()?;
    let host = first.to_ascii_lowercase();
    let name = if host == "dev.azure.com" {
        parts.next()?
    } else if let Some(name) = host.strip_suffix(".visualstudio.com") {
        &first[..name.len()]
    } else if rest.trim_end_matches('/') == first {
        first
    } else {
        return None;
    };
    let valid = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '-');
    valid.then(|| name.to_string())
}

pub struct AzureDevOpsAdapter {
    base_url: String,
    /// Needed to check a token, as a token belongs to one organization.
    organization: Option<String>,
    token: String,
    client: reqwest::Client,
}

impl AzureDevOpsAdapter {
    /// Adapter for Azure DevOps Services (dev.azure.com) with the given
    /// PAT.
    pub fn new(token: impl Into<String>) -> Result<Self, IntegrationsError> {
        Self::with_base_url(API, token)
    }

    /// Adapter for an arbitrary API root. Cloud-only provider: this is
    /// the hermetic mock-server test seam, NOT Azure DevOps Server
    /// support. Trailing slash optional.
    pub fn with_base_url(
        base_url: impl Into<String>,
        token: impl Into<String>,
    ) -> Result<Self, IntegrationsError> {
        let (base_url, token) = (base_url.into(), token.into());
        if base_url.trim().is_empty() {
            return Err(IntegrationsError::Config("base_url is empty".into()));
        }
        if token.trim().is_empty() {
            return Err(IntegrationsError::Config("Azure DevOps PAT is empty".into()));
        }
        let client = crate::http::client(TIMEOUT)?;
        Ok(Self { base_url, organization: None, token, client })
    }

    /// Names the organization the token was made for, as its name or as any
    /// address inside it.
    pub fn for_organization(mut self, given: &str) -> Result<Self, IntegrationsError> {
        let organization = organization_name(given).ok_or_else(|| {
            IntegrationsError::Config(format!(
                "\"{}\" is not an Azure DevOps organization. Use its name, or its address such as https://dev.azure.com/my-organization",
                given.trim()
            ))
        })?;
        self.organization = Some(organization);
        Ok(self)
    }

    /// The organization's plain name, once it has been given.
    pub fn organization(&self) -> Option<&str> {
        self.organization.as_deref()
    }

    /// Split the folded owner (`org/project`) back into its segments.
    fn split_owner(owner: &str) -> Result<(&str, &str), IntegrationsError> {
        owner.split_once('/').ok_or_else(|| {
            IntegrationsError::Config(format!("Azure DevOps repo owner must be 'org/project', got '{owner}'"))
        })
    }

    /// `/{org}/{project}/_apis/git/repositories/{repo}` (percent-encoded
    /// segments — project names may contain spaces).
    fn repo_path(repo: &RepoRef) -> Result<String, IntegrationsError> {
        let (org, project) = Self::split_owner(&repo.owner)?;
        Ok(format!("/{}/{}/_apis/git/repositories/{}", qv(org), qv(project), qv(&repo.name)))
    }

    fn pr_path(repo: &RepoRef, number: u64) -> Result<String, IntegrationsError> {
        Ok(format!("{}/pullrequests/{}", Self::repo_path(repo)?, number))
    }

    fn threads_path(repo: &RepoRef, number: u64) -> Result<String, IntegrationsError> {
        Ok(format!("{}/pullrequests/{}/threads", Self::repo_path(repo)?, number))
    }

    /// Web URL prefix for a PR: `{base}/{org}/{project}/_git/{repo}`. The
    /// wire PR `url` field is an internal REST link, so the web URL is
    /// built.
    fn pr_web_prefix(&self, repo: &RepoRef) -> Result<String, IntegrationsError> {
        let (org, project) = Self::split_owner(&repo.owner)?;
        Ok(format!(
            "{}/{}/{}/_git/{}",
            self.base_url.trim_end_matches('/'),
            qv(org),
            qv(project),
            qv(&repo.name)
        ))
    }

    /// Send one API request; the caller interprets the response (shared
    /// by `call` and merge_pr's 409 handling).
    async fn dispatch(
        &self,
        method: reqwest::Method,
        url: String,
        body: Option<Value>,
    ) -> Result<reqwest::Response, IntegrationsError> {
        let mut req = self
            .client
            .request(method, &url)
            .basic_auth(AUTH_USER, Some(&self.token))
            .header("User-Agent", USER_AGENT);
        if let Some(body) = body {
            req = req.json(&body);
        }
        match req.send().await.map_err(IntegrationsError::from) {
            // To its sign-in page: that is how it refuses a token.
            Err(IntegrationsError::Elsewhere(_)) => Err(IntegrationsError::Auth { status: 401 }),
            answer => answer,
        }
    }

    /// The body of a successful answer. Azure redirects a rejected token to its
    /// sign-in page, which loads with a success status: a page is not an answer.
    async fn read_text(&self, resp: reqwest::Response, what: &str) -> Result<String, IntegrationsError> {
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(map_error(status.as_u16(), &text, what, &[&self.token]));
        }
        if text.trim_start().starts_with('<') {
            return Err(IntegrationsError::Auth { status: 401 });
        }
        Ok(text)
    }

    /// Build a repo-API URL and append the mandatory `api-version=7.1`,
    /// unless `query` names another one.
    fn build_url(&self, path: &str, query: &[(String, String)]) -> String {
        let mut url = format!("{}{}", self.base_url.trim_end_matches('/'), path);
        let mut pairs: Vec<String> = query.iter().map(|(k, v)| format!("{}={}", qv(k), qv(v))).collect();
        if !query.iter().any(|(key, _)| key == "api-version") {
            pairs.push("api-version=7.1".into());
        }
        url.push('?');
        url.push_str(&pairs.join("&"));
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
        let text = self.read_text(resp, what).await?;
        serde_json::from_str(&text).map_err(|e| unreadable(what, e, &text, &[&self.token]))
    }
}

#[derive(Debug, Deserialize)]
struct AzRepoList {
    value: Vec<AzRepo>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AzRepo {
    name: String,
    remote_url: String,
    /// Cannot be cloned.
    #[serde(default)]
    is_disabled: bool,
    project: AzProject,
}

#[derive(Debug, Deserialize)]
struct AzProject {
    name: String,
    visibility: Option<String>,
}

/// Work items per batch request, and so per list.
const MAX_WORK_ITEMS: usize = 200;

/// The comments API is still a preview version.
const COMMENTS_VERSION: &str = "7.1-preview.4";

/// Types that belong to tools (reviews, test management), not to a backlog.
const TOOL_TYPES: [&str; 9] = [
    "Code Review Request",
    "Code Review Response",
    "Feedback Request",
    "Feedback Response",
    "Shared Parameter",
    "Shared Steps",
    "Test Case",
    "Test Plan",
    "Test Suite",
];

const REPRO_STEPS: &str = "Microsoft.VSTS.TCM.ReproSteps";

impl AzureDevOpsAdapter {
    /// `/{org}/{project}/_apis/wit/{rest}`
    fn wit_path(repo: &RepoRef, rest: &str) -> Result<String, IntegrationsError> {
        let (org, project) = Self::split_owner(&repo.owner)?;
        Ok(format!("/{}/{}/_apis/wit/{rest}", qv(org), qv(project)))
    }

    /// A work-item request. Tokens made for code alone are refused here, so
    /// the error says which permission is missing.
    async fn wit<T: serde::de::DeserializeOwned>(
        &self,
        method: reqwest::Method,
        repo: &RepoRef,
        rest: &str,
        query: &[(String, String)],
        body: Option<Value>,
        what: &str,
    ) -> Result<T, IntegrationsError> {
        let v = self.call(method, &Self::wit_path(repo, rest)?, query, body, what).await.map_err(|e| match e {
            IntegrationsError::Auth { status } => IntegrationsError::Config(format!(
                "Azure DevOps refused access to work items ({status}). The token needs the \"Work Items (Read & write)\" scope."
            )),
            other => other,
        })?;
        serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))
    }
}

/// Status → `IntegrationsError` (normalization layer). Azure
/// signals permissions with 401/403 and rate limits with 429 (no reset
/// header convention worth parsing — `reset: None`).
fn map_error(status: u16, body: &str, what: &str, secrets: &[&str]) -> IntegrationsError {
    match status {
        401 | 403 => IntegrationsError::Auth { status },
        429 => IntegrationsError::RateLimited { reset: None },
        404 => IntegrationsError::NotFound { what: what.to_string() },
        _ => IntegrationsError::Http { status, body: snippet(body, secrets) },
    }
}

// ---- Azure DevOps wire shapes (subset of REST API 7.1) ----

/// IdentityRef — PR author, comment author. All fields optional/
/// defensive (deleted accounts, API quirks).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AzIdentityRef {
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    unique_name: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    image_url: Option<String>,
}

impl AzIdentityRef {
    /// Human-facing name: display name, then unique name (UPN/email),
    /// then the stable id.
    fn login(&self) -> Option<String> {
        self.display_name.clone().or_else(|| self.unique_name.clone()).or_else(|| self.id.clone())
    }

    fn avatar(&self) -> Option<String> {
        self.image_url.as_deref().filter(|s| s.starts_with("http")).map(str::to_string)
    }
}

/// WebApiTagDefinition — a PR label. Azure gives no colour.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AzLabel {
    name: String,
}

/// GitCommitRef — the source commit a merge completes against.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AzCommitRef {
    #[serde(default)]
    commit_id: Option<String>,
}

/// GitPullRequest (subset). `status` is notSet|active|abandoned|completed;
/// there is NO `updatedAt` on the wire.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AzPr {
    pull_request_id: u64,
    title: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    created_by: Option<AzIdentityRef>,
    #[serde(default)]
    source_ref_name: Option<String>,
    #[serde(default)]
    target_ref_name: Option<String>,
    #[serde(default)]
    is_draft: bool,
    #[serde(default)]
    labels: Vec<AzLabel>,
    #[serde(default)]
    last_merge_source_commit: Option<AzCommitRef>,
    #[serde(default)]
    creation_date: Option<String>,
    #[serde(default)]
    closed_date: Option<String>,
    #[serde(default)]
    description: Option<String>,
}

/// `{ "count": N, "value": [ …PRs… ] }` list envelope.
#[derive(Debug, Deserialize)]
struct AzPrList {
    #[serde(default)]
    value: Vec<AzPr>,
}

/// A discussion thread: carries its comments.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AzThread {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    comments: Vec<AzComment>,
}

/// `{ "value": [ …threads… ] }` threads envelope.
#[derive(Debug, Deserialize)]
struct AzThreadList {
    #[serde(default)]
    value: Vec<AzThread>,
}

/// A thread comment. `comment_type` 1=text, 2=system, 3=code (all kept —
/// lossless; the UI can filter).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AzComment {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    published_date: Option<String>,
    #[serde(default)]
    author: Option<AzIdentityRef>,
}

fn user_ref_az(user: Option<AzIdentityRef>) -> UserRef {
    // Missing user objects (deleted accounts, API quirks) read as
    // "unknown" rather than breaking the list (GitHub's "ghost" pattern).
    let u =
        user.unwrap_or(AzIdentityRef { display_name: None, unique_name: None, id: None, image_url: None });
    UserRef { login: u.login().unwrap_or_else(|| "unknown".into()), avatar_url: u.avatar() }
}

/// Strip a leading `refs/heads/` from a branch ref name.
fn strip_refs_head(name: &str) -> String {
    name.strip_prefix("refs/heads/").unwrap_or(name).to_string()
}

fn pr_from_az(pr: AzPr, web_prefix: &str) -> PullRequest {
    let state = match pr.status.as_str() {
        "completed" => PrState::Merged,
        "abandoned" => PrState::Closed,
        // active — and notSet / anything unrecognized, defensively
        // (GitHub pattern).
        _ => PrState::Open,
    };
    let labels = pr.labels.into_iter().map(|l| Label { name: l.name, color: String::new() }).collect();
    // No `updatedAt` on the wire: closedDate else creationDate.
    let updated_at = pr.closed_date.clone().or_else(|| pr.creation_date.clone()).unwrap_or_default();
    PullRequest {
        number: pr.pull_request_id,
        title: pr.title,
        state,
        author: user_ref_az(pr.created_by),
        source_branch: strip_refs_head(pr.source_ref_name.as_deref().unwrap_or("")),
        target_branch: strip_refs_head(pr.target_ref_name.as_deref().unwrap_or("")),
        draft: pr.is_draft,
        created_at: pr.creation_date.unwrap_or_default(),
        updated_at,
        url: format!("{web_prefix}/pullrequest/{}", pr.pull_request_id),
        labels,
        body: pr.description.unwrap_or_default(),
        head_commit: pr.last_merge_source_commit.and_then(|commit| commit.commit_id),
    }
}

/// `{ "value": [ … ] }`, the envelope of most lists.
#[derive(Deserialize)]
struct AzList<T> {
    value: Vec<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AzWorkItemType {
    name: String,
    #[serde(default)]
    states: Vec<AzWorkItemState>,
    #[serde(default)]
    fields: Vec<AzField>,
}

/// Every type has its own states, sorted into the categories Proposed,
/// InProgress, Resolved, Completed and Removed.
#[derive(Deserialize)]
struct AzWorkItemState {
    name: String,
    #[serde(default)]
    category: String,
}

impl AzWorkItemState {
    fn is_closed(&self) -> bool {
        matches!(self.category.as_str(), "Completed" | "Removed")
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AzField {
    #[serde(default)]
    reference_name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AzQueryResult {
    work_items: Vec<AzWorkItemRef>,
}

#[derive(Deserialize)]
struct AzWorkItemRef {
    id: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AzWorkItem {
    id: u64,
    fields: serde_json::Map<String, Value>,
    /// Long text is HTML unless this says "markdown" for its field.
    #[serde(default)]
    multiline_fields_format: std::collections::HashMap<String, String>,
}

impl AzWorkItem {
    fn text(&self, field: &str) -> String {
        self.fields.get(field).and_then(Value::as_str).unwrap_or_default().to_string()
    }

    fn user(&self, field: &str) -> Option<UserRef> {
        let identity = serde_json::from_value(self.fields.get(field)?.clone()).ok()?;
        Some(user_ref_az(Some(identity)))
    }

    fn markdown(&self, field: &str) -> String {
        let text = self.text(field);
        let format = self.multiline_fields_format.get(field).map(String::as_str).unwrap_or_default();
        if format.eq_ignore_ascii_case("markdown") {
            text
        } else {
            html_to_markdown(&text)
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AzWorkItemComments {
    #[serde(default)]
    comments: Vec<AzWorkItemComment>,
    /// Finds the next page. Its address, which comes too, is not used.
    #[serde(default)]
    continuation_token: Value,
}

impl AzWorkItemComments {
    fn next(&self) -> Option<String> {
        match &self.continuation_token {
            Value::String(token) => Some(token.clone()).filter(|token| !token.is_empty()),
            Value::Number(token) => Some(token.to_string()),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AzWorkItemComment {
    /// The documentation's schema and its samples disagree on the name.
    #[serde(alias = "commentId")]
    id: u64,
    #[serde(default)]
    text: String,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    created_by: Option<AzIdentityRef>,
    #[serde(default)]
    created_date: String,
    #[serde(default)]
    is_deleted: bool,
}

fn work_item_comment(c: AzWorkItemComment) -> Comment {
    let markdown = c.format.as_deref().is_some_and(|format| format.eq_ignore_ascii_case("markdown"));
    Comment {
        id: c.id.to_string(),
        author: user_ref_az(c.created_by),
        body: if markdown { c.text } else { html_to_markdown(&c.text) },
        created_at: c.created_date,
    }
}

/// WIQL string literal.
fn wiql(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// The newest changed work items that may be in `state`. States are named
/// per type, so one name can be open in one type and closed in another; the
/// caller sorts those out.
fn work_item_query(types: &[AzWorkItemType], state: IssueState) -> String {
    let wanted = |s: &&AzWorkItemState| s.is_closed() == (state == IssueState::Closed);
    let mut states: Vec<String> =
        types.iter().flat_map(|t| t.states.iter().filter(wanted)).map(|s| wiql(&s.name)).collect();
    states.sort();
    states.dedup();
    let tools: Vec<String> =
        types.iter().filter(|t| TOOL_TYPES.contains(&t.name.as_str())).map(|t| wiql(&t.name)).collect();
    let mut query = format!(
        "SELECT [System.Id] FROM WorkItems WHERE [System.TeamProject] = @project AND [System.State] IN ({})",
        states.join(", ")
    );
    if !tools.is_empty() {
        query.push_str(&format!(" AND [System.WorkItemType] NOT IN ({})", tools.join(", ")));
    }
    query + " ORDER BY [System.ChangedDate] DESC"
}

/// Every thread counts its comments from 1.
fn comments_of(thread: AzThread) -> impl Iterator<Item = Comment> {
    let id = thread.id;
    thread.comments.into_iter().map(move |c| comment_from_az(id, c))
}

fn comment_from_az(thread: i64, c: AzComment) -> Comment {
    Comment {
        id: if thread == 0 || c.id == 0 { String::new() } else { format!("{thread}/{}", c.id) },
        author: user_ref_az(c.author),
        body: c.content.unwrap_or_default(),
        created_at: c.published_date.unwrap_or_default(),
    }
}

/// Unified state → the API's `searchCriteria.status` values.
fn pr_state_query(state: PrState) -> &'static str {
    match state {
        PrState::Open => "active",
        PrState::Merged => "completed",
        PrState::Closed => "abandoned",
    }
}

/// Unified merge method → Azure `completionOptions.mergeStrategy` wire
/// values (the historical `sqaush` typo is gone; `squash` is
/// current). `Rebase` maps to `rebase` (rebase + fast-forward), the
/// closest to GitHub's "rebase and merge"; Azure's `rebaseMerge` variant
/// is not exposed.
fn merge_strategy_wire(method: MergeMethod) -> &'static str {
    match method {
        MergeMethod::Merge => "noFastForward",
        MergeMethod::Squash => "squash",
        MergeMethod::Rebase => "rebase",
    }
}

/// First non-empty string among JSON-pointer candidates (defensive
/// multi-shape extraction, e.g. the who-am-I response).
fn first_str(v: &Value, pointers: &[&str]) -> Option<String> {
    pointers
        .iter()
        .filter_map(|p| v.pointer(p).and_then(Value::as_str))
        .find(|s| !s.trim().is_empty())
        .map(str::to_string)
}

#[async_trait::async_trait]
impl HostingAdapter for AzureDevOpsAdapter {
    fn provider_id(&self) -> &'static str {
        "azure-devops"
    }

    async fn whoami(&self) -> Result<UserRef, IntegrationsError> {
        let Some(organization) = &self.organization else {
            return Err(IntegrationsError::Config(
                "Azure DevOps needs the name of the organization the token was made for".into(),
            ));
        };
        let refused = || {
            IntegrationsError::Config(format!(
                "Azure DevOps did not accept this token for the organization \"{organization}\". Check the name, and that the token was made for this organization and has not expired"
            ))
        };
        let url =
            format!("{}/{}/_apis/connectionData", self.base_url.trim_end_matches('/'), qv(organization));
        let what = format!("Azure DevOps organization \"{organization}\"");
        let answer =
            async { self.read_text(self.dispatch(reqwest::Method::GET, url, None).await?, &what).await };
        let text = answer.await.map_err(|error| match error {
            IntegrationsError::Auth { .. } => refused(),
            other => other,
        })?;
        let v: Value =
            serde_json::from_str(&text).map_err(|e| unreadable("user", e, &text, &[&self.token]))?;
        if v.pointer("/authenticatedUser/id").and_then(Value::as_str) == Some(ANONYMOUS) {
            return Err(refused());
        }
        let login = first_str(
            &v,
            &[
                "/user/displayName",
                "/authenticatedUser/providerDisplayName",
                "/authenticatedUser/accountName",
                "/authenticatedUser/name",
                "/user/id",
                "/authenticatedUser/id",
            ],
        )
        .ok_or_else(|| IntegrationsError::BadResponse("connectionData without a user name".into()))?;
        let avatar_url = first_str(&v, &["/user/imageUrl"]).filter(|s| s.starts_with("http"));
        Ok(UserRef { login, avatar_url })
    }

    /// All of the organization's, by name: Azure answers in one go and says
    /// nothing about activity. `full_name` is `project/repository`.
    async fn list_account_repos(&self, _limit: usize) -> Result<Vec<AccountRepo>, IntegrationsError> {
        let Some(organization) = &self.organization else {
            return Err(IntegrationsError::Config("the Azure DevOps organization is not known".into()));
        };
        let what = format!("repositories of {organization}");
        let path = format!("/{}/_apis/git/repositories", qv(organization));
        let v = self.call(reqwest::Method::GET, &path, &[], None, &what).await?;
        let list: AzRepoList =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        let mut repos: Vec<AccountRepo> = list
            .value
            .into_iter()
            .filter(|repo| !repo.is_disabled)
            .map(|repo| AccountRepo {
                full_name: format!("{}/{}", repo.project.name, repo.name),
                clone_url: repo.remote_url,
                private: repo.project.visibility.as_deref() != Some("public"),
                description: None,
            })
            .collect();
        repos.sort_by_cached_key(|repo| repo.full_name.to_lowercase());
        Ok(repos)
    }

    async fn list_prs(
        &self,
        repo: &RepoRef,
        state: PrState,
        limit: usize,
    ) -> Result<Vec<PullRequest>, IntegrationsError> {
        let what = format!("pull requests for {}", repo.full_name());
        let query = vec![
            ("searchCriteria.status".into(), pr_state_query(state).into()),
            ("$top".into(), limit.min(MAX_PER_PAGE as usize).to_string()),
        ];
        let path = format!("{}/pullrequests", Self::repo_path(repo)?);
        let prefix = self.pr_web_prefix(repo)?;
        let v = self.call(reqwest::Method::GET, &path, &query, None, &what).await?;
        let page: AzPrList =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(page.value.into_iter().map(|pr| pr_from_az(pr, &prefix)).collect())
    }

    async fn get_pr(&self, repo: &RepoRef, number: u64) -> Result<PullRequest, IntegrationsError> {
        let what = format!("pull request #{} of {}", number, repo.full_name());
        let prefix = self.pr_web_prefix(repo)?;
        let v = self.call(reqwest::Method::GET, &Self::pr_path(repo, number)?, &[], None, &what).await?;
        let pr: AzPr =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(pr_from_az(pr, &prefix))
    }

    /// Without the parent: pull requests between forks are not supported here.
    async fn repo_info(&self, repo: &RepoRef) -> Result<RepoInfo, IntegrationsError> {
        let v =
            self.call(reqwest::Method::GET, &Self::repo_path(repo)?, &[], None, &repo.full_name()).await?;
        Ok(RepoInfo { default_branch: v["defaultBranch"].as_str().map(strip_refs_head), parent: None })
    }

    async fn list_branches(&self, repo: &RepoRef) -> Result<Vec<String>, IntegrationsError> {
        let what = format!("branches of {}", repo.full_name());
        let query =
            [("filter".to_string(), "heads/".to_string()), ("$top".to_string(), MAX_BRANCHES.to_string())];
        let v = self
            .call(reqwest::Method::GET, &format!("{}/refs", Self::repo_path(repo)?), &query, None, &what)
            .await?;
        let refs = v["value"]
            .as_array()
            .ok_or_else(|| IntegrationsError::BadResponse(format!("{what}: no list")))?;
        Ok(refs.iter().filter_map(|entry| entry["name"].as_str()).map(strip_refs_head).collect())
    }

    async fn create_pr(&self, repo: &RepoRef, pr: &NewPullRequest) -> Result<PullRequest, IntegrationsError> {
        if pr.head_repo != *repo {
            return Err(IntegrationsError::Unsupported("a pull request between forks".into()));
        }
        let what = format!("new pull request in {}", repo.full_name());
        let body = json!({
            "title": pr.title, "description": pr.body, "isDraft": pr.draft,
            "sourceRefName": format!("refs/heads/{}", pr.head), "targetRefName": format!("refs/heads/{}", pr.base),
        });
        let path = format!("{}/pullrequests", Self::repo_path(repo)?);
        let v = self.call(reqwest::Method::POST, &path, &[], Some(body), &what).await?;
        let pr: AzPr =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        Ok(pr_from_az(pr, &self.pr_web_prefix(repo)?))
    }

    async fn merge_pr(
        &self,
        repo: &RepoRef,
        number: u64,
        method: MergeMethod,
        seen: Option<&str>,
    ) -> Result<MergeOutcome, IntegrationsError> {
        let what = format!("merge of pull request #{} of {}", number, repo.full_name());
        // 1. GET the PR: read lastMergeSourceCommit + pre-check status.
        let v = self.call(reqwest::Method::GET, &Self::pr_path(repo, number)?, &[], None, &what).await?;
        let pr: AzPr =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        if pr.status != "active" {
            // Already merged/abandoned/notSet: nothing to complete.
            return Err(IntegrationsError::NotMergeable);
        }
        let pr = pr_from_az(pr, "");
        if pr.is_ahead_of(seen) {
            return Err(IntegrationsError::NewCommits);
        }
        let commit_id = pr.head_commit.filter(|s| !s.trim().is_empty()).ok_or_else(|| {
            IntegrationsError::BadResponse(format!("{what}: PR has no lastMergeSourceCommit"))
        })?;
        // 2. PATCH to complete (fire-and-confirm; async mergeStatus is a
        // live-verification item).
        let body = json!({
            "status": "completed",
            "lastMergeSourceCommit": { "commitId": commit_id },
            "completionOptions": {
                "mergeStrategy": merge_strategy_wire(method),
                "deleteSourceBranch": false,
            },
        });
        let url = self.build_url(&Self::pr_path(repo, number)?, &[]);
        let resp = self.dispatch(reqwest::Method::PATCH, url, Some(body)).await?;
        // 409 = conflict / cannot complete (GitHub 405 / Bitbucket 409
        // parity). Conflict vs policy-rejection semantics are a
        // live-verification item.
        if resp.status().as_u16() == 409 {
            return Err(self.why_not_merged(repo, number, seen).await);
        }
        self.read_text(resp, &what).await?;
        Ok(MergeOutcome::Merged)
    }

    async fn list_issues(
        &self,
        repo: &RepoRef,
        state: IssueState,
        limit: usize,
    ) -> Result<Vec<Issue>, IntegrationsError> {
        let (org, project) = Self::split_owner(&repo.owner)?;
        let what = format!("work items of {}", repo.owner);
        let types: AzList<AzWorkItemType> =
            self.wit(reqwest::Method::GET, repo, "workitemtypes", &[], None, &what).await?;
        let types = types.value;
        let closed = |kind: &str, status: &str| {
            types
                .iter()
                .find(|t| t.name == kind)
                .and_then(|t| t.states.iter().find(|s| s.name == status))
                .is_some_and(AzWorkItemState::is_closed)
        };
        if !types.iter().any(|t| t.states.iter().any(|s| s.is_closed() == (state == IssueState::Closed))) {
            return Ok(Vec::new());
        }
        let top = vec![("$top".to_string(), limit.min(MAX_WORK_ITEMS).to_string())];
        let query = json!({ "query": work_item_query(&types, state) });
        let found: AzQueryResult =
            self.wit(reqwest::Method::POST, repo, "wiql", &top, Some(query), &what).await?;
        let ids: Vec<u64> = found.work_items.iter().map(|item| item.id).collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut fields = vec![
            "System.Title",
            "System.State",
            "System.WorkItemType",
            "System.CreatedBy",
            "System.AssignedTo",
            "System.CreatedDate",
            "System.ChangedDate",
            "System.Tags",
            "System.Description",
        ];
        // Bugs describe themselves here; asking for a field that a project
        // does not have is an error.
        if types.iter().any(|t| t.fields.iter().any(|f| f.reference_name == REPRO_STEPS)) {
            fields.push(REPRO_STEPS);
        }
        let batch = json!({ "ids": &ids, "fields": fields, "errorPolicy": "omit" });
        let items: AzList<Option<AzWorkItem>> =
            self.wit(reqwest::Method::POST, repo, "workitemsbatch", &[], Some(batch), &what).await?;
        let web =
            format!("{}/{}/{}/_workitems/edit", self.base_url.trim_end_matches('/'), qv(org), qv(project));
        let mut issues: Vec<Issue> = items
            .value
            .into_iter()
            .flatten()
            .map(|item| {
                let (kind, status) = (item.text("System.WorkItemType"), item.text("System.State"));
                let description = item.markdown("System.Description");
                Issue {
                    number: item.id,
                    title: item.text("System.Title"),
                    state: if closed(&kind, &status) { IssueState::Closed } else { IssueState::Open },
                    author: item.user("System.CreatedBy").unwrap_or_else(|| user_ref_az(None)),
                    assignees: item.user("System.AssignedTo").into_iter().collect(),
                    created_at: item.text("System.CreatedDate"),
                    updated_at: item.text("System.ChangedDate"),
                    url: format!("{web}/{}", item.id),
                    labels: item
                        .text("System.Tags")
                        .split(';')
                        .map(str::trim)
                        .filter(|tag| !tag.is_empty())
                        .map(|tag| Label { name: tag.to_string(), color: String::new() })
                        .collect(),
                    body: if description.is_empty() { item.markdown(REPRO_STEPS) } else { description },
                    status: Some(status),
                    kind: Some(kind),
                }
            })
            .filter(|issue| issue.state == state)
            .collect();
        // The batch answers in its own order.
        issues.sort_by_key(|issue| ids.iter().position(|id| *id == issue.number));
        Ok(issues)
    }

    async fn list_issue_comments(
        &self,
        repo: &RepoRef,
        number: u64,
    ) -> Result<Discussion, IntegrationsError> {
        let (path, what) =
            (format!("workItems/{number}/comments"), format!("comments on work item {number}"));
        let mut query = [("order", "desc"), ("$top", "200"), ("api-version", COMMENTS_VERSION)]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .to_vec();
        let mut reading = Reading::new();
        loop {
            let page: AzWorkItemComments =
                self.wit(reqwest::Method::GET, repo, &path, &query, None, &what).await?;
            let next = page.next();
            let comments = page.comments.into_iter();
            let comments =
                comments.map(|c| (c.id.to_string(), (!c.is_deleted).then(|| work_item_comment(c))));
            if !reading.goes_on(comments) || next.is_none() {
                return Ok(reading.end(next.is_none()));
            }
            query.truncate(3);
            query.extend(next.map(|token| ("continuationToken".to_string(), token)));
        }
    }

    async fn add_issue_comment(
        &self,
        repo: &RepoRef,
        number: u64,
        body: &str,
    ) -> Result<Comment, IntegrationsError> {
        // The text is stored as HTML, which would swallow line breaks and tags.
        let text = body.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('\n', "<br>");
        let query = [("api-version".to_string(), COMMENTS_VERSION.to_string())];
        let comment: AzWorkItemComment = self
            .wit(
                reqwest::Method::POST,
                repo,
                &format!("workItems/{number}/comments"),
                &query,
                Some(json!({ "text": text })),
                &format!("comment on work item {number}"),
            )
            .await?;
        Ok(work_item_comment(comment))
    }

    async fn add_comment(
        &self,
        repo: &RepoRef,
        number: u64,
        body: &str,
    ) -> Result<Comment, IntegrationsError> {
        let what = format!("comment on #{} of {}", number, repo.full_name());
        let body_json = json!({
            "comments": [ { "parentCommentId": 0, "content": body, "commentType": 1 } ],
        });
        let v = self
            .call(reqwest::Method::POST, &Self::threads_path(repo, number)?, &[], Some(body_json), &what)
            .await?;
        // The response is the created thread; take its (single) comment.
        let thread: AzThread =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        comments_of(thread)
            .next()
            .ok_or_else(|| IntegrationsError::BadResponse(format!("{what}: no comment in response")))
    }

    async fn list_comments(&self, repo: &RepoRef, number: u64) -> Result<Discussion, IntegrationsError> {
        let what = format!("comments on #{} of {}", number, repo.full_name());
        let v = self.call(reqwest::Method::GET, &Self::threads_path(repo, number)?, &[], None, &what).await?;
        let page: AzThreadList =
            serde_json::from_value(v).map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}")))?;
        // Flatten every thread's comments, oldest first (publishedDate).
        let mut comments: Vec<Comment> = page.value.into_iter().flat_map(comments_of).collect();
        comments.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        Ok(Discussion::newest(comments, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn organization_is_read_from_a_name_or_an_address() {
        for given in [
            "contoso",
            " contoso/ ",
            "dev.azure.com/contoso",
            "https://dev.azure.com/contoso/My%20Project/_git/app",
            "https://ann@dev.azure.com/contoso/p/_git/app",
            "https://dev.azure.com/contoso/_usersSettings/tokens?x=1",
            "https://contoso.visualstudio.com/p",
        ] {
            assert_eq!(organization_name(given).as_deref(), Some("contoso"), "{given}");
        }
        for given in ["", "  ", "https://dev.azure.com/", "https://github.com/contoso", "github.com", "a b"] {
            assert_eq!(organization_name(given), None, "{given}");
        }
    }
}
