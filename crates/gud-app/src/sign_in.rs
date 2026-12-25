//! Signing in through the browser, and self-hosted servers.

use std::time::Duration;

use gud_integrations::{is_same_address, oauth, GitHubAdapter, HostingAdapter, Provider};
use gud_store::{Login, Settings};
use serde::Serialize;

use crate::account::OTHER_SERVER;
use crate::addresses::{addresses, Addresses};
use crate::external::open_in_browser;
use crate::hosting::{provider_key, provider_name};
use crate::run::RunningKind;
use crate::{Core, Event, ProfileId};

// ---- OAuth browser sign-in ----
//
// Client IDs are public config → settings.json (`Settings.oauth`);
// access tokens go to the OS credential store like PATs. The flow
// itself lives in `gud_integrations::oauth` — this is glue only:
// client-ID check → approval in the browser → token → whoami validation →
// keyring.

/// OAuth client IDs for the Integrations panel.
#[derive(Serialize)]
pub struct OAuthClientIds {
    pub github: Option<String>,
    pub gitlab: Option<String>,
}

/// Where the browser sign-in finds GitHub.
#[derive(Clone, Debug, PartialEq)]
pub struct GitHubAddresses {
    pub device_code: String,
    pub token: String,
    pub api: String,
}

impl Default for GitHubAddresses {
    fn default() -> Self {
        Self {
            device_code: oauth::GITHUB_DEVICE_CODE.into(),
            token: oauth::GITHUB_TOKEN.into(),
            api: gud_integrations::github::API.into(),
        }
    }
}

/// And where it finds GitLab.
#[derive(Clone, Debug, PartialEq)]
pub struct GitLabAddresses {
    /// The page to sign in at.
    pub authorize: String,
    pub token: String,
    pub api: String,
}

impl Default for GitLabAddresses {
    fn default() -> Self {
        Self {
            authorize: oauth::GITLAB_AUTHORIZE.into(),
            token: oauth::GITLAB_TOKEN.into(),
            api: gud_integrations::gitlab::API.into(),
        }
    }
}

impl Core {
    pub fn oauth_client_ids(&self, profile: ProfileId) -> Result<OAuthClientIds, String> {
        let s = self.settings_now(&profile)?;
        let (github, gitlab) = (s.oauth.github_client_id.clone(), s.oauth.gitlab_client_id.clone());
        Ok(OAuthClientIds { github, gitlab })
    }

    /// Store (or clear, with an empty string) a provider's OAuth client ID.
    pub fn oauth_set_client_id(
        &self,
        profile: ProfileId,
        provider: String,
        id: String,
    ) -> Result<(), String> {
        let id = id.trim().to_string();
        let cleaned = if id.is_empty() { None } else { Some(id) };
        let mut s = self.settings_of(&profile)?;
        match provider.as_str() {
            "github" => self.change_settings(&mut s, |s| s.oauth.github_client_id = cleaned),
            "gitlab" => self.change_settings(&mut s, |s| s.oauth.gitlab_client_id = cleaned),
            other => Err(format!("unknown provider: {other} (expected github or gitlab)")),
        }
    }

