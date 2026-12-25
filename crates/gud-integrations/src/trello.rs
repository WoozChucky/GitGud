//! Trello adapter — issue tracking on boards (Phase 6 part
//! 6k).
//!
//! Trello is the second `IssueTrackerAdapter` (after Jira):
//! cards are issues, **boards are the scope**, and a card's **list**
//! (column) is its status.
//!
//! Auth is Trello's classic key+token flow: every
//! request carries `key={API_KEY}&token={TOKEN}` query params. The API
//! key is an account-level identifier — Trello's own docs say it "is ok
//! … to be publicly available" — while the token is the credential; the
//! token comes from the self-service authorize page, so no app
//! registration or redirect server is needed (no-account stance).
//!
//! The caller owns the async runtime; this crate never spawns or blocks
//! on one.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::adapter::IssueTrackerAdapter;
use crate::error::{snippet, IntegrationsError};
use crate::models::{Comment, IssueQuery, IssueState, Label, StatusTransition, TrackerIssue, UserRef};

/// Single-page cap for board card lists (deviation 3: Trello returns
/// whole boards; the adapter slices to `limit`).
const MAX_PER_PAGE: usize = 1000;

/// Comment page size for `list_comments` (single page; Trello's
/// actions endpoint pages at 1000 by default — one page is plenty for
/// a card discussion).
const COMMENTS_PER_PAGE: u32 = 100;

/// Azure/GitHub/Jira parity: sending a User-Agent keeps the traffic
/// identifiable.
const USER_AGENT: &str = "GitGud";

/// Where the interface of Trello is.
pub const API: &str = "https://api.trello.com/1";

/// 30s: Trello responds fast; slow enough for flaky links.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Percent-encode a query component / path segment (RFC3986 unreserved
/// set kept — same as the Jira adapter). Card/list/board ids are
/// 24-char hex in practice; the encoding is the injection guard.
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

/// A board in the member's board list (public: the `trello_boards`
/// app command and `gud trello boards` serialize these).
#[derive(Debug, Clone, Serialize)]
pub struct TrelloBoard {
    pub id: String,
    pub name: String,
    /// Web URL (`https://trello.com/b/…`).
    pub url: String,
}

pub struct TrelloAdapter {
    /// `{base}` — `https://api.trello.com/1` in production; the mock
    /// seam points this at a 127.0.0.1 listener.
    api_base: String,
    /// API key (public identifier — Trello docs: ok to be public).
    key: String,
    /// User token (the secret; never in errors or Debug output).
    token: String,
    client: reqwest::Client,
}

/// Manual Debug: `.unwrap()`/`{adapter:?}` in tests and logs must never
/// print the token (crate-wide invariant — the same reason the other
/// adapters have no derived Debug).
impl std::fmt::Debug for TrelloAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrelloAdapter")
            .field("api_base", &self.api_base)
            .field("key", &self.key)
            .field("token", &"[redacted]")
            .finish()
    }
}

impl TrelloAdapter {
    /// Adapter for Trello Cloud. Both the API key and the user token
    /// are required.
    pub fn new(api_key: impl Into<String>, token: impl Into<String>) -> Result<Self, IntegrationsError> {
        Self::build(API, api_key, token)
    }

    /// Hermetic mock seam — points the adapter at a test server. The
    /// `/1` version prefix is the caller's (mocks serve bare paths).
    pub fn with_base_url(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        token: impl Into<String>,
    ) -> Result<Self, IntegrationsError> {
        Self::build(&base_url.into(), api_key, token)
    }

    fn build(
        api_base: &str,
        api_key: impl Into<String>,
        token: impl Into<String>,
    ) -> Result<Self, IntegrationsError> {
        let base = api_base.trim().trim_end_matches('/').to_string();
        if base.is_empty() {
            return Err(IntegrationsError::Config("Trello base URL is empty".into()));
        }
        let key = api_key.into();
        if key.trim().is_empty() {
            return Err(IntegrationsError::Config(
                "Trello API key is empty — create one at https://trello.com/app-key".into(),
            ));
        }
        let token = token.into();
        if token.trim().is_empty() {
            return Err(IntegrationsError::Config(
                "Trello token is empty — authorize it via the trello.com/1/authorize page".into(),
            ));
        }
        let client = crate::http::client(TIMEOUT)?;
        Ok(Self { api_base: base, key: key.trim().to_string(), token: token.trim().to_string(), client })
    }

