//! Jira adapter — issue tracking on Cloud and Server/Data Center
//! (Phase 6 part 6j).
//!
//! Jira is the first issue-tracker integration: no git hosting, string
//! issue keys, workflow transitions. It implements `IssueTrackerAdapter`,
//! not `HostingAdapter`.
//!
//! One adapter, two modes picked by the site hostname:
//!
//! - **Cloud** (`*.atlassian.net`): REST API v3, HTTP Basic with the
//!   account email + API token, search via `POST /rest/api/3/search/jql`
//!   (the classic `GET|POST /search` was shut off from 2025-08-01).
//!   Descriptions and comments are documents there, in both directions:
//!   see `adf`.
//! - **Server/DC** (anything else): REST API v2, `Authorization: Bearer
//!   {PAT}` (Jira 8.14+), search via the classic `GET /rest/api/2/search`
//!   (still current on Server — the Cloud shutdown does not apply).
//!
//! OAuth 2.0 (3LO) is deferred: it needs a
//! registered Atlassian app + `api.atlassian.com/ex/jira/{cloudId}`
//! discovery. API tokens remain Atlassian-supported; the 2027-03-01
//! revocation only hits tokens unused for 90 days.
//!
//! The caller owns the async runtime; this crate never spawns or blocks
//! on one.

use std::time::Duration;

use gud_http::{has_login, ADDRESS_WITH_LOGIN};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::adapter::IssueTrackerAdapter;
use crate::adf;
use crate::error::{snippet, unreadable, IntegrationsError};
use crate::models::{
    Comment, Discussion, IssueQuery, IssueState, Label, StatusTransition, TrackerIssue, UserRef,
};
use crate::reading::Reading;

/// Fields requested on every issue read. Lean on purpose: no
/// `comment`/`votes` on lists (payload size), no custom fields
/// (sprints would need the field catalog, which is out of scope).
const ISSUE_FIELDS: &str =
    "summary,description,status,issuetype,project,assignee,creator,labels,created,updated,resolutiondate,priority";

/// Page cap per search (`maxResults`) — Cloud and Server alike, same
/// precedent as the hosting adapters' `$top`/`pagelen` (single page, no
/// cursor loop).
const MAX_PER_PAGE: u64 = 100;

/// Comment page size for `list_comments`.
const COMMENTS_PER_PAGE: usize = 100;

/// Azure/GitHub parity: sending a User-Agent keeps the traffic
/// identifiable.
const USER_AGENT: &str = "GitGud";

/// 30s: Jira Cloud/DC respond fast; slow enough for VPN.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Percent-encode a query component / path segment (RFC3986 unreserved
/// set kept). Issue keys are `[A-Z][A-Z0-9_]*-\d+` in practice; the
/// encoding is the injection guard, not an optimization.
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

/// JQL string literal: escape backslash and double-quote, wrap in
/// quotes. Every interpolated value goes through here: never format
/// a raw caller string into JQL.
fn jql_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Build the JQL for an `IssueQuery`. Clause order:
/// mine, state, project, text — stable so tests and logs diff cleanly.
/// Status clauses: open = `statusCategory != Done`, closed = `statusCategory
/// = Done` (JQL resolves `Done` locale-independently on Cloud and DC),
/// all = no clause.
fn build_jql(query: &IssueQuery) -> String {
    let mut clauses: Vec<String> = Vec::new();
    if query.mine {
        clauses.push("assignee = currentUser()".to_string());
    }
    match query.state {
        Some(IssueState::Open) => clauses.push("statusCategory != Done".to_string()),
        Some(IssueState::Closed) => clauses.push("statusCategory = Done".to_string()),
        None => {}
    }
    if let Some(p) = query.project.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        clauses.push(format!("project = {}", jql_str(p)));
    }
    if let Some(t) = query.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        clauses.push(format!("summary ~ {}", jql_str(t)));
    }
    clauses.join(" AND ")
}

/// statusCategory key → unified state. `done` → Closed; `new`,
/// `indeterminate`, unknown, or absent → Open: an issue is open
/// as long as it is not in the Done category.
fn map_state(category: Option<&str>) -> IssueState {
    match category {
        Some("done") => IssueState::Closed,
        _ => IssueState::Open,
    }
}