    /// Full browser sign-in: returns the account login, or nothing when it was
    /// cancelled. What the user has to do meanwhile arrives as a `gud://sign-in`
    /// event: the page to open and, for GitHub, the code to type there.
    pub async fn oauth_login(&self, profile: ProfileId, provider: String) -> Result<Option<String>, String> {
        // The browser round trip takes minutes; the token belongs to the profile
        // that asked for it.
        let account = self.account(&profile)?;
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        *self.sign_in_stop().lock().map_err(|e| e.to_string())? = Some(stop);
        if [Provider::GitHub, Provider::GitLab]
            .into_iter()
            .any(|p| provider_key(p) == provider && account.server(p).is_some())
        {
            return Err(OTHER_SERVER.into());
        }
        account.check(Login::Integration(&provider))?;
        let oauth = &account.settings().oauth;
        let (p, client_id) = match provider.as_str() {
            "github" => (Provider::GitHub, oauth.github_client_id.clone()),
            "gitlab" => (Provider::GitLab, oauth.gitlab_client_id.clone()),
            other => return Err(format!("unknown provider: {other} (expected github or gitlab)")),
        };
        let client_id = client_id
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| format!("no OAuth client ID configured for {}", provider_name(p)))?;
        let core = self.clone();
        self.to_the_end(async move {
            let _running = core.running().begin(RunningKind::SignIn, None)?;
            tokio::select! {
                result = core.sign_in(&provider, p, client_id, &profile) => result.map(Some),
                _ = stopped => Ok(None),
            }
        })
        .await
    }

    pub fn oauth_cancel(&self) -> Result<(), String> {
        self.sign_in_stop().lock().map_err(|e| e.to_string())?.take();
        Ok(())
    }

    async fn sign_in(
        &self,
        provider: &str,
        p: Provider,
        client_id: String,
        profile: &ProfileId,
    ) -> Result<String, String> {
        let tell = |url: &str, code: Option<&str>| {
            let code = code.map(Into::into);
            self.events().send(Event::SignIn { provider: provider.into(), url: url.into(), code });
        };
        let Addresses { github, gitlab, .. } = addresses();
        let (token, adapter): (_, Box<dyn HostingAdapter>) = if provider == "github" {
            let device = oauth::request_device_code_at(&github.device_code, &client_id)
                .await
                .map_err(|e| e.to_string())?;
            // The page asks for the code, so the user opens it after seeing it.
            tell(&device.verification_uri, Some(&device.user_code));
            let token = oauth::wait_for_device_at(&github.token, &client_id, &device)
                .await
                .map_err(|e| e.to_string())?
                .access_token;
            let adapter = GitHubAdapter::with_base_url(github.api, &token).map_err(|e| e.to_string())?;
            (token, Box::new(adapter))
        } else {
            let pkce = oauth::Pkce::generate();
            let url = oauth::authorize_url_at(&gitlab.authorize, p, &client_id, &pkce)
                .map_err(|e| e.to_string())?;
            tell(&url, None);
            open_in_browser(url)?;
            let code =
                oauth::wait_for_redirect(oauth::OAUTH_CALLBACK_PORT, &pkce.state, Duration::from_secs(600))
                    .await
                    .map_err(|e| e.to_string())?;
            let token = oauth::exchange_token_at(&gitlab.token, &client_id, &code, &pkce.verifier)
                .await
                .map_err(|e| e.to_string())?
                .access_token;
            let adapter = gud_integrations::GitLabAdapter::with_base_url(gitlab.api, &token)
                .map_err(|e| e.to_string())?;
            (token, Box::new(adapter))
        };
        // Validate, then store, like the pasted tokens.
        let account = adapter.whoami().await.map_err(|e| e.to_string())?;
        self.store_hosting_token(profile, p, None, &token)?;
        Ok(account.login)
    }
}

// ---- Self-hosted servers (Phase 5 part 5n) ----
//
// Server root URLs are public config → settings (`Settings.hosting`);
// origins on those hosts resolve to the provider with a derived API
// base (`gud_integrations::resolve_hosting`). Tokens stay in the OS
// credential store. OAuth sign-in targets the cloud providers only
// (custom-server OAuth is out of scope).

/// Configured self-hosted server roots for the Integrations panel.
#[derive(Serialize)]
pub struct HostingServers {
    pub github: Option<String>,
    pub gitlab: Option<String>,
}

impl Core {
    pub fn hosting_servers(&self, profile: ProfileId) -> Result<HostingServers, String> {
        let s = self.settings_now(&profile)?;
        Ok(HostingServers {
            github: s.hosting.github_base_url.clone(),
            gitlab: s.hosting.gitlab_base_url.clone(),
        })
    }

    /// Store (or clear, with an empty string) a provider's self-hosted
    /// server root URL. Normalized via `gud_integrations::normalize_server_root`
    /// (scheme required, trailing `/` stripped). The token was made for the
    /// server before, so it goes; the same address written in another way is no
    /// change. Either both happen or neither.
    pub fn hosting_set_server(
        &self,
        profile: ProfileId,
        provider: String,
        url: String,
    ) -> Result<(), String> {
        let normalized = gud_integrations::normalize_server_root(&url).map_err(|e| e.to_string())?;
        let mut s = self.settings_of(&profile)?;
        let part: fn(&mut Settings) -> &mut Option<String> = match provider.as_str() {
            "github" => |s| &mut s.hosting.github_base_url,
            "gitlab" => |s| &mut s.hosting.gitlab_base_url,
            other => return Err(format!("unknown provider: {other} (expected github or gitlab)")),
        };
        // The user changes the one they see.
        let _turn = self.turn(&mut s, Login::Integration(&provider))?;
        let is_same = match (&*part(&mut s), &normalized) {
            (Some(old), Some(new)) => is_same_address(old, new),
            (old, new) => old == new,
        };
        if is_same {
            return Ok(());
        }
        self.change_login(&mut s, Login::Integration(&provider), None, part, |url| *url = normalized)
    }
}