    /// Card id guard: TrelloIDs are 24-char hex, but they travel in a
    /// path segment — reject anything that could escape it (the Jira
    /// key-guard precedent).
    fn validate_id(id: &str) -> Result<(), IntegrationsError> {
        let id = id.trim();
        if id.is_empty()
            || id.contains('/')
            || id.contains('\\')
            || id.contains('?')
            || id.contains('#')
            || id.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(IntegrationsError::Config(format!("invalid Trello card id: '{id}'")));
        }
        Ok(())
    }

    /// Build an API URL: path + `key`/`token` (always, in that order) +
    /// the call's extra query pairs, all percent-encoded.
    fn build_url(&self, path: &str, query: &[(String, String)]) -> String {
        let mut url = format!("{}{}", self.api_base, path);
        let mut pairs =
            vec![("key".to_string(), self.key.clone()), ("token".to_string(), self.token.clone())];
        pairs.extend_from_slice(query);
        let qs: Vec<String> = pairs.iter().map(|(k, v)| format!("{}={}", qv(k), qv(v))).collect();
        url.push('?');
        url.push_str(&qs.join("&"));
        url
    }

    /// Request + error normalization + JSON parse. Empty bodies parse
    /// as `Value::Null`. `what` names the resource for NotFound/
    /// BadResponse messages.
    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &[(String, String)],
        body: Option<Value>,
        what: &str,
    ) -> Result<Value, IntegrationsError> {
        let url = self.build_url(path, query);
        let req = self
            .client
            .request(method, &url)
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/json");
        let req = if let Some(body) = body { req.json(&body) } else { req };
        let resp = req.send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(map_error(status.as_u16(), &text, what));
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text)
            .map_err(|e| IntegrationsError::BadResponse(format!("{what}: {e}: {}", snippet(&text))))
    }

    fn user_ref(
        &self,
        username: Option<&str>,
        full_name: Option<&str>,
        id: Option<&str>,
        avatar: Option<&str>,
    ) -> UserRef {
        let pick = |v: Option<&str>| v.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let login = pick(username)
            .or_else(|| pick(full_name))
            .or_else(|| pick(id))
            .unwrap_or_else(|| "unknown".to_string());
        UserRef { login, avatar_url: pick(avatar) }
    }

    /// A board's open lists as ordered `(id, name)` pairs (one call per
    /// list_issues / get_issue / list_transitions — boards have few
    /// lists; order is the board's own list order).
    async fn board_lists(&self, board_id: &str) -> Result<Vec<(String, String)>, IntegrationsError> {
        let q = vec![("filter".to_string(), "open".to_string())];
        let raw = self
            .call(reqwest::Method::GET, &format!("/boards/{}/lists", qv(board_id)), &q, None, "board lists")
            .await?;
        let mut out = Vec::new();
        if let Some(lists) = raw.as_array() {
            for l in lists {
                let id = l.get("id").and_then(Value::as_str).unwrap_or_default();
                let name = l.get("name").and_then(Value::as_str).unwrap_or_default();
                if !id.is_empty() {
                    out.push((id.to_string(), name.to_string()));
                }
            }
        }
        Ok(out)
    }

    /// idList → list name map (status resolution for `normalize_card`).
    fn names_map(lists: &[(String, String)]) -> std::collections::HashMap<String, String> {
        lists.iter().cloned().collect()
    }

    /// Open lists minus the card's current list, as status transitions
    /// (a move to the same list is a no-op).
    fn transitions_for(lists: &[(String, String)], current_list: Option<&str>) -> Vec<StatusTransition> {
        lists
            .iter()
            .filter(|(id, _)| current_list != Some(id.as_str()))
            .map(|(id, name)| StatusTransition {
                name: name.clone(),
                to_status: name.clone(),
                to_category: "open".to_string(),
                id: id.clone(),
            })
            .collect()
    }

    /// Wire card → unified model. `list_names` resolves the status
    /// (the list name); the
    /// current list is excluded from `transitions` (a move to the same
    /// list is a no-op). Cards missing id/name are dropped from pages
    /// (the Jira normalizeIssuePage precedent).
    fn normalize_card(
        &self,
        raw: TrelloCard,
        list_names: &std::collections::HashMap<String, String>,
    ) -> Option<TrackerIssue> {
        let title = raw.name?;
        let list_name = raw.id_list.as_deref().and_then(|id| list_names.get(id)).cloned().unwrap_or_default();
        let closed = raw.closed;
        let url = raw
            .url
            .or(raw.short_url)
            .or_else(|| raw.short_link.as_deref().map(|s| format!("https://trello.com/c/{s}")))
            .unwrap_or_default();
        let labels = raw
            .labels
            .into_iter()
            .filter_map(|l| match l {
                TrelloLabel::Obj { name, color } => {
                    Some(Label { name: name?, color: color.unwrap_or_default() })
                }
                TrelloLabel::Id(_) => None, // bare label ids carry nothing displayable
            })
            .collect();
        let assignee = raw.members.first().map(|m| {
            self.user_ref(
                m.username.as_deref(),
                m.full_name.as_deref(),
                m.id.as_deref(),
                m.avatar_url.as_deref(),
            )
        });
        Some(TrackerIssue {
            key: raw.id,
            title,
            state: if closed { IssueState::Closed } else { IssueState::Open },
            status: list_name,
            status_category: if closed { "done".to_string() } else { "open".to_string() },
            issue_type: String::new(),
            project_key: String::new(),
            project_name: String::new(),
            // Cards don't expose their creator (deviation 5).
            author: UserRef { login: "unknown".to_string(), avatar_url: None },
            assignee,
            created_at: String::new(),
            updated_at: raw.date_last_activity.unwrap_or_default(),
            url,
            labels,
            description: raw.desc,
            transitions: Vec::new(),
        })
    }

    fn action_to_comment(&self, raw: &Value) -> Comment {
        Comment {
            // Trello action ids are 24-char hex — unparseable as u64,
            // degrade to 0 (deviation 7, the Jira precedent).
            id: raw.get("id").and_then(Value::as_str).and_then(|s| s.parse().ok()).unwrap_or(0),
            author: {
                let mc = raw.get("memberCreator");
                self.user_ref(
                    mc.and_then(|m| m.get("username")).and_then(Value::as_str),
                    mc.and_then(|m| m.get("fullName")).and_then(Value::as_str),
                    mc.and_then(|m| m.get("id")).and_then(Value::as_str),
                    mc.and_then(|m| m.get("avatarUrl")).and_then(Value::as_str),
                )
            },
            body: raw.pointer("/data/text").and_then(Value::as_str).unwrap_or_default().to_string(),
            created_at: raw.get("date").and_then(Value::as_str).unwrap_or_default().to_string(),
        }
    }

    /// The member's open boards (`GET /members/me/boards?filter=open`).
    /// Public beyond the trait: the board picker is Trello's scope
    /// selector.
    pub async fn boards(&self) -> Result<Vec<TrelloBoard>, IntegrationsError> {
        let q = vec![("filter".to_string(), "open".to_string())];
        let raw = self.call(reqwest::Method::GET, "/members/me/boards", &q, None, "board list").await?;
        let list = raw.as_array().cloned().unwrap_or_default();
        Ok(list
            .iter()
            .filter_map(|b| {
                let id = b.get("id")?.as_str()?.to_string();
                Some(TrelloBoard {
                    name: b.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
                    url: b
                        .get("url")
                        .or_else(|| b.get("shortUrl"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    id,
                })
            })
            .collect())
    }
}

#[async_trait::async_trait]
impl IssueTrackerAdapter for TrelloAdapter {
    fn provider_id(&self) -> &'static str {
        "trello"
    }

    /// `GET /members/me` — `username` is the stable handle; `fullName`
    /// is display, `id` the last resort.
    async fn whoami(&self) -> Result<UserRef, IntegrationsError> {
        let v = self.call(reqwest::Method::GET, "/members/me", &[], None, "current user").await?;
        Ok(self.user_ref(
            v.get("username").and_then(Value::as_str),
            v.get("fullName").and_then(Value::as_str),
            v.get("id").and_then(Value::as_str),
            v.get("avatarUrl").and_then(Value::as_str),
        ))
    }

    /// Board-scoped card list: `IssueQuery.project`
    /// carries the board id (the scope-container widening). State maps
    /// to the plain / `/closed` endpoint pair; "all" merges both
    /// client-side (deviation 6). `text` filters name+desc
    /// case-insensitively; everything sorts by `dateLastActivity` desc.
    async fn list_issues(
        &self,
        query: &IssueQuery,
        limit: usize,
    ) -> Result<Vec<TrackerIssue>, IntegrationsError> {
        let board = query.project.as_deref().map(str::trim).filter(|b| !b.is_empty()).ok_or_else(|| {
            IntegrationsError::Config(
                "Trello lists are board-scoped — pick a board (`gud trello boards` lists them)".into(),
            )
        })?;
        let board = board.to_string();
        // Board name for project_name (one small call per list).
        let board_raw =
            self.call(reqwest::Method::GET, &format!("/boards/{}", qv(&board)), &[], None, "board").await?;
        let board_name = board_raw.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        let lists = self.board_lists(&board).await?;
        let list_names = Self::names_map(&lists);

        let mut cards: Vec<TrelloCard> = Vec::new();
        let want_open = !matches!(query.state, Some(IssueState::Closed));
        let want_closed = !matches!(query.state, Some(IssueState::Open));
        if want_open {
            let raw = self
                .call(
                    reqwest::Method::GET,
                    &format!("/boards/{}/cards", qv(&board)),
                    &[],
                    None,
                    "board cards",
                )
                .await?;
            if let Some(arr) = raw.as_array() {
                cards.extend(arr.iter().filter_map(|v| serde_json::from_value::<TrelloCard>(v.clone()).ok()));
            }
        }
        if want_closed {
            // The current spec's filtered-cards form (the legacy
            // `filter` query param is undocumented there — deviation 2,
            // live-verify item).
            let raw = self
                .call(
                    reqwest::Method::GET,
                    &format!("/boards/{}/cards/closed", qv(&board)),
                    &[],
                    None,
                    "board cards (closed)",
                )
                .await?;
            if let Some(arr) = raw.as_array() {
                cards.extend(arr.iter().filter_map(|v| serde_json::from_value::<TrelloCard>(v.clone()).ok()));
            }
        }

        let text = query.text.as_deref().map(str::trim).filter(|t| !t.is_empty());
        let mut out: Vec<TrackerIssue> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for c in cards {
            let Some(issue) = self.normalize_card(c, &list_names) else { continue };
            // Dedup by id: the open/closed endpoints are disjoint in
            // practice, but a merge read must never double-list.
            if !seen.insert(issue.key.clone()) {
                continue;
            }
            match text {
                None => out.push(issue),
                Some(t) => {
                    let t = t.to_lowercase();
                    if issue.title.to_lowercase().contains(&t)
                        || issue.description.as_deref().unwrap_or("").to_lowercase().contains(&t)
                    {
                        out.push(issue);
                    }
                }
            }
        }
        out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        out.truncate(limit.clamp(1, MAX_PER_PAGE));
        for i in &mut out {
            i.project_key = board.clone();
            i.project_name = board_name.clone();
        }
        Ok(out)
    }

    /// `GET /cards/{id}` + the board's open lists — status name and
    /// transitions ride the detail read (the 6j deviation-9 precedent:
    /// the UI dropdown needs no second request).
    async fn get_issue(&self, key: &str) -> Result<TrackerIssue, IntegrationsError> {
        Self::validate_id(key)?;
        let key = key.trim();
        let raw = self
            .call(reqwest::Method::GET, &format!("/cards/{}", qv(key)), &[], None, &format!("card {key}"))
            .await?;
        let card: TrelloCard = serde_json::from_value(raw)
            .map_err(|e| IntegrationsError::BadResponse(format!("card {key}: {e}")))?;
        let board = card.id_board.clone().unwrap_or_default();
        let lists = if board.is_empty() { Vec::new() } else { self.board_lists(&board).await? };
        let list_names = Self::names_map(&lists);
        let current_list = card.id_list.clone();
        let mut issue = self
            .normalize_card(card, &list_names)
            .ok_or_else(|| IntegrationsError::BadResponse(format!("card {key}: unexpected shape")))?;
        issue.project_key = board.clone();
        if !board.is_empty() {
            let board_raw = self
                .call(reqwest::Method::GET, &format!("/boards/{}", qv(&board)), &[], None, "board")
                .await?;
            issue.project_name =
                board_raw.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        }
        // Transitions ride the detail read: open
        // lists minus the card's current one.
        issue.transitions = Self::transitions_for(&lists, current_list.as_deref());
        Ok(issue)
    }

    /// The board's open lists, excluding the card's current list.
    async fn list_transitions(&self, key: &str) -> Result<Vec<StatusTransition>, IntegrationsError> {
        Self::validate_id(key)?;
        let key = key.trim();
        let raw = self
            .call(reqwest::Method::GET, &format!("/cards/{}", qv(key)), &[], None, &format!("card {key}"))
            .await?;
        let card: TrelloCard = serde_json::from_value(raw)
            .map_err(|e| IntegrationsError::BadResponse(format!("card {key}: {e}")))?;
        let board = card
            .id_board
            .clone()
            .ok_or_else(|| IntegrationsError::BadResponse(format!("card {key}: no board")))?;
        let lists = self.board_lists(&board).await?;
        Ok(Self::transitions_for(&lists, card.id_list.as_deref()))
    }

    /// `PUT /cards/{key}?idList={transition_id}` — the response is the
    /// updated card; its `idList` must match (fire-and-confirm, the
    /// Azure/Jira merge precedent).
    async fn transition_issue(&self, key: &str, transition_id: &str) -> Result<(), IntegrationsError> {
        Self::validate_id(key)?;
        let key = key.trim();
        let id = transition_id.trim();
        if id.is_empty() {
            return Err(IntegrationsError::Config("transition id is empty".into()));
        }
        let q = vec![("idList".to_string(), id.to_string())];
        let raw = self
            .call(reqwest::Method::PUT, &format!("/cards/{}", qv(key)), &q, None, &format!("move {key}"))
            .await?;
        let got = raw.get("idList").and_then(Value::as_str).unwrap_or_default();
        if got != id {
            return Err(IntegrationsError::BadResponse(format!(
                "card {key}: expected list {id}, server reports {got}"
            )));
        }
        Ok(())
    }

    /// `POST /cards/{key}/actions/comments?text={body}` — empty bodies
    /// are rejected before the request.
    async fn add_comment(&self, key: &str, body: &str) -> Result<Comment, IntegrationsError> {
        Self::validate_id(key)?;
        let key = key.trim();
        if body.trim().is_empty() {
            return Err(IntegrationsError::Config("comment body is empty".into()));
        }
        let q = vec![("text".to_string(), body.to_string())];
        let raw = self
            .call(reqwest::Method::POST, &format!("/cards/{}/actions/comments", qv(key)), &q, None, "comment")
            .await?;
        Ok(self.action_to_comment(&raw))
    }

    /// `GET /cards/{key}/actions?filter=commentCard` — one page,
    /// reversed to oldest-first (the trait contract; Trello's default
    /// order is newest-first — deviation 7 area).
    async fn list_comments(&self, key: &str) -> Result<Vec<Comment>, IntegrationsError> {
        Self::validate_id(key)?;
        let key = key.trim();
        let q = vec![
            ("filter".to_string(), "commentCard".to_string()),
            ("limit".to_string(), COMMENTS_PER_PAGE.to_string()),
        ];
        let raw = self
            .call(
                reqwest::Method::GET,
                &format!("/cards/{}/actions", qv(key)),
                &q,
                None,
                &format!("comments of {key}"),
            )
            .await?;
        let actions = raw.as_array().cloned().unwrap_or_default();
        let mut comments: Vec<Comment> = actions.iter().map(|a| self.action_to_comment(a)).collect();
        comments.reverse();
        Ok(comments)
    }
}