pub struct JiraAdapter {
    /// Normalized site URL (scheme required, no trailing slash).
    site_url: String,
    /// `*.atlassian.net` → Cloud mode (Basic + v3 + search/jql).
    cloud: bool,
    /// Cloud account email (Basic-auth username); None in Server mode.
    email: Option<String>,
    token: String,
    /// `{site}/rest/api/3` (Cloud) or `{site}/rest/api/2` (Server).
    api_base: String,
    client: reqwest::Client,
}

/// Manual Debug: `.unwrap()`/`{adapter:?}` in tests and logs must never
/// print the token (crate-wide invariant — the same reason the other
/// adapters have no derived Debug).
impl std::fmt::Debug for JiraAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JiraAdapter")
            .field("site_url", &self.site_url)
            .field("cloud", &self.cloud)
            .field("email", &self.email)
            .field("token", &"[redacted]")
            .field("api_base", &self.api_base)
            .finish()
    }
}

impl JiraAdapter {
    /// Adapter for a Jira site. Cloud vs Server is decided by the
    /// hostname suffix. `email` is required for
    /// Cloud (the Basic-auth username) and ignored for Server.
    pub fn new(
        site_url: impl Into<String>,
        email: Option<String>,
        token: impl Into<String>,
    ) -> Result<Self, IntegrationsError> {
        let site = site_url.into();
        let site = site.trim().trim_end_matches('/').to_string();
        if site.is_empty() {
            return Err(IntegrationsError::Config("Jira site URL is empty".into()));
        }
        if has_login(&site) {
            return Err(IntegrationsError::Config(ADDRESS_WITH_LOGIN.into()));
        }
        let rest = site
            .split_once("://")
            .ok_or_else(|| {
                IntegrationsError::Config(format!(
                    "Jira site URL must include the scheme (https://…): '{site}'"
                ))
            })?
            .1;
        let host = rest.split(['/', ':']).next().unwrap_or("");
        if host.is_empty() {
            return Err(IntegrationsError::Config(format!("Jira site URL has no host: '{site}'")));
        }
        let cloud = host.ends_with(".atlassian.net");
        if cloud {
            let email = email.map(|e| e.trim().to_string()).filter(|e| !e.is_empty()).ok_or_else(|| {
                IntegrationsError::Config(
                    "Jira Cloud needs the account email (the API token's username)".into(),
                )
            })?;
            Self::build(site, Some(email), token, true)
        } else {
            Self::build(site, None, token, false)
        }
    }

    /// Hermetic mock seam — Server mode (Bearer, `/rest/api/2`, GET
    /// `/search`). The mock server is never `*.atlassian.net`, so the
    /// mode must be forced explicitly. Trailing slash optional.
    pub fn with_base_url(
        base_url: impl Into<String>,
        token: impl Into<String>,
    ) -> Result<Self, IntegrationsError> {
        Self::build_normalized(&base_url.into(), None, token, false)
    }

    /// Hermetic mock seam — Cloud mode (Basic `email:token`,
    /// `/rest/api/3`, POST `/search/jql`).
    pub fn with_base_url_cloud(
        base_url: impl Into<String>,
        email: impl Into<String>,
        token: impl Into<String>,
    ) -> Result<Self, IntegrationsError> {
        Self::build_normalized(&base_url.into(), Some(email.into()), token, true)
    }

    fn build_normalized(
        base: &str,
        email: Option<String>,
        token: impl Into<String>,
        cloud: bool,
    ) -> Result<Self, IntegrationsError> {
        let base = base.trim().trim_end_matches('/').to_string();
        if base.is_empty() {
            return Err(IntegrationsError::Config("base_url is empty".into()));
        }
        if cloud {
            let email = email
                .filter(|e| !e.trim().is_empty())
                .ok_or_else(|| IntegrationsError::Config("Jira Cloud needs the account email".into()))?;
            Self::build(base, Some(email), token, true)
        } else {
            Self::build(base, None, token, false)
        }
    }

    fn build(
        site_url: String,
        email: Option<String>,
        token: impl Into<String>,
        cloud: bool,
    ) -> Result<Self, IntegrationsError> {
        let token = token.into();
        if token.trim().is_empty() {
            return Err(IntegrationsError::Config("Jira token is empty".into()));
        }
        let api_version = if cloud { 3 } else { 2 };
        let client = crate::http::client(TIMEOUT)?;
        let api_base = format!("{site_url}/rest/api/{api_version}");
        Ok(Self { site_url, cloud, email, token, api_base, client })
    }

