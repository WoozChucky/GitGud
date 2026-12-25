//! The accounts of a profile: with hosts of repositories and with trackers.
//! Every use of a token that a page or a dialog asks for goes through here.

use std::future::Future;
use std::pin::pin;

use futures::channel::oneshot::Receiver;
use futures::future::{select, Either};
use gpui::{App, SharedString};
use gud_app::{Core, CoreTask, ProfileId};
use gud_integrations::AccountRepo;

use crate::app::{tell, AppModel};
use crate::bridge::Ticket;
use crate::overlay::{FormField, FormValues};
use crate::texts::{texts, Translate as _};
use crate::ui::{visible, IconName};

/// The profile a page or a dialog was opened for. What it asks the core for is
/// done with the accounts of that one, or not at all.
#[derive(Clone)]
pub struct Owner {
    profile: ProfileId,
    ticket: Ticket,
}

impl Owner {
    pub fn now(cx: &App) -> Self {
        let model = AppModel::get(cx).read(cx);
        Self { profile: model.profile_id(), ticket: model.ticket() }
    }

    /// Whether that profile still is the one that is shown.
    pub fn is_shown(&self) -> bool {
        self.ticket.holds()
    }

    pub fn run<T, F>(&self, work: impl FnOnce(Core, ProfileId) -> F, cx: &App) -> CoreTask<T>
    where
        F: Future<Output = Result<T, String>> + Send + 'static,
        T: Send + 'static,
    {
        let profile = self.profile.clone();
        AppModel::get(cx).read(cx).bridge().core().run(|core| work(core, profile))
    }

    pub fn run_ordered<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Core, ProfileId) -> Result<T, String> + Send + 'static,
        cx: &App,
    ) -> CoreTask<T> {
        let profile = self.profile.clone();
        AppModel::get(cx).read(cx).bridge().core().run_ordered(|core| work(core, profile))
    }

    /// What was shown with the accounts there were before does not count any
    /// more. Nothing happens to another profile.
    pub fn connected(&self, service: Service, login: &str, cx: &mut App) {
        if self.is_shown() {
            let login = visible(login);
            let said = texts(cx)
                .with("settings.integrations.connectedTo", &[("name", &service.name()), ("login", &login)]);
            tell(said, cx);
            self.changed(cx);
        }
    }

    pub fn changed(&self, cx: &mut App) {
        if self.is_shown() {
            AppModel::get(cx).update(cx, |model, cx| model.accounts_changed(cx));
        }
    }
}

