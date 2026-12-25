//! Jira and Trello.

use gud_integrations::{IssueState, IssueTrackerAdapter};
use gud_store::{Login, Settings};
use serde::{Deserialize, Serialize};

use crate::account::{mark, Account, OTHER_ACCOUNT};
use crate::addresses::addresses;
use crate::{Core, ProfileId};

/// The account of a profile at Jira or Trello. As with
/// [`Host`](crate::hosting::Host), an interface keeps it with what it shows and
/// gives it back with every command about that.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackerAccount {
    profile: ProfileId,
    /// `jira` | `trello`
    tracker: String,
    /// Of Jira. Another one can have the same keys.
    site: Option<String>,
    /// Tells the login, its site included, from the one before and after it.
    login: String,
}

impl TrackerAccount {
    pub fn profile(&self) -> &ProfileId {
        &self.profile
    }

    pub fn tracker(&self) -> &str {
        &self.tracker
    }

    pub fn site(&self) -> Option<&str> {
        self.site.as_deref()
    }
}

const JIRA: Login = Login::Integration("jira");
const TRELLO: Login = Login::Integration("trello");

/// What a login at Jira consists of. None when there is none.
fn jira_login(account: &Account) -> Result<Option<(String, Option<String>, String)>, String> {
    let jira = &account.settings().jira;
    let Some(site) = jira.site_url.clone() else { return Ok(None) };
    Ok(account.secret(JIRA)?.map(|token| (site, jira.email.clone(), token)))
}

/// The same for Trello.
fn trello_login(account: &Account) -> Result<Option<(String, String)>, String> {
    let Some(api_key) = account.settings().trello.api_key.clone() else { return Ok(None) };
    Ok(account.secret(TRELLO)?.map(|token| (api_key, token)))
}

/// `login` as [`TrackerAccount::login`] has it.
fn jira_mark((site, email, token): &(String, Option<String>, String)) -> String {
    mark(&[site, email.as_deref().unwrap_or_default(), token])
}

fn trello_mark((api_key, token): &(String, String)) -> String {
    mark(&[api_key, token])
}

