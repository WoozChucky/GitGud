//! Jira and Trello.

use gud_integrations::{IssueState, IssueTrackerAdapter};
use serde::Serialize;

use crate::addresses::addresses;
use crate::Core;

// ---- Jira issue tracking (Phase 6 part 6j) ----
//
// Jira is the first issue-tracker integration: it is NOT a
// `HostingAdapter` (no git hosting, string issue keys) — it implements
// `IssueTrackerAdapter`. Site URL + account email are non-secret
// config (`Settings.jira`, settings.toml); the API token / PAT is the
// keyring secret (target `"jira"`, kind `int` like the hosting PATs).

/// Jira connection state for the Settings panel. LOCAL ONLY (no
/// network) — safe to call whenever the panel opens.
#[derive(Serialize)]
pub struct JiraStatus {
    pub connected: bool,
    pub site_url: Option<String>,
    pub email: Option<String>,
}

/// Normalize a site URL for storage: trim, strip trailing slashes.
/// Scheme/host validation happens in `JiraAdapter::new` (its error
/// text is the actionable one).
fn normalize_jira_site(site: &str) -> String {
    site.trim().trim_end_matches('/').to_string()
}

/// `"open"` | `"closed"` → [`IssueState`]; anything else (including
/// `None` = "all") → `None` (no status clause in the JQL).
fn jira_state_filter(s: Option<&str>) -> Option<IssueState> {
    match s {
        Some("open") => Some(IssueState::Open),
        Some("closed") => Some(IssueState::Closed),
        _ => None,
    }
}

impl Core {
    /// Build the adapter from stored settings + token. `Err` when Jira is
    /// not connected (missing token or site URL) — every data command
    /// starts here.
    fn jira_adapter(&self) -> Result<gud_integrations::JiraAdapter, String> {
        let (site, email) = {
            let s = self.settings().lock().map_err(|e| e.to_string())?;
            (s.jira.site_url.clone(), s.jira.email.clone())
        };
        let token = self
            .vault()?
            .token("jira")
            .ok_or("Jira is not connected — add your site URL and API token in Settings → Integrations")?;
        let site = site.ok_or("Jira is not connected — no site URL stored")?;
        gud_integrations::JiraAdapter::new(site, email, token).map_err(|e| e.to_string())
    }

    pub fn jira_status(&self) -> JiraStatus {
        let s = self.settings().lock().expect("settings mutex poisoned");
        JiraStatus {
            connected: s.vault().token("jira").is_some(),
            site_url: s.jira.site_url.clone(),
            email: s.jira.email.clone(),
        }
    }

    /// Validate against the real API BEFORE storing (whoami), so the UI
    /// never keeps a dead token — the connect contract every provider
    /// follows. Cloud sites need the account email (Basic-auth username);
    /// Server/DC sites ignore it.
    pub async fn jira_connect(
        &self,
        site_url: String,
        email: String,
        token: String,
    ) -> Result<String, String> {
        let site = normalize_jira_site(&site_url);
        let email = email.trim().to_string();
        let email = if email.is_empty() { None } else { Some(email) };
        let token = token.trim().to_string();
        let adapter = gud_integrations::JiraAdapter::new(site.clone(), email.clone(), token.clone())
            .map_err(|e| e.to_string())?;
        let vault = self.vault()?;
        let core = self.clone();
        self.to_the_end(async move {
            let user = adapter.whoami().await.map_err(|e| e.to_string())?;
            core.store_token(&vault, "jira", &token)?;
            core.update_settings(vault.profile(), |s| {
                s.jira.site_url = Some(site);
                s.jira.email = email;
            })?;
            Ok(user.login)
        })
        .await
    }

    pub fn jira_disconnect(&self) -> Result<(), String> {
        // Best-effort keyring removal: a missing entry is not a failure —
        // disconnect must always clear the stored config (unlike the
        // hosting disconnects, Jira also owns non-secret settings).
        let _ = self.vault()?.delete_token("jira");
        let mut s = self.settings().lock().map_err(|e| e.to_string())?;
        self.change_settings(&mut s, |s| s.jira = Default::default())
    }

    /// Local-only: whether a Jira token is stored.
    pub fn jira_token_status(&self) -> bool {
        self.vault().is_ok_and(|vault| vault.token("jira").is_some())
    }