/// Status → `IntegrationsError` (normalization layer —
/// same mapping as every other adapter; token never in the text).
fn map_error(status: u16, body: &str, what: &str) -> IntegrationsError {
    match status {
        401 | 403 => IntegrationsError::Auth { status },
        429 => IntegrationsError::RateLimited { reset: None },
        404 => IntegrationsError::NotFound { what: what.to_string() },
        _ => IntegrationsError::Http { status, body: snippet(body) },
    }
}

// ---- Trello wire shapes (subset of REST API v1) ----

/// A card as the board-cards / card endpoints return it. Optional
/// fields are the ones a `fields=` projection can omit.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TrelloCard {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    desc: Option<String>,
    #[serde(default)]
    id_list: Option<String>,
    #[serde(default)]
    id_board: Option<String>,
    #[serde(default)]
    short_link: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    short_url: Option<String>,
    #[serde(default)]
    closed: bool,
    #[serde(default)]
    date_last_activity: Option<String>,
    #[serde(default)]
    labels: Vec<TrelloLabel>,
    #[serde(default)]
    members: Vec<TrelloMember>,
}

/// Labels arrive as objects (`{name, color}`) on card reads; the
/// swagger example also shows bare id strings in places — the untagged
/// enum accepts both (bare ids carry nothing displayable and are
/// dropped by `normalize_card`).
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum TrelloLabel {
    Obj {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        color: Option<String>,
    },
    // Bare ids carry nothing displayable; the field is matched but
    // never read (dropped by `normalize_card`).
    #[allow(dead_code)]
    Id(String),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TrelloMember {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    full_name: Option<String>,
    #[serde(default)]
    avatar_url: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(pairs: &[(&str, &str)]) -> std::collections::HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn key_and_token_required() {
        assert!(TrelloAdapter::new("", "tok").is_err());
        assert!(TrelloAdapter::new("key", "  ").is_err());
        let a = TrelloAdapter::new("key", "SECRET99").unwrap();
        assert_eq!(a.api_base, "https://api.trello.com/1");
        // Debug redacts the token but shows the (public) key.
        let d = format!("{a:?}");
        assert!(!d.contains("SECRET99"), "{d}");
        assert!(d.contains("[redacted]"), "{d}");
        assert!(d.contains("key"), "{d}");
    }

    #[test]
    fn card_id_guard() {
        assert!(TrelloAdapter::validate_id("5abbe4b7ddc1b351ef961414").is_ok());
        assert!(TrelloAdapter::validate_id(" abc ").is_ok());
        assert!(TrelloAdapter::validate_id("a/b").is_err());
        assert!(TrelloAdapter::validate_id("a?x=1").is_err());
        assert!(TrelloAdapter::validate_id("a b").is_err());
        assert!(TrelloAdapter::validate_id("").is_err());
    }

    #[test]
    fn url_carries_key_and_token_first() {
        let a = TrelloAdapter::with_base_url("http://127.0.0.1:9", "my key", "my tok").unwrap();
        let url = a.build_url("/members/me", &[]);
        assert!(url.starts_with("http://127.0.0.1:9/members/me?key=my%20key&token=my%20tok"), "{url}");
        let url = a.build_url("/cards/x", &[("filter".into(), "commentCard".into())]);
        assert!(url.contains("key=my%20key&token=my%20tok&filter=commentCard"), "{url}");
    }

    #[test]
    fn qv_encodes() {
        assert_eq!(qv("5abbe4b7ddc1b351ef961414"), "5abbe4b7ddc1b351ef961414");
        assert_eq!(qv("a b&c=d"), "a%20b%26c%3Dd");
    }

    #[test]
    fn normalize_card_maps_wire_shape() {
        let a = TrelloAdapter::with_base_url("http://127.0.0.1:1", "k", "t").unwrap();
        let ln = names(&[("l1", "Doing"), ("l2", "Done")]);
        let raw: TrelloCard = serde_json::from_str(
            r#"{
                "id": "card1",
                "name": "Ship 6k",
                "desc": "the work",
                "idList": "l1",
                "idBoard": "b1",
                "shortLink": "abc123",
                "url": "https://trello.com/c/abc123/1-ship-6k",
                "closed": false,
                "dateLastActivity": "2026-12-20T10:00:00.000Z",
                "labels": [{"name": "phase6", "color": "green"}, "bare-id-string"],
                "members": [{"id": "m1", "username": "mia", "fullName": "Mia"}]
            }"#,
        )
        .unwrap();
        let issue = a.normalize_card(raw, &ln).unwrap();
        assert_eq!(issue.key, "card1");
        assert_eq!(issue.title, "Ship 6k");
        assert_eq!(issue.state, IssueState::Open);
        assert_eq!(issue.status, "Doing");
        assert_eq!(issue.status_category, "open");
        assert_eq!(issue.issue_type, "");
        assert_eq!(issue.author.login, "unknown");
        assert_eq!(issue.assignee.as_ref().unwrap().login, "mia");
        assert_eq!(issue.updated_at, "2026-12-20T10:00:00.000Z");
        assert_eq!(issue.url, "https://trello.com/c/abc123/1-ship-6k");
        assert_eq!(issue.labels.len(), 1);
        assert_eq!(issue.labels[0].name, "phase6");
        assert_eq!(issue.labels[0].color, "green");
        assert_eq!(issue.description.as_deref(), Some("the work"));
        assert!(issue.transitions.is_empty());

        // Closed card → Closed + done category; url falls back to
        // shortLink; missing name drops the card.
        let raw: TrelloCard = serde_json::from_str(
            r#"{"id":"card2","name":"Old","idList":"l2","closed":true,"shortLink":"xyz"}"#,
        )
        .unwrap();
        let issue = a.normalize_card(raw, &ln).unwrap();
        assert_eq!(issue.state, IssueState::Closed);
        assert_eq!(issue.status_category, "done");
        assert_eq!(issue.status, "Done");
        assert_eq!(issue.url, "https://trello.com/c/xyz");
        let raw: TrelloCard = serde_json::from_str(r#"{"id":"card3"}"#).unwrap();
        assert!(a.normalize_card(raw, &ln).is_none());
    }

    #[test]
    fn action_to_comment_degrades_hex_id() {
        let a = TrelloAdapter::with_base_url("http://127.0.0.1:1", "k", "t").unwrap();
        let v: Value = serde_json::from_str(
            r#"{
                "id": "5abbe4b7ddc1b351ef961414",
                "date": "2026-12-21T09:00:00.000Z",
                "data": {"text": "looks good"},
                "memberCreator": {"id": "m1", "username": "mia", "fullName": "Mia", "avatarUrl": "https://x/32"}
            }"#,
        )
        .unwrap();
        let c = a.action_to_comment(&v);
        assert_eq!(c.id, 0); // hex ids don't parse as u64 (deviation 7)
        assert_eq!(c.author.login, "mia");
        assert_eq!(c.author.avatar_url.as_deref(), Some("https://x/32"));
        assert_eq!(c.body, "looks good");
        assert_eq!(c.created_at, "2026-12-21T09:00:00.000Z");
    }

    #[test]
    fn labels_lenient_parser() {
        let obj: TrelloLabel = serde_json::from_str(r#"{"name":"x","color":"red"}"#).unwrap();
        assert!(matches!(obj, TrelloLabel::Obj { .. }));
        let id: TrelloLabel = serde_json::from_str(r#""5abbe4""#).unwrap();
        assert!(matches!(id, TrelloLabel::Id(_)));
        let bare: TrelloLabel = serde_json::from_str(r#"{}"#).unwrap();
        assert!(matches!(bare, TrelloLabel::Obj { name: None, .. }));
    }
}