fn tracker_account(account: &Account, tracker: &str, site: Option<String>, login: String) -> TrackerAccount {
    TrackerAccount { profile: account.profile(), tracker: tracker.into(), site, login }
}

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
    /// For the commands about its issues. None when it is not connected.
    pub account: Option<TrackerAccount>,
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
    /// The adapter for `account`, with the site and the token it has now. An
    /// error when that is not the login the user sees.
    fn open_jira(&self, account: &TrackerAccount) -> Result<gud_integrations::JiraAdapter, String> {
        let login = jira_login(&self.account(&account.profile)?)?
            .filter(|login| account.tracker == "jira" && jira_mark(login) == account.login);
        let (site, email, token) = login.ok_or(OTHER_ACCOUNT)?;
        gud_integrations::JiraAdapter::new(site, email, token).map_err(|e| e.to_string())
    }

    pub fn jira_status(&self, profile: ProfileId) -> Result<JiraStatus, String> {
        let account = Account::of(&*self.settings_now(&profile)?);
        let jira = &account.settings().jira;
        Ok(JiraStatus {
            connected: account.has(JIRA),
            account: jira_login(&account)?
                .map(|login| tracker_account(&account, "jira", Some(login.0.clone()), jira_mark(&login))),
            site_url: jira.site_url.clone(),
            email: jira.email.clone(),
        })
    }

    /// Validate against the real API BEFORE storing (whoami), so the UI
    /// never keeps a dead token — the connect contract every provider
    /// follows. Cloud sites need the account email (Basic-auth username);
    /// Server/DC sites ignore it.
    pub async fn jira_connect(
        &self,
        profile: ProfileId,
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
        self.account(&profile)?.check(JIRA)?;
        let core = self.clone();
        self.to_the_end(async move {
            let user = adapter.whoami().await.map_err(|e| e.to_string())?;
            core.settings_in(profile.as_str(), |settings| {
                core.change_login(
                    settings,
                    JIRA,
                    Some(&token),
                    |s| &mut s.jira,
                    |jira| {
                        jira.site_url = Some(site);
                        jira.email = email;
                    },
                )
            })?;
            Ok(user.login)
        })
        .await
    }

    pub fn jira_disconnect(&self, profile: ProfileId) -> Result<(), String> {
        let mut s = self.settings_of(&profile)?;
        self.change_login(&mut s, JIRA, None, |s| &mut s.jira, |jira| *jira = Default::default())
    }

    /// Local-only: whether a Jira token is stored.
    pub fn jira_token_status(&self, profile: ProfileId) -> bool {
        self.has_token(&profile, "jira")
    }

    /// Issue list for the Jira tab. `state` None/"all" = every state;
    /// `limit` clamps to the provider's page cap inside the adapter.
    pub async fn jira_list(
        &self,
        account: TrackerAccount,
        mine: bool,
        state_filter: Option<String>,
        project: Option<String>,
        text: Option<String>,
        limit: Option<u64>,
    ) -> Result<Vec<gud_integrations::TrackerIssue>, String> {
        let adapter = self.open_jira(&account)?;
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
    pub async fn jira_issue(
        &self,
        account: TrackerAccount,
        key: String,
    ) -> Result<gud_integrations::TrackerIssue, String> {
        let adapter = self.open_jira(&account)?;
        adapter.get_issue(&key).await.map_err(|e| e.to_string())
    }

    pub async fn jira_transitions(
        &self,
        account: TrackerAccount,
        key: String,
    ) -> Result<Vec<gud_integrations::StatusTransition>, String> {
        let adapter = self.open_jira(&account)?;
        adapter.list_transitions(&key).await.map_err(|e| e.to_string())
    }

    /// Move an issue to a transition's target state; Ok(()) = the workflow
    /// accepted it (fire-and-confirm, the Azure merge precedent).
    pub async fn jira_transition(
        &self,
        account: TrackerAccount,
        key: String,
        transition_id: String,
    ) -> Result<(), String> {
        let adapter = self.open_jira(&account)?;
        self.to_the_end(async move {
            adapter.transition_issue(&key, &transition_id).await.map_err(|e| e.to_string())
        })
        .await
    }

    pub async fn jira_list_comments(
        &self,
        account: TrackerAccount,
        key: String,
    ) -> Result<gud_integrations::Discussion, String> {
        let adapter = self.open_jira(&account)?;
        adapter.list_comments(&key).await.map_err(|e| e.to_string())
    }

    pub async fn jira_add_comment(
        &self,
        account: TrackerAccount,
        key: String,
        body: String,
    ) -> Result<gud_integrations::Comment, String> {
        let adapter = self.open_jira(&account)?;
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
    /// For the commands about its cards. None when it is not connected.
    pub account: Option<TrackerAccount>,
    pub api_key: Option<String>,
}

impl Core {
    /// The adapter for `account`, with the key and the token it has now. An
    /// error when that is not the login the user sees.
    fn open_trello(&self, account: &TrackerAccount) -> Result<gud_integrations::TrelloAdapter, String> {
        let login = trello_login(&self.account(&account.profile)?)?
            .filter(|login| account.tracker == "trello" && trello_mark(login) == account.login);
        let (api_key, token) = login.ok_or(OTHER_ACCOUNT)?;
        gud_integrations::TrelloAdapter::with_base_url(addresses().trello, api_key, token)
            .map_err(|e| e.to_string())
    }

    pub fn trello_status(&self, profile: ProfileId) -> Result<TrelloStatus, String> {
        let account = Account::of(&*self.settings_now(&profile)?);
        Ok(TrelloStatus {
            connected: account.has(TRELLO),
            account: trello_login(&account)?
                .map(|login| tracker_account(&account, "trello", None, trello_mark(&login))),
            api_key: account.settings().trello.api_key.clone(),
        })
    }

    /// Validate against the real API BEFORE storing (whoami, `GET
    /// /members/me`), so the UI never keeps a dead token — the connect
    /// contract every provider follows.
    pub async fn trello_connect(
        &self,
        profile: ProfileId,
        api_key: String,
        token: String,
    ) -> Result<String, String> {
        let api_key = api_key.trim().to_string();
        let token = token.trim().to_string();
        let adapter = gud_integrations::TrelloAdapter::with_base_url(
            addresses().trello,
            api_key.clone(),
            token.clone(),
        )
        .map_err(|e| e.to_string())?;
        self.account(&profile)?.check(TRELLO)?;
        let core = self.clone();
        self.to_the_end(async move {
            let user = adapter.whoami().await.map_err(|e| e.to_string())?;
            core.settings_in(profile.as_str(), |settings| {
                let part: fn(&mut Settings) -> &mut _ = |s| &mut s.trello.api_key;
                core.change_login(settings, TRELLO, Some(&token), part, |key| *key = Some(api_key))
            })?;
            Ok(user.login)
        })
        .await
    }

    pub fn trello_disconnect(&self, profile: ProfileId) -> Result<(), String> {
        let mut s = self.settings_of(&profile)?;
        let part: fn(&mut Settings) -> &mut _ = |s| &mut s.trello.api_key;
        self.change_login(&mut s, TRELLO, None, part, |key| *key = None)
    }

    /// Local-only: whether a Trello token is stored.
    pub fn trello_token_status(&self, profile: ProfileId) -> bool {
        self.has_token(&profile, "trello")
    }

    /// The member's open boards — the Trello tab's scope picker.
    pub async fn trello_boards(
        &self,
        account: TrackerAccount,
    ) -> Result<Vec<gud_integrations::TrelloBoard>, String> {
        let adapter = self.open_trello(&account)?;
        adapter.boards().await.map_err(|e| e.to_string())
    }

    /// Card list for the Trello tab. `board` is the scope (required —
    /// the adapter errors with an actionable hint when missing);
    /// `state_filter` None/"all" = open + closed merged.
    pub async fn trello_list(
        &self,
        account: TrackerAccount,
        board: Option<String>,
        state_filter: Option<String>,
        text: Option<String>,
        limit: Option<u64>,
    ) -> Result<Vec<gud_integrations::TrackerIssue>, String> {
        let adapter = self.open_trello(&account)?;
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
    pub async fn trello_issue(
        &self,
        account: TrackerAccount,
        key: String,
    ) -> Result<gud_integrations::TrackerIssue, String> {
        let adapter = self.open_trello(&account)?;
        adapter.get_issue(&key).await.map_err(|e| e.to_string())
    }

    /// The board's open lists minus the card's current one (a move to
    /// the same list is a no-op).
    pub async fn trello_lists(
        &self,
        account: TrackerAccount,
        key: String,
    ) -> Result<Vec<gud_integrations::StatusTransition>, String> {
        let adapter = self.open_trello(&account)?;
        adapter.list_transitions(&key).await.map_err(|e| e.to_string())
    }

    /// Move a card to another list; Ok(()) = Trello confirmed the move
    /// (fire-and-confirm, the Azure/Jira precedent).
    pub async fn trello_move(
        &self,
        account: TrackerAccount,
        key: String,
        list_id: String,
    ) -> Result<(), String> {
        let adapter = self.open_trello(&account)?;
        self.to_the_end(
            async move { adapter.transition_issue(&key, &list_id).await.map_err(|e| e.to_string()) },
        )
        .await
    }

    pub async fn trello_list_comments(
        &self,
        account: TrackerAccount,
        key: String,
    ) -> Result<gud_integrations::Discussion, String> {
        let adapter = self.open_trello(&account)?;
        adapter.list_comments(&key).await.map_err(|e| e.to_string())
    }

    pub async fn trello_add_comment(
        &self,
        account: TrackerAccount,
        key: String,
        body: String,
    ) -> Result<gud_integrations::Comment, String> {
        let adapter = self.open_trello(&account)?;
        self.to_the_end(async move { adapter.add_comment(&key, &body).await.map_err(|e| e.to_string()) })
            .await
    }
}
