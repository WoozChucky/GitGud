//! Accounts at GitHub, GitLab, Bitbucket, Azure DevOps and Codeberg.

use gud_git::ops;
use gud_integrations::{GitHubAdapter, HostingAdapter};
use serde::Serialize;

use crate::addresses::addresses;
use crate::Core;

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
/// Shared by `hosting_adapter_for`, `hosting_connect_adapter` and the
/// Focus fan-out so all three build identical clients.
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

impl Core {
    /// origin remote → resolved hosting target (cloud provider, or a
    /// configured self-hosted server with its derived API base);
    /// None when the origin matches neither.
    async fn hosting_origin_repo(
        &self,
        path: &str,
    ) -> Result<Option<gud_integrations::ResolvedHosting>, String> {
        let remotes = ops::branch::remotes(self.executor(), std::path::Path::new(path))
            .await
            .map_err(|e| e.to_string())?;
        let origin = remotes.iter().find(|r| r.name == "origin").map(|r| r.url.as_str()).unwrap_or("");
        let s = self.settings().lock().map_err(|e| e.to_string())?;
        Ok(gud_integrations::resolve_hosting(
            origin,
            s.hosting.github_base_url.as_deref(),
            s.hosting.gitlab_base_url.as_deref(),
        ))
    }

    /// Origin + stored token → live adapter for the resolved provider.
    /// Fresh per call (same pattern as the AI client); the reqwest pool lives
    /// inside each Client. `Box<dyn HostingAdapter>` keeps the repo commands
    /// provider-agnostic. Self-hosted matches use the derived API base.
    pub(crate) async fn hosting_adapter_for(
        &self,
        path: &str,
    ) -> Result<(Box<dyn HostingAdapter>, gud_integrations::RepoRef), String> {
        let resolved = self.hosting_origin_repo(path)
        .await?
        .ok_or_else(|| "This repo's origin is not on GitHub, GitLab, Bitbucket, Azure DevOps, Codeberg, or a configured self-hosted server — pull requests need one (Settings → Integrations).".to_string())?;
        let p = resolved.provider;
        let token = self.vault()?.token(provider_key(p)).ok_or_else(|| {
            format!(
                "{} is not connected — open Settings → Integrations and paste a personal access token.",
                provider_name(p)
            )
        })?;
        let adapter = build_hosting_adapter(p, resolved.api_base, token)?;
        Ok((adapter, resolved.repo))
    }

    pub async fn integrations_status(&self, path: String) -> Result<IntegrationsStatus, String> {
        let found = self.hosting_origin_repo(&path).await?;
        let provider = found.as_ref().map(|r| provider_key(r.provider).to_string());
        let has_token = found
            .as_ref()
            .map(|r| self.vault().is_ok_and(|vault| vault.token(provider_key(r.provider)).is_some()))
            .unwrap_or(false);
        // The matched root is the stored one (one per provider), read back
        // for display when the origin resolved to a self-hosted server.
        let server = match found.as_ref().filter(|r| r.api_base.is_some()).map(|r| r.provider) {
            Some(gud_integrations::Provider::GitHub) => {
                let s = self.settings().lock().map_err(|e| e.to_string())?;
                s.hosting.github_base_url.clone()
            }
            Some(gud_integrations::Provider::GitLab) => {
                let s = self.settings().lock().map_err(|e| e.to_string())?;
                s.hosting.gitlab_base_url.clone()
            }
            // Bitbucket is cloud-only: `resolve_hosting` never
            // sets an API base for it, so this arm is defensive-only.
            Some(gud_integrations::Provider::Bitbucket) => None,
            // Azure DevOps is cloud-only: defensive-only.
            Some(gud_integrations::Provider::AzureDevOps) => None,
            Some(gud_integrations::Provider::Codeberg) => None,
            None => None,
        };
        let repo = found.map(|r| r.repo);
        Ok(IntegrationsStatus { provider, repo, has_token, server })
    }

