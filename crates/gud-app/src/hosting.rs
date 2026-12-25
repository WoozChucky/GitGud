//! Accounts at GitHub, GitLab, Bitbucket, Azure DevOps and Codeberg.

use gud_git::ops;
use gud_integrations::{GitHubAdapter, HostingAdapter, Provider, RepoRef, ResolvedHosting};
use gud_store::{Login, Settings};
use serde::{Deserialize, Serialize};

use crate::account::{mark, Account, OTHER_ACCOUNT, OTHER_SERVER};
use crate::addresses::addresses;
use crate::{Core, ProfileId};

// ---- hosting integrations (Phase 5 parts 5c + 5l + 5n) ----
//
// Thin commands over gud-integrations: origin remote → hosting
// resolution (cloud, or a configured self-hosted server root with its
// derived API base) → PAT from the credential store → adapter call. Error
// strings are `IntegrationsError` Display (already token-free +
// user-actionable) or hand-written "do this next" hints for the empty
// states. Part 5l: GitLab joins GitHub — every repo command dispatches on
// the origin's provider.

/// What the frontend needs to decide the PR tab's state. LOCAL ONLY (no
/// network) so it is safe to call on every tab switch.
#[derive(Serialize)]
pub struct IntegrationsStatus {
    /// `"github"` or `"gitlab"` when the origin resolves to that
    /// provider's repo (cloud or configured self-hosted server), else
    /// None.
    pub provider: Option<String>,
    pub repo: Option<gud_integrations::RepoRef>,
    /// Whether a PAT is stored for the detected provider (whoami is NOT
    /// called here).
    pub has_token: bool,
    /// The repository with the account it is seen with, for every command
    /// about it. None without a token.
    pub host: Option<Host>,
    /// Configured self-hosted server root when the origin resolved to
    /// one; None for cloud repos.
    pub server: Option<String>,
}

/// Keyring target for a provider (`integration_*` API is provider-generic).
pub(crate) fn provider_key(p: gud_integrations::Provider) -> &'static str {
    match p {
        gud_integrations::Provider::GitHub => "github",
        gud_integrations::Provider::GitLab => "gitlab",
        gud_integrations::Provider::Bitbucket => "bitbucket",
        gud_integrations::Provider::AzureDevOps => "azure-devops",
        gud_integrations::Provider::Codeberg => "codeberg",
    }
}

/// Display name for user-facing strings (English, per error-string policy).
pub(crate) fn provider_name(p: gud_integrations::Provider) -> &'static str {
    match p {
        gud_integrations::Provider::GitHub => "GitHub",
        gud_integrations::Provider::GitLab => "GitLab",
        gud_integrations::Provider::Bitbucket => "Bitbucket",
        gud_integrations::Provider::AzureDevOps => "Azure DevOps",
        gud_integrations::Provider::Codeberg => "Codeberg",
    }
}

/// Provider + optional self-hosted API base + token → live adapter.
/// Shared by `Core::at`, `Core::connect` and the
/// Focus fan-out so all of them build identical clients.
pub(crate) fn build_hosting_adapter(
    p: gud_integrations::Provider,
    api_base: Option<String>,
    token: String,
) -> Result<Box<dyn HostingAdapter>, String> {
    let adapter: Box<dyn HostingAdapter> = match p {
        gud_integrations::Provider::GitHub => match api_base {
            Some(base) => Box::new(GitHubAdapter::with_base_url(base, token).map_err(|e| e.to_string())?),
            None => Box::new(GitHubAdapter::new(token).map_err(|e| e.to_string())?),
        },
        gud_integrations::Provider::GitLab => match api_base {
            Some(base) => Box::new(
                gud_integrations::GitLabAdapter::with_base_url(base, token).map_err(|e| e.to_string())?,
            ),
            None => Box::new(gud_integrations::GitLabAdapter::new(token).map_err(|e| e.to_string())?),
        },
        // Bitbucket is cloud-only: `resolve_hosting` never
        // sets an API base for it; the base is ignored defensively.
        gud_integrations::Provider::Bitbucket => Box::new(
            gud_integrations::BitbucketAdapter::with_base_url(addresses().bitbucket, token)
                .map_err(|e| e.to_string())?,
        ),
        // Azure DevOps is cloud-only: same
        // defensive ignore of the API base.
        gud_integrations::Provider::AzureDevOps => Box::new(
            gud_integrations::AzureDevOpsAdapter::with_base_url(addresses().azure, token)
                .map_err(|e| e.to_string())?,
        ),
        gud_integrations::Provider::Codeberg => Box::new(
            gud_integrations::CodebergAdapter::with_base_url(addresses().codeberg, token)
                .map_err(|e| e.to_string())?,
        ),
    };
    Ok(adapter)
}