    /// Issue key guard: Jira keys are opaque, but they travel in a path
    /// segment — reject anything that could escape it.
    fn validate_key(key: &str) -> Result<(), IntegrationsError> {
        let key = key.trim();
        if key.is_empty()
            || key.contains('/')
            || key.contains('\\')
            || key.contains('?')
            || key.contains('#')
            || key.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(IntegrationsError::Config(format!("invalid Jira issue key: '{key}'")));
        }
        Ok(())
    }

    /// Build an API URL with percent-encoded query pairs.
    fn build_url(&self, path: &str, query: &[(String, String)]) -> String {
        let mut url = format!("{}{}", self.api_base, path);
        if !query.is_empty() {
            let pairs: Vec<String> = query.iter().map(|(k, v)| format!("{}={}", qv(k), qv(v))).collect();
            url.push('?');
            url.push_str(&pairs.join("&"));
        }
        url
    }

    /// Send one API request with the mode's auth (Basic email:token on
    /// Cloud, Bearer PAT on Server).
    async fn dispatch(
        &self,
        method: reqwest::Method,
        url: String,
        body: Option<Value>,
    ) -> Result<reqwest::Response, IntegrationsError> {
        let mut req = self
            .client
            .request(method, &url)
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/json");
        if self.cloud {
            req = req.basic_auth(self.email.as_deref().unwrap_or(""), Some(&self.token));
        } else {
            req = req.bearer_auth(&self.token);
        }
        if let Some(body) = body {
            req = req.json(&body);
        }
        Ok(req.send().await?)
    }

    /// Request + error normalization + JSON parse. Empty bodies (204
    /// transitions) parse as `Value::Null`. `what` names the resource
    /// for NotFound/BadResponse messages.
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
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        adf::read(&text).map_err(|e| unreadable(what, e, &text, &[&self.token]))
    }

    /// Whom the user reads about: `displayName` on Cloud, where all other
    /// names are gone and `accountId` says nothing, and `name` (username) on a
    /// server. Avatars: the 32x32 variant.
    fn user_ref(&self, user: &JiraUser) -> UserRef {
        let pick = |v: &Option<String>| v.as_deref().filter(|s| !s.trim().is_empty()).map(str::to_string);
        let account = pick(&user.account_id);
        let cloud = account.is_some().then(|| pick(&user.display_name)).flatten();
        let login = cloud
            .or(account)
            .or_else(|| pick(&user.name))
            .or_else(|| pick(&user.display_name))
            .unwrap_or_else(|| "unknown".to_string());
        UserRef { login, avatar_url: user.avatar_urls.get("32x32").cloned() }
    }

    /// Wire issue → unified model. `None` when the payload is missing
    /// the pieces every list row needs (key/summary): an
    /// unreadable issue is dropped from a page rather than failing its
    /// siblings.
    fn normalize_issue(&self, raw: JiraIssue) -> Option<TrackerIssue> {
        let fields = raw.fields?;
        let title = fields.summary?;
        // Compute the web URL before `key` moves into the model.
        let key = raw.key;
        let url = format!("{}/browse/{}", self.site_url, qv(&key));
        let status = fields.status.as_ref();
        let category = status.and_then(|s| s.status_category.as_ref()).and_then(|c| c.key.as_deref());
        let (project_key, project_name) = fields
            .project
            .as_ref()
            .map(|p| (p.key.clone().unwrap_or_default(), p.name.clone().unwrap_or_default()))
            .unwrap_or_default();
        let transitions = raw
            .transitions
            .into_iter()
            .filter_map(|t| {
                let to = t.to?;
                Some(StatusTransition {
                    id: t.id,
                    name: t.name.unwrap_or_default(),
                    to_status: to.name.unwrap_or_default(),
                    to_category: to.status_category.and_then(|c| c.key).unwrap_or_default(),
                })
            })
            .collect();
        Some(TrackerIssue {
            key,
            title,
            state: map_state(category),
            status: status.and_then(|s| s.name.clone()).unwrap_or_default(),
            status_category: category.unwrap_or_default().to_string(),
            issue_type: fields.issuetype.and_then(|t| t.name).unwrap_or_default(),
            project_key,
            project_name,
            author: fields
                .creator
                .as_ref()
                .map(|u| self.user_ref(u))
                .unwrap_or(UserRef { login: "unknown".to_string(), avatar_url: None }),
            assignee: fields.assignee.as_ref().map(|u| self.user_ref(u)),
            created_at: fields.created.unwrap_or_default(),
            updated_at: fields.updated.unwrap_or_default(),
            url,
            labels: fields.labels.into_iter().map(|name| Label { name, color: String::new() }).collect(),
            description: fields.description.as_ref().and_then(adf::plain),
            transitions,
        })
    }

    fn normalize_comment(&self, raw: JiraComment) -> Comment {
        Comment {
            id: raw.id.unwrap_or_default(),
            author: raw
                .author
                .as_ref()
                .map(|u| self.user_ref(u))
                .unwrap_or(UserRef { login: "unknown".to_string(), avatar_url: None }),
            body: raw.body.as_ref().and_then(adf::plain).unwrap_or_default(),
            created_at: raw.created.unwrap_or_default(),
        }
    }
}

