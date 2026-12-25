//! Whose accounts are used. A profile has servers, tokens and keys of its own,
//! and another one can be chosen at any moment, also while a command waits. So
//! there is no way to those of "the active profile": every command is told for
//! which profile it is, or gets the account itself as the interface shows it,
//! and ends without having done anything when that is no longer the one in use.
//!
//! [`Core::account`] is the only way to tokens and keys, which `clippy.toml`
//! sees to.
//!
//! Other programs, such as `gud`, change the same servers and tokens. So a token
//! is only given out together with the server that is in the settings file, and
//! only when that is the one GitGud knew: [`Account::secret`].

use std::hash::{BuildHasher, RandomState};
use std::sync::{MutexGuard, OnceLock};

use gud_integrations::{Provider, ResolvedHosting};
use gud_store::{Login, Settings, StoreError, Turn};
use serde::{Deserialize, Serialize};

use crate::{Core, Event};

/// The error of a command that was meant for a profile which is not the active
/// one any more. The interfaces have words of their own for it.
pub const OTHER_PROFILE: &str = "nothing was done: another profile is active now";

/// The same for an account that was disconnected or replaced, or whose server is
/// another one now, be it that another program did it.
pub const OTHER_ACCOUNT: &str = "nothing was done: this account is not connected any more";
/// The same when a pull request is not what the user has seen any more.
pub const NEW_COMMITS: &str = "nothing was merged: there are new commits";
/// Or when nobody can say whether it is.
pub const UNKNOWN_COMMITS: &str = "nothing was merged: the host does not say which commits are in it";
/// The same when a file is not in the conflict that was being solved any more.
pub const OTHER_CONFLICT: &str = "nothing was written: this file is in another conflict now, or in none";

/// The error when the server was changed while a token for the one before was
/// being checked, and when a token could not be for the server at all.
pub const OTHER_SERVER: &str =
    "nothing was saved: this token is for another server than the one in the settings";

/// An AI provider got another server, and its key is for the old one. It has to
/// be typed again, or saved as none.
pub const KEY_FOR_OTHER_SERVER: &str =
    "nothing was saved: the stored key is for the server this provider had before";

/// Windows would keep one key for both names.
pub const AI_NAME_TAKEN: &str =
    "nothing was saved: another AI provider has this name, apart from capital letters";

/// Two such providers are there already, at two servers.
pub const AI_SHARED_KEY: &str =
    "nothing was sent: two AI providers have the same name apart from capital letters, and share one key";

/// The profile an interface shows. That it is the active one is only certain
/// after [`Core::account`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProfileId(String);

impl ProfileId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<T: Into<String>> From<T> for ProfileId {
    fn from(id: T) -> Self {
        Self(id.into())
    }
}

/// Settings and secrets of one profile as they were at one moment. Whatever a
/// command needs of them it takes from here, however long it waits.
pub(crate) struct Account(Settings);

impl Account {
    pub fn of(settings: &Settings) -> Self {
        Self(settings.clone())
    }

    pub fn settings(&self) -> &Settings {
        &self.0
    }

    pub fn profile(&self) -> ProfileId {
        self.0.profile.as_str().into()
    }

    /// The token or key for what these settings say. An error when the file says
    /// something else by now: it would go to a server it was not made for.
    #[allow(clippy::disallowed_methods)] // this is the way
    pub fn secret(&self, login: Login) -> Result<Option<String>, String> {
        self.0.secret(login).map_err(refusal)
    }

    /// The same without a use for it, before something is asked with a token that
    /// was typed.
    pub fn check(&self, login: Login) -> Result<(), String> {
        self.0.turn(login).map(drop).map_err(refusal)
    }

    /// Only whether there is one, for what is shown.
    #[allow(clippy::disallowed_methods)]
    pub fn has(&self, login: Login) -> bool {
        let vault = self.0.vault();
        match login {
            Login::Integration(id) => vault.token(id).is_some(),
            Login::Ai(name) => vault.ai_key(name).is_some(),
        }
    }