    /// Issue list for the Jira tab. `state` None/"all" = every state;
    /// `limit` clamps to the provider's page cap inside the adapter.
    pub async fn jira_list(
        &self,
        mine: bool,
        state_filter: Option<String>,
        project: Option<String>,
        text: Option<String>,
        limit: Option<u64>,
    ) -> Result<Vec<gud_integrations::TrackerIssue>, String> {
        let adapter = self.jira_adapter()?;
        let query = gud_integrations::IssueQuery {
            mine,
            state: jira_state_filter(state_filter.as_deref()),
            project: project.map(|p| p.trim().to_string()).filter(|p| !p.is_empty()),
            text: text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()),
        };
        let issues =
            adapter.list_issues(&query, limit.unwrap_or(50) as usize).await.map_err(|e| e.to_string())?;
        Ok(issues)
    }

    /// One issue with transitions expanded (the detail pane reads them off
    /// this value).
    pub async fn jira_issue(&self, key: String) -> Result<gud_integrations::TrackerIssue, String> {
        let adapter = self.jira_adapter()?;
        adapter.get_issue(&key).await.map_err(|e| e.to_string())
    }

    pub async fn jira_transitions(
        &self,
        key: String,
    ) -> Result<Vec<gud_integrations::StatusTransition>, String> {
        let adapter = self.jira_adapter()?;
        adapter.list_transitions(&key).await.map_err(|e| e.to_string())
    }

    /// Move an issue to a transition's target state; Ok(()) = the workflow
    /// accepted it (fire-and-confirm, the Azure merge precedent).
    pub async fn jira_transition(&self, key: String, transition_id: String) -> Result<(), String> {
        let adapter = self.jira_adapter()?;
        self.to_the_end(async move {
            adapter.transition_issue(&key, &transition_id).await.map_err(|e| e.to_string())
        })
        .await
    }

    pub async fn jira_list_comments(&self, key: String) -> Result<Vec<gud_integrations::Comment>, String> {
        let adapter = self.jira_adapter()?;
        adapter.list_comments(&key).await.map_err(|e| e.to_string())
    }

    pub async fn jira_add_comment(
        &self,
        key: String,
        body: String,
    ) -> Result<gud_integrations::Comment, String> {
        let adapter = self.jira_adapter()?;
        self.to_the_end(async move { adapter.add_comment(&key, &body).await.map_err(|e| e.to_string()) })
            .await
    }
}

// ---- Trello issue tracking (Phase 6 part 6k) ----
//
// Second `IssueTrackerAdapter`: boards are the scope, a card's list
// is its status. The API key is public-by-Trello's-own-docs
// (`Settings.trello`, settings.toml — like the OAuth client IDs);
// the user token is the keyring secret (target `"trello"`, kind `int`).

/// Trello connection state for the Settings panel. LOCAL ONLY (no
/// network) — safe to call whenever the panel opens.
#[derive(Serialize)]
pub struct TrelloStatus {
    pub connected: bool,
    pub api_key: Option<String>,
}

impl Core {
    /// Build the adapter from stored settings + token. `Err` when Trello
    /// is not connected (missing token or API key) — every data command
    /// starts here.
    fn trello_adapter(&self) -> Result<gud_integrations::TrelloAdapter, String> {
        let api_key = {
            let s = self.settings().lock().map_err(|e| e.to_string())?;
            s.trello.api_key.clone()
        };
        let token = self
            .vault()?
            .token("trello")
            .ok_or("Trello is not connected — add your API key and token in Settings → Integrations")?;
        let api_key = api_key.ok_or("Trello is not connected — no API key stored")?;
        gud_integrations::TrelloAdapter::with_base_url(addresses().trello, api_key, token)
            .map_err(|e| e.to_string())
    }

    pub fn trello_status(&self) -> TrelloStatus {
        let s = self.settings().lock().expect("settings mutex poisoned");
        TrelloStatus { connected: s.vault().token("trello").is_some(), api_key: s.trello.api_key.clone() }
    }