/// A repository at its host, with the account it is seen with. An interface
/// keeps it with what it shows and gives it back with every command about that,
/// so what the user does goes there and nowhere else. It holds no secret: the
/// token is looked up when it is used, see [`Core::at`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Host {
    profile: ProfileId,
    /// As in [`IntegrationsStatus::provider`].
    provider: String,
    /// Where the API of a self-hosted server is.
    server: Option<String>,
    repo: RepoRef,
    /// Tells the login from the one before and after it.
    login: String,
}

impl Host {
    /// None when the account is not connected. The one at a server of one's own
    /// is none at github.com or gitlab.com, which must not see its token.
    pub(crate) fn of(account: &Account, hosting: &ResolvedHosting) -> Result<Option<Self>, String> {
        if account.api_base(hosting.provider)? != hosting.api_base {
            return Ok(None);
        }
        let token = account.secret(Login::Integration(provider_key(hosting.provider)))?;
        Ok(token.map(|token| Self {
            profile: account.profile(),
            provider: provider_key(hosting.provider).into(),
            server: hosting.api_base.clone(),
            repo: hosting.repo.clone(),
            login: mark(&[&token]),
        }))
    }

    pub fn profile(&self) -> &ProfileId {
        &self.profile
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }

    pub fn server(&self) -> Option<&str> {
        self.server.as_deref()
    }

    pub fn repo(&self) -> &RepoRef {
        &self.repo
    }

    /// Another repository there, seen with the same account.
    pub fn with_repo(&self, repo: RepoRef) -> Self {
        Self { repo, ..self.clone() }
    }

    /// Whether both are the same repository in the same profile, whoever has
    /// logged in there by now. Hosts do not tell capital letters from small ones.
    pub fn is_same_place(&self, other: &Self) -> bool {
        self.profile == other.profile
            && self.provider == other.provider
            && self.server == other.server
            && self.repo.full_name().eq_ignore_ascii_case(&other.repo.full_name())
    }
}

/// The key of a provider in settings, vault and [`Host`] and back.
fn provider_of(key: &str) -> Option<Provider> {
    use Provider::{AzureDevOps, Bitbucket, Codeberg, GitHub, GitLab};
    [GitHub, GitLab, Bitbucket, AzureDevOps, Codeberg].into_iter().find(|one| provider_key(*one) == key)
}

impl Core {
    /// The adapter for what is done at `host`, with the token its account has
    /// now. An error when that is not the account the user sees: when another
    /// profile is active, the account was disconnected or replaced, or its
    /// server is another one.
    pub(crate) fn at(&self, host: &Host) -> Result<Box<dyn HostingAdapter>, String> {
        let account = self.account(&host.profile)?;
        let provider = provider_of(&host.provider).ok_or(OTHER_ACCOUNT)?;
        if account.api_base(provider)? != host.server {
            return Err(OTHER_ACCOUNT.into());
        }
        let token = account.secret(Login::Integration(&host.provider))?;
        let token = token.filter(|token| mark(&[token]) == host.login).ok_or(OTHER_ACCOUNT)?;
        build_hosting_adapter(provider, host.server.clone(), token)
    }

    /// What is known about the host of `origin` without asking it. Its `host` is
    /// what the commands for pull requests and issues need.
    pub async fn integrations_status(
        &self,
        profile: ProfileId,
        path: String,
    ) -> Result<IntegrationsStatus, String> {
        let account = Account::of(&*self.settings_now(&profile)?);
        let remotes = ops::branch::remotes(self.executor(), std::path::Path::new(&path))
            .await
            .map_err(|e| e.to_string())?;
        let origin = remotes.iter().find(|r| r.name == "origin").map(|r| r.url.as_str()).unwrap_or("");
        let found = account.resolve(origin);
        let host = found.as_ref().map(|found| Host::of(&account, found)).transpose()?.flatten();
        // The matched root is the stored one (one per provider), given back
        // for display when the origin resolved to a self-hosted server.
        let own = found.as_ref().filter(|found| found.api_base.is_some());
        Ok(IntegrationsStatus {
            provider: found.as_ref().map(|found| provider_key(found.provider).to_string()),
            has_token: host.is_some(),
            server: own.and_then(|found| account.server(found.provider)).map(String::from),
            repo: found.map(|found| found.repo),
            host,
        })
    }