/// An error without what was typed as a secret, in case a server repeats it.
pub fn without(secret: &str, error: String) -> String {
    match secret.trim() {
        "" => error,
        secret => error.replace(secret, "…"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    GitHub,
    GitLab,
    Bitbucket,
    Azure,
    Codeberg,
    Jira,
    Trello,
}

/// What its form says.
pub struct Words {
    pub hint: &'static str,
    pub token: &'static str,
    pub create: &'static str,
}

impl Service {
    pub const HOSTS: [Self; 5] = [Self::GitHub, Self::GitLab, Self::Bitbucket, Self::Azure, Self::Codeberg];
    pub const TRACKERS: [Self; 2] = [Self::Jira, Self::Trello];

    /// As the core and the web interface call it.
    pub fn id(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::GitLab => "gitlab",
            Self::Bitbucket => "bitbucket",
            Self::Azure => "azure",
            Self::Codeberg => "codeberg",
            Self::Jira => "jira",
            Self::Trello => "trello",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::GitLab => "GitLab",
            Self::Bitbucket => "Bitbucket",
            Self::Azure => "Azure DevOps",
            Self::Codeberg => "Codeberg",
            Self::Jira => "Jira",
            Self::Trello => "Trello",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::Jira => IconName::Jira,
            Self::Trello => IconName::Trello,
            _ => IconName::Cloud,
        }
    }

    pub fn is_host(self) -> bool {
        Self::HOSTS.contains(&self)
    }

    pub fn words(self) -> Words {
        match self {
            Self::GitHub => Words {
                hint: "settings.integrations.githubHint",
                token: "settings.integrations.githubToken",
                create: "settings.integrations.githubCreateToken",
            },
            Self::GitLab => Words {
                hint: "settings.integrations.gitlabHint",
                token: "settings.integrations.gitlabToken",
                create: "settings.integrations.gitlabCreateToken",
            },
            Self::Bitbucket => Words {
                hint: "settings.integrations.bitbucketHint",
                token: "settings.integrations.bitbucketToken",
                create: "settings.integrations.bitbucketCreateToken",
            },
            Self::Azure => Words {
                hint: "settings.integrations.azureHint",
                token: "settings.integrations.azureToken",
                create: "settings.integrations.azureCreateToken",
            },
            Self::Codeberg => Words {
                hint: "settings.integrations.codebergHint",
                token: "settings.integrations.codebergToken",
                create: "settings.integrations.codebergCreateToken",
            },
            Self::Jira => Words {
                hint: "settings.integrations.jiraHint",
                token: "settings.integrations.jiraToken",
                create: "settings.integrations.jiraCreateToken",
            },
            Self::Trello => Words {
                hint: "settings.integrations.trelloHint",
                token: "settings.integrations.trelloToken",
                create: "settings.integrations.trelloCreateToken",
            },
        }
    }

    /// The page where a token is made, which can depend on the form.
    pub fn token_page(self, values: &FormValues) -> String {
        match self {
            Self::GitHub => "https://github.com/settings/tokens".into(),
            Self::GitLab => "https://gitlab.com/-/user_settings/personal_access_tokens".into(),
            Self::Bitbucket | Self::Jira => {
                "https://id.atlassian.com/manage-profile/security/api-tokens".into()
            }
            Self::Azure => gud_ui_core::links::azure_tokens(&values.text("organization")),
            Self::Codeberg => "https://codeberg.org/user/settings/applications".into(),
            Self::Trello => "https://trello.com/app-key".into(),
        }
    }

    /// Where it is registered as an app that signs in with the browser, and how
    /// that is done. The others have no such sign-in, and no servers of one's
    /// own.
    pub fn app(self) -> Option<Registration> {
        match self {
            Self::GitHub => Some(Registration {
                page: "https://github.com/settings/developers",
                hint: "settings.integrations.githubOAuthHint",
            }),
            Self::GitLab => Some(Registration {
                page: "https://gitlab.com/-/user_settings/applications",
                hint: "settings.integrations.gitlabOAuthHint",
            }),
            _ => None,
        }
    }
}

pub struct Registration {
    pub page: &'static str,
    pub hint: &'static str,
}

/// What the active profile has. No tokens.
#[derive(Clone, Default)]
pub struct Accounts {
    connected: Vec<Service>,
    /// Of GitHub and GitLab.
    servers: [Option<String>; 2],
    clients: [Option<String>; 2],
    jira_site: Option<String>,
    jira_email: Option<String>,
    trello_key: Option<String>,
}

fn of_two(of: &[Option<String>; 2], service: Service) -> Option<&str> {
    let [github, gitlab] = of;
    match service {
        Service::GitHub => github.as_deref(),
        Service::GitLab => gitlab.as_deref(),
        _ => None,
    }
}

impl Accounts {
    pub fn is_connected(&self, service: Service) -> bool {
        self.connected.contains(&service)
    }

    /// The server of one's own.
    pub fn server(&self, service: Service) -> Option<&str> {
        of_two(&self.servers, service)
    }

    /// The app that signs in with the browser.
    pub fn client(&self, service: Service) -> Option<&str> {
        of_two(&self.clients, service)
    }

    pub fn jira_site(&self) -> Option<&str> {
        self.jira_site.as_deref()
    }

    /// `organization` is that of Azure DevOps, as far as it is known.
    pub fn fields(&self, service: Service, organization: Option<String>, cx: &App) -> Vec<FormField> {
        let or_empty = |text: &Option<String>| SharedString::from(text.clone().unwrap_or_default());
        let token = FormField::password("token", cx.t(service.words().token)).required();
        match service {
            Service::Jira => vec![
                FormField::text("site", cx.t("settings.integrations.jiraSite"))
                    .value(or_empty(&self.jira_site))
                    .placeholder("https://acme.atlassian.net")
                    .required(),
                FormField::text("email", cx.t("settings.integrations.jiraEmail"))
                    .value(or_empty(&self.jira_email))
                    .hint(cx.t("settings.integrations.jiraEmailHint")),
                token,
            ],
            Service::Trello => vec![
                FormField::text("key", cx.t("settings.integrations.trelloKey"))
                    .value(or_empty(&self.trello_key))
                    .required(),
                token,
            ],
            Service::Azure => vec![
                FormField::text("organization", cx.t("settings.integrations.azureOrganization"))
                    .value(or_empty(&organization))
                    .placeholder("https://dev.azure.com/contoso")
                    .hint(cx.t("settings.integrations.azureOrganizationHint"))
                    .required(),
                token,
            ],
            _ => vec![token],
        }
    }
}

// ---- what the core is asked for ----

fn is_connected(core: &Core, profile: &ProfileId, service: Service) -> bool {
    let profile = profile.clone();
    match service {
        Service::GitHub => core.github_token_status(profile),
        Service::GitLab => core.gitlab_token_status(profile),
        Service::Bitbucket => core.bitbucket_token_status(profile),
        Service::Azure => core.azure_token_status(profile),
        Service::Codeberg => core.codeberg_token_status(profile),
        Service::Jira => core.jira_token_status(profile),
        Service::Trello => core.trello_token_status(profile),
    }
}

pub fn accounts(core: &Core, profile: ProfileId) -> Result<Accounts, String> {
    let all = Service::HOSTS.into_iter().chain(Service::TRACKERS);
    let servers = core.hosting_servers(profile.clone())?;
    let clients = core.oauth_client_ids(profile.clone())?;
    let jira = core.jira_status(profile.clone())?;
    let trello = core.trello_status(profile.clone())?;
    Ok(Accounts {
        connected: all.filter(|service| is_connected(core, &profile, *service)).collect(),
        servers: [servers.github, servers.gitlab],
        clients: [clients.github, clients.gitlab],
        jira_site: jira.site_url,
        jira_email: jira.email,
        trello_key: trello.api_key,
    })
}

/// With what is in the form. The login of the account.
pub async fn connect(
    core: Core,
    profile: ProfileId,
    service: Service,
    values: FormValues,
) -> Result<String, String> {
    let text = |name: &str| values.text(name).trim().to_owned();
    let token = text("token");
    match service {
        Service::GitHub => core.github_connect(profile, token).await,
        Service::GitLab => core.gitlab_connect(profile, token).await,
        Service::Bitbucket => core.bitbucket_connect(profile, token).await,
        Service::Azure => core.azure_connect(profile, text("organization"), token).await,
        Service::Codeberg => core.codeberg_connect(profile, token).await,
        Service::Jira => core.jira_connect(profile, text("site"), text("email"), token).await,
        Service::Trello => core.trello_connect(profile, text("key"), token).await,
    }
}

pub fn disconnect(core: &Core, profile: ProfileId, service: Service) -> Result<(), String> {
    match service {
        Service::GitHub => core.github_disconnect(profile),
        Service::GitLab => core.gitlab_disconnect(profile),
        Service::Bitbucket => core.bitbucket_disconnect(profile),
        Service::Azure => core.azure_disconnect(profile),
        Service::Codeberg => core.codeberg_disconnect(profile),
        Service::Jira => core.jira_disconnect(profile),
        Service::Trello => core.trello_disconnect(profile),
    }
}

/// The token was made for the server there was: the next one must not get it.
pub fn set_server(core: &Core, profile: ProfileId, service: Service, url: &str) -> Result<(), String> {
    // Not for an address that is refused.
    gud_integrations::normalize_server_root(url).map_err(|error| error.to_string())?;
    if is_connected(core, &profile, service) {
        disconnect(core, profile.clone(), service)?;
    }
    core.hosting_set_server(profile, service.id().into(), url.into())
}

pub fn set_client(core: &Core, profile: ProfileId, service: Service, id: &str) -> Result<(), String> {
    core.oauth_set_client_id(profile, service.id().into(), id.into())
}

/// The login of the account, or none when it was cancelled: that is when the
/// other end of `wanted` is gone.
pub async fn sign_in(
    core: Core,
    profile: ProfileId,
    service: Service,
    wanted: Receiver<()>,
) -> Result<Option<String>, String> {
    let login = pin!(core.oauth_login(profile, service.id().into()));
    // The login is asked first, so there is one that can be cancelled.
    match select(login, wanted).await {
        Either::Left((login, _)) => login,
        Either::Right((_, login)) => {
            core.oauth_cancel()?;
            login.await
        }
    }
}

/// The organization used last, or that of the repository at `path`.
pub async fn organization(
    core: Core,
    profile: ProfileId,
    path: Option<String>,
) -> Result<Option<String>, String> {
    let known = core.azure_organization(profile.clone())?.filter(|name| !name.is_empty());
    let (None, Some(path)) = (&known, path) else { return Ok(known) };
    let status = core.integrations_status(profile, path).await?;
    let repo = status.repo.filter(|_| status.provider.as_deref() == Some("azure-devops"));
    Ok(repo.and_then(|repo| repo.owner.split('/').next().map(str::to_owned)))
}

pub async fn set_organization(core: Core, profile: ProfileId, organization: String) -> Result<(), String> {
    core.azure_set_organization(profile, organization).await
}

/// What an account can clone.
pub enum Listing {
    Disconnected,
    /// GitGud 0.1.2 and older did not ask for the organization of a token.
    Unnamed,
    Repos(Vec<AccountRepo>),
}

pub async fn repositories(core: Core, profile: ProfileId, host: Service) -> Result<Listing, String> {
    // Also when another profile is active by now, which is an error.
    let organization = core.azure_organization(profile.clone())?;
    if !is_connected(&core, &profile, host) {
        return Ok(Listing::Disconnected);
    }
    if host == Service::Azure && organization.is_none_or(|name| name.is_empty()) {
        return Ok(Listing::Unnamed);
    }
    core.list_account_repos(profile, host.id().into()).await.map(Listing::Repos)
}

pub fn forget(core: &Core, profile: ProfileId, kind: String, target: String) -> Result<(), String> {
    core.forget_credential(profile, kind, target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_not_in_an_error() {
        assert_eq!(without(" abc ", "abc is wrong: abc".into()), "… is wrong: …");
        assert_eq!(without("", "as it is".into()), "as it is");
    }

    #[test]
    fn a_page_for_tokens_is_known_for_each() {
        for service in Service::HOSTS.into_iter().chain(Service::TRACKERS) {
            assert!(service.token_page(&FormValues::default()).starts_with("https://"));
            assert_eq!(service.is_host(), !Service::TRACKERS.contains(&service));
        }
    }
}