    /// PAT-validation adapter: uses the configured self-hosted
    /// server root when set (API base derived via `api_base`), the cloud
    /// default otherwise. Shared by both connect commands so validation
    /// always hits the same API the repo commands will.
    fn hosting_connect_adapter(
        &self,
        p: gud_integrations::Provider,
        token: &str,
    ) -> Result<Box<dyn HostingAdapter>, String> {
        let root = {
            let s = self.settings().lock().map_err(|e| e.to_string())?;
            match p {
                gud_integrations::Provider::GitHub => s.hosting.github_base_url.clone(),
                gud_integrations::Provider::GitLab => s.hosting.gitlab_base_url.clone(),
                // Cloud-only provider — no server-root setting exists, so
                // validation always hits bitbucket.org.
                gud_integrations::Provider::Bitbucket => None,
                // Cloud-only provider — validation
                // always hits dev.azure.com.
                gud_integrations::Provider::AzureDevOps => None,
                gud_integrations::Provider::Codeberg => None,
            }
        };
        let api_base = match root.as_deref() {
            Some(root) => Some(gud_integrations::api_base(p, root).map_err(|e| e.to_string())?),
            None => None,
        };
        build_hosting_adapter(p, api_base, token.to_string())
    }

    /// Validate a PAT against the real API BEFORE storing it (whoami), so
    /// the UI never keeps a dead token. Returns the account login. With a
    /// self-hosted server configured, validation hits that server.
    pub async fn github_connect(&self, token: String) -> Result<String, String> {
        let token = token.trim().to_string();
        let adapter = self.hosting_connect_adapter(gud_integrations::Provider::GitHub, &token)?;
        let vault = self.vault()?;
        let core = self.clone();
        self.to_the_end(async move {
            let user = adapter.whoami().await.map_err(|e| e.to_string())?;
            core.store_token(&vault, "github", &token)?;
            Ok(user.login)
        })
        .await
    }

    pub fn github_disconnect(&self) -> Result<(), String> {
        self.vault()?.delete_token("github").map_err(|e| e.to_string())
    }

    /// Local-only: whether a GitHub token is stored (Settings → Integrations
    /// status line; no repo path needed, no network).
    pub fn github_token_status(&self) -> bool {
        self.vault().is_ok_and(|vault| vault.token("github").is_some())
    }

    /// GitLab mirror of `github_connect`: same validate-then-store
    /// contract, `whoami()` is GitLab's `GET /user`; self-hosted servers validate
    /// against the configured root.
    pub async fn gitlab_connect(&self, token: String) -> Result<String, String> {
        let token = token.trim().to_string();
        let adapter = self.hosting_connect_adapter(gud_integrations::Provider::GitLab, &token)?;
        let vault = self.vault()?;
        let core = self.clone();
        self.to_the_end(async move {
            let user = adapter.whoami().await.map_err(|e| e.to_string())?;
            core.store_token(&vault, "gitlab", &token)?;
            Ok(user.login)
        })
        .await
    }

    pub fn gitlab_disconnect(&self) -> Result<(), String> {
        self.vault()?.delete_token("gitlab").map_err(|e| e.to_string())
    }

    /// Local-only: whether a GitLab token is stored.
    pub fn gitlab_token_status(&self) -> bool {
        self.vault().is_ok_and(|vault| vault.token("gitlab").is_some())
    }

    /// Bitbucket mirror of `github_connect`: same
    /// validate-then-store contract; the token is an API token.
    pub async fn bitbucket_connect(&self, token: String) -> Result<String, String> {
        let token = token.trim().to_string();
        let adapter = self.hosting_connect_adapter(gud_integrations::Provider::Bitbucket, &token)?;
        let vault = self.vault()?;
        let core = self.clone();
        self.to_the_end(async move {
            let user = adapter.whoami().await.map_err(|e| e.to_string())?;
            core.store_token(&vault, "bitbucket", &token)?;
            Ok(user.login)
        })
        .await
    }

    pub fn bitbucket_disconnect(&self) -> Result<(), String> {
        self.vault()?.delete_token("bitbucket").map_err(|e| e.to_string())
    }

    /// Local-only: whether a Bitbucket token is stored.
    pub fn bitbucket_token_status(&self) -> bool {
        self.vault().is_ok_and(|vault| vault.token("bitbucket").is_some())
    }

    /// Azure DevOps mirror of `github_connect`: same
    /// validate-then-store contract; the token is a personal access token
    /// (HTTP Basic with the EMPTY username, inside the adapter), checked in the
    /// organization it was made for.
    pub async fn azure_connect(&self, organization: String, token: String) -> Result<String, String> {
        let token = token.trim().to_string();
        let adapter = gud_integrations::AzureDevOpsAdapter::with_base_url(addresses().azure, &token)
            .and_then(|adapter| adapter.for_organization(&organization))
            .map_err(|e| e.to_string())?;
        let vault = self.vault()?;
        let core = self.clone();
        self.to_the_end(async move {
            let user = adapter.whoami().await.map_err(|e| e.to_string())?;
            core.store_token(&vault, "azure-devops", &token)?;
            core.remember_azure_organization(&vault, &adapter)?;
            Ok(user.login)
        })
        .await
    }