    /// Validate a PAT against the real API BEFORE storing it (whoami), so
    /// the UI never keeps a dead token. Returns the account login. With a
    /// self-hosted server configured, validation hits that server, the same
    /// one the repo commands will use.
    ///
    /// `server` is the one of one's own that showed when the token was typed. Not
    /// with another one: GitGud can know it a while before the user does.
    async fn connect(
        &self,
        profile: ProfileId,
        provider: Provider,
        server: Option<String>,
        token: String,
    ) -> Result<String, String> {
        let token = token.trim().to_string();
        let account = self.account(&profile)?;
        if account.server(provider) != server.as_deref() {
            return Err(OTHER_ACCOUNT.into());
        }
        account.check(Login::Integration(provider_key(provider)))?;
        let checked_at = account.api_base(provider)?;
        let adapter = build_hosting_adapter(provider, checked_at.clone(), token.clone())?;
        let core = self.clone();
        self.to_the_end(async move {
            let user = adapter.whoami().await.map_err(|e| e.to_string())?;
            core.store_hosting_token(&profile, provider, checked_at, &token)?;
            Ok(user.login)
        })
        .await
    }

    /// Stores a token that was `checked_at` this server. In the meantime the
    /// profile can have got another one, which must not see it, or was deleted.
    pub(crate) fn store_hosting_token(
        &self,
        profile: &ProfileId,
        provider: Provider,
        checked_at: Option<String>,
        token: &str,
    ) -> Result<(), String> {
        self.settings_in(profile.as_str(), |settings| {
            if Account::of(settings).api_base(provider)? != checked_at {
                return Err(OTHER_SERVER.into());
            }
            settings.set_secret(Login::Integration(provider_key(provider)), Some(token)).map_err(|e| {
                match self.refused(settings, e) {
                    error if error == OTHER_ACCOUNT => OTHER_SERVER.into(),
                    error => error,
                }
            })
        })
    }

    /// That there is no token any more is what the user wants.
    pub(crate) fn disconnect(&self, profile: &ProfileId, provider: Provider) -> Result<(), String> {
        let mut settings = self.settings_of(profile)?;
        let done = settings.set_secret(Login::Integration(provider_key(provider)), None);
        done.map_err(|e| self.refused(&mut settings, e))
    }

    /// Local-only: whether a token is stored. No for a profile that is not the
    /// active one.
    pub(crate) fn has_token(&self, profile: &ProfileId, key: &str) -> bool {
        self.settings_of(profile).is_ok_and(|settings| Account::of(&settings).has(Login::Integration(key)))
    }

    /// `server` as [`hosting_servers`](Self::hosting_servers) had it when the token was
    /// typed.
    pub async fn github_connect(
        &self,
        profile: ProfileId,
        server: Option<String>,
        token: String,
    ) -> Result<String, String> {
        self.connect(profile, Provider::GitHub, server, token).await
    }

    pub fn github_disconnect(&self, profile: ProfileId) -> Result<(), String> {
        self.disconnect(&profile, Provider::GitHub)
    }

    pub fn github_token_status(&self, profile: ProfileId) -> bool {
        self.has_token(&profile, "github")
    }

    /// `server` as [`hosting_servers`](Self::hosting_servers) had it when the token was
    /// typed.
    pub async fn gitlab_connect(
        &self,
        profile: ProfileId,
        server: Option<String>,
        token: String,
    ) -> Result<String, String> {
        self.connect(profile, Provider::GitLab, server, token).await
    }

    pub fn gitlab_disconnect(&self, profile: ProfileId) -> Result<(), String> {
        self.disconnect(&profile, Provider::GitLab)
    }

    pub fn gitlab_token_status(&self, profile: ProfileId) -> bool {
        self.has_token(&profile, "gitlab")
    }

    /// The token is an API token.
    pub async fn bitbucket_connect(&self, profile: ProfileId, token: String) -> Result<String, String> {
        self.connect(profile, Provider::Bitbucket, None, token).await
    }

    pub fn bitbucket_disconnect(&self, profile: ProfileId) -> Result<(), String> {
        self.disconnect(&profile, Provider::Bitbucket)
    }

    pub fn bitbucket_token_status(&self, profile: ProfileId) -> bool {
        self.has_token(&profile, "bitbucket")
    }