    /// Validate against the real API BEFORE storing (whoami, `GET
    /// /members/me`), so the UI never keeps a dead token — the connect
    /// contract every provider follows.
    pub async fn trello_connect(&self, api_key: String, token: String) -> Result<String, String> {
        let api_key = api_key.trim().to_string();
        let token = token.trim().to_string();
        let adapter = gud_integrations::TrelloAdapter::with_base_url(
            addresses().trello,
            api_key.clone(),
            token.clone(),
        )
        .map_err(|e| e.to_string())?;
        let vault = self.vault()?;
        let core = self.clone();
        self.to_the_end(async move {
            let user = adapter.whoami().await.map_err(|e| e.to_string())?;
            core.store_token(&vault, "trello", &token)?;
            core.update_settings(vault.profile(), |s| {
                s.trello.api_key = Some(api_key);
            })?;
            Ok(user.login)
        })
        .await
    }

    pub fn trello_disconnect(&self) -> Result<(), String> {
        // Best-effort keyring removal: a missing entry is not a failure —
        // disconnect must always clear the stored config (Trello also
        // owns the non-secret API key).
        let _ = self.vault()?.delete_token("trello");
        let mut s = self.settings().lock().map_err(|e| e.to_string())?;
        self.change_settings(&mut s, |s| s.trello.api_key = None)
    }

    /// Local-only: whether a Trello token is stored.
    pub fn trello_token_status(&self) -> bool {
        self.vault().is_ok_and(|vault| vault.token("trello").is_some())
    }

    /// The member's open boards — the Trello tab's scope picker.
    pub async fn trello_boards(&self) -> Result<Vec<gud_integrations::TrelloBoard>, String> {
        let adapter = self.trello_adapter()?;
        adapter.boards().await.map_err(|e| e.to_string())
    }

    /// Card list for the Trello tab. `board` is the scope (required —
    /// the adapter errors with an actionable hint when missing);
    /// `state_filter` None/"all" = open + closed merged.
    pub async fn trello_list(
        &self,
        board: Option<String>,
        state_filter: Option<String>,
        text: Option<String>,
        limit: Option<u64>,
    ) -> Result<Vec<gud_integrations::TrackerIssue>, String> {
        let adapter = self.trello_adapter()?;
        let query = gud_integrations::IssueQuery {
            mine: false, // cards have members, not assignees
            state: match state_filter.as_deref() {
                Some("open") => Some(IssueState::Open),
                Some("closed") => Some(IssueState::Closed),
                _ => None,
            },
            project: board.map(|b| b.trim().to_string()).filter(|b| !b.is_empty()),
            text: text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()),
        };
        let issues =
            adapter.list_issues(&query, limit.unwrap_or(50) as usize).await.map_err(|e| e.to_string())?;
        Ok(issues)
    }

    /// One card with transitions expanded (the detail pane's move-to
    /// dropdown reads them off this value).
    pub async fn trello_issue(&self, key: String) -> Result<gud_integrations::TrackerIssue, String> {
        let adapter = self.trello_adapter()?;
        adapter.get_issue(&key).await.map_err(|e| e.to_string())
    }

    /// The board's open lists minus the card's current one (a move to
    /// the same list is a no-op).
    pub async fn trello_lists(&self, key: String) -> Result<Vec<gud_integrations::StatusTransition>, String> {
        let adapter = self.trello_adapter()?;
        adapter.list_transitions(&key).await.map_err(|e| e.to_string())
    }

    /// Move a card to another list; Ok(()) = Trello confirmed the move
    /// (fire-and-confirm, the Azure/Jira precedent).
    pub async fn trello_move(&self, key: String, list_id: String) -> Result<(), String> {
        let adapter = self.trello_adapter()?;
        self.to_the_end(
            async move { adapter.transition_issue(&key, &list_id).await.map_err(|e| e.to_string()) },
        )
        .await
    }

    pub async fn trello_list_comments(&self, key: String) -> Result<Vec<gud_integrations::Comment>, String> {
        let adapter = self.trello_adapter()?;
        adapter.list_comments(&key).await.map_err(|e| e.to_string())
    }

    pub async fn trello_add_comment(
        &self,
        key: String,
        body: String,
    ) -> Result<gud_integrations::Comment, String> {
        let adapter = self.trello_adapter()?;
        self.to_the_end(async move { adapter.add_comment(&key, &body).await.map_err(|e| e.to_string()) })
            .await
    }
}