    fn remember_azure_organization(
        &self,
        vault: &gud_store::Vault,
        adapter: &gud_integrations::AzureDevOpsAdapter,
    ) -> Result<(), String> {
        let organization = adapter.organization().map(String::from);
        self.update_settings(vault.profile(), |s| s.hosting.azure_organization = organization)
    }

    /// The organization the stored token belongs to. Unknown when it was
    /// connected before GitGud 0.1.3.
    pub fn azure_organization(&self) -> Result<Option<String>, String> {
        Ok(self.settings().lock().map_err(|e| e.to_string())?.hosting.azure_organization.clone())
    }

    /// Names the organization of a token that is stored already.
    pub async fn azure_set_organization(&self, organization: String) -> Result<(), String> {
        let vault = self.vault()?;
        let token = vault.token("azure-devops").ok_or("Azure DevOps is not connected")?;
        let adapter = gud_integrations::AzureDevOpsAdapter::with_base_url(addresses().azure, &token)
            .and_then(|adapter| adapter.for_organization(&organization))
            .map_err(|e| e.to_string())?;
        let core = self.clone();
        self.to_the_end(async move {
            adapter.whoami().await.map_err(|e| e.to_string())?;
            core.remember_azure_organization(&vault, &adapter)
        })
        .await
    }

    pub fn azure_disconnect(&self) -> Result<(), String> {
        self.vault()?.delete_token("azure-devops").map_err(|e| e.to_string())
    }

    /// Local-only: whether an Azure DevOps PAT is stored.
    pub fn azure_token_status(&self) -> bool {
        self.vault().is_ok_and(|vault| vault.token("azure-devops").is_some())
    }

    /// Codeberg mirror of `github_connect`; the token is an access token from
    /// the account's application settings.
    pub async fn codeberg_connect(&self, token: String) -> Result<String, String> {
        let token = token.trim().to_string();
        let adapter = self.hosting_connect_adapter(gud_integrations::Provider::Codeberg, &token)?;
        let vault = self.vault()?;
        let core = self.clone();
        self.to_the_end(async move {
            let user = adapter.whoami().await.map_err(|e| e.to_string())?;
            core.store_token(&vault, "codeberg", &token)?;
            Ok(user.login)
        })
        .await
    }

    pub fn codeberg_disconnect(&self) -> Result<(), String> {
        self.vault()?.delete_token("codeberg").map_err(|e| e.to_string())
    }

    /// Local-only: whether a Codeberg token is stored.
    pub fn codeberg_token_status(&self) -> bool {
        self.vault().is_ok_and(|vault| vault.token("codeberg").is_some())
    }

    /// Repositories of a connected account, to pick one to clone. Self-hosted
    /// servers are used when configured.
    pub async fn list_account_repos(
        &self,
        provider: String,
    ) -> Result<Vec<gud_integrations::AccountRepo>, String> {
        let p = match provider.as_str() {
            "github" => gud_integrations::Provider::GitHub,
            "gitlab" => gud_integrations::Provider::GitLab,
            "bitbucket" => gud_integrations::Provider::Bitbucket,
            "azure" => gud_integrations::Provider::AzureDevOps,
            "codeberg" => gud_integrations::Provider::Codeberg,
            other => return Err(format!("unknown provider: {other}")),
        };
        let token = self
            .vault()?
            .token(provider_key(p))
            .ok_or_else(|| format!("{} is not connected", provider_name(p)))?;
        let adapter: Box<dyn HostingAdapter> = if p == gud_integrations::Provider::AzureDevOps {
            let organization = self.azure_organization()?.unwrap_or_default();
            let adapter = gud_integrations::AzureDevOpsAdapter::with_base_url(addresses().azure, &token)
                .and_then(|adapter| adapter.for_organization(&organization));
            Box::new(adapter.map_err(|e| e.to_string())?)
        } else {
            self.hosting_connect_adapter(p, &token)?
        };
        adapter.list_account_repos(300).await.map_err(|e| format!("{}: {e}", provider_name(p)))
    }
}