#[async_trait::async_trait]
impl IssueTrackerAdapter for JiraAdapter {
    fn provider_id(&self) -> &'static str {
        "jira"
    }

    /// `GET /myself` — Cloud answers `accountId`, Server `name`
    /// (username). Both carry `displayName` + `avatarUrls`.
    async fn whoami(&self) -> Result<UserRef, IntegrationsError> {
        let v = self.call(reqwest::Method::GET, "/myself", &[], None, "current user").await?;
        Ok(self.user_ref(&serde_json::from_value(v).unwrap_or_default()))
    }

    /// One search page: Cloud POSTs the JQL in
    /// the body (`/search/jql` — the classic endpoints are gone),
    /// Server GETs it as a query parameter (classic `/search`, still
    /// current on Server/DC).
    async fn list_issues(
        &self,
        query: &IssueQuery,
        limit: usize,
    ) -> Result<Vec<TrackerIssue>, IntegrationsError> {
        let jql = build_jql(query);
        let max = (limit as u64).clamp(1, MAX_PER_PAGE);
        let raw = if self.cloud {
            // An empty query is refused there. This one is every issue.
            let jql = if jql.is_empty() { "project is not EMPTY".to_string() } else { jql };
            let body = json!({
                "jql": jql,
                "maxResults": max,
                "fields": ISSUE_FIELDS.split(',').collect::<Vec<_>>(),
            });
            self.call(reqwest::Method::POST, "/search/jql", &[], Some(body), "issue search").await?
        } else {
            let q = vec![
                ("jql".to_string(), jql),
                ("maxResults".to_string(), max.to_string()),
                ("fields".to_string(), ISSUE_FIELDS.to_string()),
            ];
            self.call(reqwest::Method::GET, "/search", &q, None, "issue search").await?
        };
        let issues = raw.get("issues").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(issues
            .into_iter()
            .filter_map(|v| serde_json::from_value::<JiraIssue>(v).ok())
            .filter_map(|i| self.normalize_issue(i))
            .collect())
    }

    /// `GET /issue/{key}` with `expand=transitions` — the transitions
    /// ride the detail read, so the UI dropdown
    /// needs no second request.
    async fn get_issue(&self, key: &str) -> Result<TrackerIssue, IntegrationsError> {
        Self::validate_key(key)?;
        let key = key.trim();
        let q = vec![
            ("fields".to_string(), ISSUE_FIELDS.to_string()),
            ("expand".to_string(), "transitions".to_string()),
        ];
        let raw = self
            .call(reqwest::Method::GET, &format!("/issue/{}", qv(key)), &q, None, &format!("issue {key}"))
            .await?;
        let issue: JiraIssue = serde_json::from_value(raw)
            .map_err(|e| IntegrationsError::BadResponse(format!("issue {key}: {e}")))?;
        self.normalize_issue(issue)
            .ok_or_else(|| IntegrationsError::BadResponse(format!("issue {key}: unexpected shape")))
    }

    /// `GET /issue/{key}/transitions` — the workflow's available moves
    /// from the current status.
    async fn list_transitions(&self, key: &str) -> Result<Vec<StatusTransition>, IntegrationsError> {
        Self::validate_key(key)?;
        let key = key.trim();
        let raw = self
            .call(
                reqwest::Method::GET,
                &format!("/issue/{}/transitions", qv(key)),
                &[],
                None,
                &format!("transitions of {key}"),
            )
            .await?;
        let list = raw.get("transitions").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(list
            .into_iter()
            .filter_map(|t| {
                let id = t.get("id")?.as_str()?.to_string();
                let to = t.get("to")?;
                Some(StatusTransition {
                    name: t.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
                    to_status: to.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
                    to_category: to
                        .pointer("/statusCategory/key")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    id,
                })
            })
            .collect())
    }

    /// `POST /issue/{key}/transitions` with `{"transition":{"id"}}` —
    /// 2xx (204 in practice) means the workflow accepted the move
    /// (fire-and-confirm, the Azure merge precedent). A 400 carries
    /// `errorMessages` (invalid transition id, missing fields) and
    /// surfaces as `Http { 400, body }`.
    async fn transition_issue(&self, key: &str, transition_id: &str) -> Result<(), IntegrationsError> {
        Self::validate_key(key)?;
        let key = key.trim();
        let id = transition_id.trim();
        if id.is_empty() {
            return Err(IntegrationsError::Config("transition id is empty".into()));
        }
        let body = json!({ "transition": { "id": id } });
        self.call(
            reqwest::Method::POST,
            &format!("/issue/{}/transitions", qv(key)),
            &[],
            Some(body),
            &format!("transition {key}"),
        )
        .await?;
        Ok(())
    }

    /// `POST /issue/{key}/comment`. Empty bodies are rejected before the
    /// request.
    async fn add_comment(&self, key: &str, body: &str) -> Result<Comment, IntegrationsError> {
        Self::validate_key(key)?;
        let key = key.trim();
        if body.trim().is_empty() {
            return Err(IntegrationsError::Config("comment body is empty".into()));
        }
        let sent = if self.cloud { adf::document(body) } else { body.into() };
        let raw = self
            .call(
                reqwest::Method::POST,
                &format!("/issue/{}/comment", qv(key)),
                &[],
                Some(json!({ "body": sent })),
                "comment",
            )
            .await?;
        // It is there now. An answer that cannot be read is no reason to have it
        // sent once more.
        let mut comment = self.normalize_comment(serde_json::from_value(raw).unwrap_or_default());
        if comment.body.is_empty() {
            comment.body = body.trim().to_string();
        }
        Ok(comment)
    }

    /// `GET /issue/{key}/comment`, page after page, the newest first.
    async fn list_comments(&self, key: &str) -> Result<Discussion, IntegrationsError> {
        Self::validate_key(key)?;
        let key = key.trim();
        let path = format!("/issue/{}/comment", qv(key));
        let what = format!("comments of {key}");
        let mut order = "-created";
        let (mut reading, mut start) = (Reading::new(), 0);
        loop {
            let query = [
                ("orderBy", order.to_string()),
                ("startAt", start.to_string()),
                ("maxResults", COMMENTS_PER_PAGE.to_string()),
            ];
            let query = query.map(|(name, value)| (name.to_string(), value));
            let raw = match self.call(reqwest::Method::GET, &path, &query, None, &what).await {
                // Documented for Jira Cloud only.
                Err(IntegrationsError::Http { status: 400, .. }) if order != "created" => {
                    order = "created";
                    continue;
                }
                answer => answer?,
            };
            let page = raw.get("comments").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
            start += page.len();
            // `total` can be wrong. It only saves the question for an empty page
            // when this one is not full either.
            let total = raw.get("total").and_then(Value::as_u64);
            let is_end = page.len() < COMMENTS_PER_PAGE && total.is_some_and(|total| start as u64 >= total);
            let is_last = page.is_empty() || is_end;
            let comments = page.iter().map(|comment| {
                let comment = JiraComment::deserialize(comment).ok().map(|raw| self.normalize_comment(raw));
                (comment.as_ref().map(|comment| comment.id.clone()).unwrap_or_default(), comment)
            });
            if !reading.goes_on(comments) || is_last {
                return Ok(reading.end(is_last));
            }
        }
    }
}