    /// Of Git, not of an account.
    #[allow(clippy::disallowed_methods)]
    pub fn forget(&self, kind: &str, target: &str) -> Result<(), String> {
        self.0.vault().forget(kind, target).map_err(|e| e.to_string())
    }

    /// The hosting service a remote belongs to, if it is a known one.
    #[allow(clippy::disallowed_methods)]
    pub fn resolve(&self, url: &str) -> Option<ResolvedHosting> {
        let hosting = &self.0.hosting;
        gud_integrations::resolve_hosting(
            url,
            hosting.github_base_url.as_deref(),
            hosting.gitlab_base_url.as_deref(),
        )
    }

    /// The server of one's own, where the user named one.
    pub fn server(&self, provider: Provider) -> Option<&str> {
        match provider {
            Provider::GitHub => self.0.hosting.github_base_url.as_deref(),
            Provider::GitLab => self.0.hosting.gitlab_base_url.as_deref(),
            Provider::Bitbucket | Provider::AzureDevOps | Provider::Codeberg => None,
        }
    }

    /// Where the API of that server is.
    pub fn api_base(&self, provider: Provider) -> Result<Option<String>, String> {
        let base = self.server(provider).map(|root| gud_integrations::api_base(provider, root));
        base.transpose().map_err(|e| e.to_string())
    }
}

/// Tells one login from another without giving it away: another number after
/// each start.
pub(crate) fn mark(secrets: &[&str]) -> String {
    static KEY: OnceLock<RandomState> = OnceLock::new();
    format!("{:016x}", KEY.get_or_init(RandomState::new).hash_one(secrets))
}

fn refusal(error: StoreError) -> String {
    match error {
        StoreError::Moved => OTHER_ACCOUNT.into(),
        error => error.to_string(),
    }
}

impl Core {
    /// The settings of the active profile, which has to be the one meant. For
    /// commands that change them; nothing is awaited with them in hand.
    pub(crate) fn settings_of(&self, profile: &ProfileId) -> Result<MutexGuard<'_, Settings>, String> {
        let settings = self.settings().lock().map_err(|e| e.to_string())?;
        self.loaded()?;
        if settings.profile != profile.0 {
            return Err(OTHER_PROFILE.into());
        }
        Ok(settings)
    }

    /// The same after a look at what other programs changed, for what is shown.
    pub(crate) fn settings_now(&self, profile: &ProfileId) -> Result<MutexGuard<'_, Settings>, String> {
        let mut settings = self.settings_of(profile)?;
        self.read_accounts(&mut settings);
        Ok(settings)
    }

    /// What the interface shows of `profile`. Before the first thing a command
    /// waits for: afterwards another profile can be the active one, which is an
    /// error. When another program changed it, its secrets are not given out, and
    /// the interface is told: next time it is the new one.
    pub(crate) fn account(&self, profile: &ProfileId) -> Result<Account, String> {
        let mut settings = self.settings_of(profile)?;
        let shown = Account::of(&settings);
        self.read_accounts(&mut settings);
        Ok(shown)
    }

    fn read_accounts(&self, settings: &mut Settings) {
        if settings.read_accounts() {
            self.tell_accounts();
        }
    }

    pub(crate) fn tell_accounts(&self) {
        // Whoever calls this has locks, and the interface may ask at once.
        let events = self.events().clone();
        self.runtime().spawn(async move { events.send(Event::AccountsChanged) });
    }

    /// Until the answer is dropped, no other program changes this login. An error
    /// when one did.
    pub(crate) fn turn(&self, settings: &mut Settings, login: Login) -> Result<Turn, String> {
        settings.turn(login).map_err(|e| self.refused(settings, e))
    }

    /// Reads again what another program changed, so that it can be tried again.
    pub(crate) fn refused(&self, settings: &mut Settings, error: StoreError) -> String {
        if matches!(error, StoreError::Moved) {
            self.read_accounts(settings);
        }
        refusal(error)
    }
}