    /// Azure DevOps mirror of `github_connect`: same
    /// validate-then-store contract; the token is a personal access token
    /// (HTTP Basic with the EMPTY username, inside the adapter), checked in the
    /// organization it was made for.
    pub async fn azure_connect(
        &self,
        profile: ProfileId,
        organization: String,
        token: String,
    ) -> Result<String, String> {
        let token = token.trim().to_string();
        self.account(&profile)?.check(Login::Integration("azure-devops"))?;
        let adapter = azure_adapter(&organization, &token)?;
        let core = self.clone();
        self.to_the_end(async move {
            let user = adapter.whoami().await.map_err(|e| e.to_string())?;
            let organization = adapter.organization().map(String::from);
            core.settings_in(profile.as_str(), |settings| {
                let login = Login::Integration("azure-devops");
                let part: fn(&mut Settings) -> &mut _ = |s| &mut s.hosting.azure_organization;
                core.change_login(settings, login, Some(&token), part, |stored| *stored = organization)
            })?;
            Ok(user.login)
        })
        .await
    }

    /// The organization the stored token belongs to. Unknown when it was
    /// connected before GitGud 0.1.3.
    pub fn azure_organization(&self, profile: ProfileId) -> Result<Option<String>, String> {
        Ok(self.settings_now(&profile)?.hosting.azure_organization.clone())
    }

    /// Names the organization of a token that is stored already.
    pub async fn azure_set_organization(
        &self,
        profile: ProfileId,
        organization: String,
    ) -> Result<(), String> {
        const AZURE: Login = Login::Integration("azure-devops");
        let token = self.account(&profile)?.secret(AZURE)?;
        let token = token.ok_or("Azure DevOps is not connected")?;
        let adapter = azure_adapter(&organization, &token)?;
        let core = self.clone();
        self.to_the_end(async move {
            adapter.whoami().await.map_err(|e| e.to_string())?;
            let organization = adapter.organization().map(String::from);
            core.settings_in(profile.as_str(), |settings| {
                let _turn = core.turn(settings, AZURE)?;
                if Account::of(settings).secret(AZURE)?.as_ref() != Some(&token) {
                    return Err(OTHER_ACCOUNT.into());
                }
                core.change_settings(settings, |s| s.hosting.azure_organization = organization)
            })
        })
        .await
    }

    pub fn azure_disconnect(&self, profile: ProfileId) -> Result<(), String> {
        self.disconnect(&profile, Provider::AzureDevOps)
    }

    pub fn azure_token_status(&self, profile: ProfileId) -> bool {
        self.has_token(&profile, "azure-devops")
    }

    /// The token is an access token from the account's application settings.
    pub async fn codeberg_connect(&self, profile: ProfileId, token: String) -> Result<String, String> {
        self.connect(profile, Provider::Codeberg, None, token).await
    }

    pub fn codeberg_disconnect(&self, profile: ProfileId) -> Result<(), String> {
        self.disconnect(&profile, Provider::Codeberg)
    }

    pub fn codeberg_token_status(&self, profile: ProfileId) -> bool {
        self.has_token(&profile, "codeberg")
    }

    /// Repositories of a connected account, to pick one to clone. Self-hosted
    /// servers are used when configured.
    pub async fn list_account_repos(
        &self,
        profile: ProfileId,
        provider: String,
    ) -> Result<Vec<gud_integrations::AccountRepo>, String> {
        let p = match provider.as_str() {
            "azure" => Provider::AzureDevOps,
            other => provider_of(other).ok_or_else(|| format!("unknown provider: {other}"))?,
        };
        let account = self.account(&profile)?;
        let token = account
            .secret(Login::Integration(provider_key(p)))?
            .ok_or_else(|| format!("{} is not connected", provider_name(p)))?;
        let adapter: Box<dyn HostingAdapter> = if p == Provider::AzureDevOps {
            let organization = account.settings().hosting.azure_organization.as_deref().unwrap_or_default();
            Box::new(azure_adapter(organization, &token)?)
        } else {
            build_hosting_adapter(p, account.api_base(p)?, token)?
        };
        adapter.list_account_repos(300).await.map_err(|e| format!("{}: {e}", provider_name(p)))
    }
}

fn azure_adapter(organization: &str, token: &str) -> Result<gud_integrations::AzureDevOpsAdapter, String> {
    gud_integrations::AzureDevOpsAdapter::with_base_url(addresses().azure, token)
        .and_then(|adapter| adapter.for_organization(organization))
        .map_err(|e| e.to_string())
}