/// Status → `IntegrationsError` (normalization layer —
/// same mapping as every other adapter; token never in the text).
fn map_error(status: u16, body: &str, what: &str, secrets: &[&str]) -> IntegrationsError {
    match status {
        401 | 403 => IntegrationsError::Auth { status },
        429 => IntegrationsError::RateLimited { reset: None },
        404 => IntegrationsError::NotFound { what: what.to_string() },
        _ => IntegrationsError::Http { status, body: snippet(body, secrets) },
    }
}

// ---- Jira wire shapes (subset of REST API v2/v3) ----

/// A field with another form than it should have counts as missing. The rest of
/// its issue can still be shown.
fn or_default<'de, D, T>(json: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    Ok(serde_json::from_value(Value::deserialize(json)?).unwrap_or_default())
}

/// An issue as the search/issue endpoints return it. Optional fields
/// are the ones a field configuration can hide — Jira omits them
/// rather than sending empty.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JiraIssue {
    key: String,
    #[serde(default)]
    fields: Option<JiraIssueFields>,
    /// Present when `expand=transitions` was requested.
    #[serde(default, deserialize_with = "or_default")]
    transitions: Vec<JiraTransition>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JiraIssueFields {
    #[serde(default, deserialize_with = "or_default")]
    summary: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    description: Option<Value>,
    #[serde(default, deserialize_with = "or_default")]
    status: Option<JiraStatus>,
    #[serde(default, deserialize_with = "or_default")]
    issuetype: Option<JiraNamed>,
    #[serde(default, deserialize_with = "or_default")]
    project: Option<JiraProject>,
    #[serde(default, deserialize_with = "or_default")]
    assignee: Option<JiraUser>,
    #[serde(default, deserialize_with = "or_default")]
    creator: Option<JiraUser>,
    #[serde(default, deserialize_with = "or_default")]
    labels: Vec<String>,
    #[serde(default, deserialize_with = "or_default")]
    created: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    updated: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JiraStatus {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    status_category: Option<JiraStatusCategory>,
}

/// `key` is the locale-independent one: `new` | `indeterminate` |
/// `done` (or absent = "No Category").
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JiraStatusCategory {
    #[serde(default)]
    key: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JiraNamed {
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JiraProject {
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

/// Cloud identity is `accountId` (+ empty `name`/`key`); Server's is
/// `name` (username) + `key`. `displayName` is present on both.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JiraUser {
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    avatar_urls: std::collections::HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JiraTransition {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    to: Option<JiraTransitionTo>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JiraTransitionTo {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    status_category: Option<JiraStatusCategory>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JiraComment {
    /// Numeric string on the wire ("10000").
    #[serde(default, deserialize_with = "or_default")]
    id: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    author: Option<JiraUser>,
    #[serde(default, deserialize_with = "or_default")]
    body: Option<Value>,
    #[serde(default, deserialize_with = "or_default")]
    created: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(mine: bool, state: Option<IssueState>, project: Option<&str>, text: Option<&str>) -> IssueQuery {
        IssueQuery { mine, state, project: project.map(str::to_string), text: text.map(str::to_string) }
    }

    #[test]
    fn jql_clauses_and_order() {
        assert_eq!(
            build_jql(&q(true, Some(IssueState::Open), None, None)),
            "assignee = currentUser() AND statusCategory != Done"
        );
        assert_eq!(build_jql(&q(false, Some(IssueState::Closed), None, None)), "statusCategory = Done");
        assert_eq!(build_jql(&q(false, None, None, None)), "");
        assert_eq!(build_jql(&q(false, None, Some("GUD"), None)), "project = \"GUD\"");
        assert_eq!(build_jql(&q(false, None, None, Some("login crash"))), "summary ~ \"login crash\"");
        assert_eq!(
            build_jql(&q(true, Some(IssueState::Open), Some("GUD"), Some("bug"))),
            "assignee = currentUser() AND statusCategory != Done AND project = \"GUD\" AND summary ~ \"bug\""
        );
    }

    #[test]
    fn jql_escapes_interpolated_values() {
        // Quote + backslash in a text search must not break out of the
        // literal (every interpolation escaped).
        let jql = build_jql(&q(false, None, None, Some("say \"hi\" \\ now")));
        assert_eq!(jql, "summary ~ \"say \\\"hi\\\" \\\\ now\"");
        let jql = build_jql(&q(false, None, Some("PRO J"), None));
        assert_eq!(jql, "project = \"PRO J\"");
    }

    #[test]
    fn blank_project_and_text_are_dropped() {
        assert_eq!(build_jql(&q(false, None, Some("  "), Some("\t"))), "");
    }

    #[test]
    fn status_category_maps_to_state() {
        assert_eq!(map_state(Some("done")), IssueState::Closed);
        assert_eq!(map_state(Some("new")), IssueState::Open);
        assert_eq!(map_state(Some("indeterminate")), IssueState::Open);
        assert_eq!(map_state(Some("weird")), IssueState::Open);
        assert_eq!(map_state(None), IssueState::Open);
    }

    #[test]
    fn site_url_detection() {
        // Cloud: *.atlassian.net (with port/path variants).
        let a =
            JiraAdapter::new("https://acme.atlassian.net", Some("me@acme".into()), "t".to_string()).unwrap();
        assert!(a.cloud);
        assert_eq!(a.api_base, "https://acme.atlassian.net/rest/api/3");
        let b =
            JiraAdapter::new("https://acme.atlassian.net/", Some("me@acme".into()), "t".to_string()).unwrap();
        assert_eq!(b.site_url, "https://acme.atlassian.net");
        // Server: anything else.
        let c = JiraAdapter::new("https://jira.corp.example", None, "t".to_string()).unwrap();
        assert!(!c.cloud);
        assert_eq!(c.api_base, "https://jira.corp.example/rest/api/2");
        // Cloud without email is a config error before any request.
        let err = JiraAdapter::new("https://acme.atlassian.net", None, "t".to_string()).unwrap_err();
        assert!(err.to_string().contains("email"), "{err}");
        // Missing scheme / empty / no host.
        assert!(JiraAdapter::new("acme.atlassian.net", None, "t".to_string()).is_err());
        assert!(JiraAdapter::new("", None, "t".to_string()).is_err());
        assert!(JiraAdapter::new("https://", None, "t".to_string()).is_err());
        // Empty token.
        assert!(JiraAdapter::new("https://jira.corp.example", None, "  ".to_string()).is_err());
    }

    #[test]
    fn issue_key_guard() {
        assert!(JiraAdapter::validate_key("GUD-123").is_ok());
        assert!(JiraAdapter::validate_key(" GUD-123 ").is_ok());
        assert!(JiraAdapter::validate_key("GUD-1/../secret").is_err());
        assert!(JiraAdapter::validate_key("GUD-123?x=1").is_err());
        assert!(JiraAdapter::validate_key("GUD 123").is_err());
        assert!(JiraAdapter::validate_key("").is_err());
    }

    #[test]
    fn qv_encodes() {
        assert_eq!(qv("GUD-123"), "GUD-123");
        assert_eq!(qv("a b&c=d"), "a%20b%26c%3Dd");
    }

    #[test]
    fn people_have_the_name_that_is_read() {
        let a = JiraAdapter::with_base_url("http://127.0.0.1:1", "t").unwrap();
        let cloud_user: JiraUser = serde_json::from_str(
            r#"{"accountId":"5b10abc","name":"","key":"","displayName":"Mia","avatarUrls":{"32x32":"https://x/32"}}"#,
        )
        .unwrap();
        assert_eq!(a.user_ref(&cloud_user).login, "Mia");
        let server_user: JiraUser =
            serde_json::from_str(r#"{"name":"admin","displayName":"Admin","emailAddress":""}"#).unwrap();
        assert_eq!(a.user_ref(&server_user).login, "admin");
        let bare: JiraUser = serde_json::from_str(r#"{"displayName":"Nobody"}"#).unwrap();
        assert_eq!(a.user_ref(&bare).login, "Nobody");
        let empty: JiraUser = serde_json::from_str("{}").unwrap();
        assert_eq!(a.user_ref(&empty).login, "unknown");
    }

    #[test]
    fn a_comment_keeps_its_id_or_has_none() {
        let a = JiraAdapter::with_base_url("http://127.0.0.1:1", "t").unwrap();
        let c: JiraComment = serde_json::from_str(r#"{"id":"10000","body":"hi"}"#).unwrap();
        assert_eq!(a.normalize_comment(c).id, "10000");
        let c: JiraComment = serde_json::from_str(r#"{"body":"hi"}"#).unwrap();
        assert_eq!(a.normalize_comment(c).id, "");
    }

    #[test]
    fn normalize_issue_maps_wire_shape() {
        let a =
            JiraAdapter::new("https://acme.atlassian.net/", Some("me@acme".into()), "t".to_string()).unwrap();
        let raw: JiraIssue = serde_json::from_str(
            r#"{
                "key": "GUD-7",
                "fields": {
                    "summary": "Login crashes",
                    "description": "stack trace here",
                    "status": {"name": "In Progress", "statusCategory": {"key": "indeterminate", "name": "In Progress"}},
                    "issuetype": {"name": "Bug"},
                    "project": {"key": "GUD", "name": "GitGud"},
                    "assignee": {"accountId": "5b10abc", "displayName": "Mia", "avatarUrls": {}},
                    "creator": {"accountId": "5b10xyz", "displayName": "Sam", "avatarUrls": {}},
                    "labels": ["regression"],
                    "created": "2026-12-01T10:00:00.000+0000",
                    "updated": "2026-12-02T11:00:00.000+0000"
                }
            }"#,
        )
        .unwrap();
        let issue = a.normalize_issue(raw).unwrap();
        assert_eq!(issue.key, "GUD-7");
        assert_eq!(issue.title, "Login crashes");
        assert_eq!(issue.state, IssueState::Open);
        assert_eq!(issue.status, "In Progress");
        assert_eq!(issue.status_category, "indeterminate");
        assert_eq!(issue.issue_type, "Bug");
        assert_eq!(issue.project_key, "GUD");
        assert_eq!(issue.author.login, "Sam");
        assert_eq!(issue.assignee.as_ref().unwrap().login, "Mia");
        assert_eq!(issue.labels[0].name, "regression");
        assert_eq!(issue.url, "https://acme.atlassian.net/browse/GUD-7");
        assert_eq!(issue.description.as_deref(), Some("stack trace here"));
        assert!(issue.transitions.is_empty());

        // Done category → Closed; missing optionals don't panic.
        let raw: JiraIssue = serde_json::from_str(
            r#"{"key":"GUD-8","fields":{"summary":"Done thing","status":{"name":"Done","statusCategory":{"key":"done"}}}}"#,
        )
        .unwrap();
        let issue = a.normalize_issue(raw).unwrap();
        assert_eq!(issue.state, IssueState::Closed);
        assert_eq!(issue.status_category, "done");
        assert_eq!(issue.author.login, "unknown");
        assert_eq!(issue.created_at, "");
        assert!(issue.description.is_none());
    }

    #[test]
    fn normalize_issue_skips_unreadable() {
        let a = JiraAdapter::with_base_url("http://127.0.0.1:1", "t").unwrap();
        // No fields at all.
        let raw: JiraIssue = serde_json::from_str(r#"{"key":"GUD-9"}"#).unwrap();
        assert!(a.normalize_issue(raw).is_none());
        // Fields but no summary.
        let raw: JiraIssue = serde_json::from_str(r#"{"key":"GUD-9","fields":{}}"#).unwrap();
        assert!(a.normalize_issue(raw).is_none());
    }

    /// Jira leaves out what is not there, and proxies in front of it write null.
    #[test]
    fn an_issue_with_null_for_a_list_is_read() {
        let a = JiraAdapter::with_base_url("http://127.0.0.1:1", "t").unwrap();
        let raw: JiraIssue = serde_json::from_str(
            r#"{"key":"GUD-1","fields":{"summary":"x","assignee":{"displayName":"Mia","avatarUrls":null}},"transitions":null}"#,
        )
        .unwrap();
        let issue = a.normalize_issue(raw).unwrap();
        assert!(issue.transitions.is_empty());
        assert_eq!(issue.assignee.unwrap().login, "Mia");
    }

    #[test]
    fn normalize_issue_parses_transitions() {
        let a = JiraAdapter::with_base_url("http://127.0.0.1:1", "t").unwrap();
        let raw: JiraIssue = serde_json::from_str(
            r#"{
                "key": "GUD-1",
                "fields": {"summary": "x", "status": {"name": "To Do", "statusCategory": {"key": "new"}}},
                "transitions": [
                    {"id": "11", "name": "Start Progress", "to": {"name": "In Progress", "statusCategory": {"key": "indeterminate"}}},
                    {"id": "21", "name": "Done", "to": {"name": "Done", "statusCategory": {"key": "done"}}}
                ]
            }"#,
        )
        .unwrap();
        let issue = a.normalize_issue(raw).unwrap();
        assert_eq!(issue.transitions.len(), 2);
        assert_eq!(issue.transitions[0].id, "11");
        assert_eq!(issue.transitions[0].to_status, "In Progress");
        assert_eq!(issue.transitions[0].to_category, "indeterminate");
        assert_eq!(issue.transitions[1].to_category, "done");
    }
}
