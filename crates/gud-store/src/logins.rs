//! Settings that a secret goes with: the server a token is for, the address of
//! an AI provider and its key.

use crate::credentials::{AI, INTEGRATION};
use crate::{Settings, StoreError, Turn};

/// Which secret.
#[derive(Debug, Clone, Copy)]
pub enum Login<'a> {
    /// The token for this integration.
    Integration(&'a str),
    /// The key of the AI provider with this name.
    Ai(&'a str),
}

impl Login<'_> {
    fn name(&self) -> (&'static str, &str) {
        match self {
            Self::Integration(id) => (INTEGRATION, id),
            Self::Ai(name) => (AI, name),
        }
    }
}

impl Settings {
    /// What the secret was made for: a server, an address, an account there.
    fn place(&self, login: Login) -> Vec<Option<&str>> {
        match login {
            Login::Integration("github") => vec![self.hosting.github_base_url.as_deref()],
            Login::Integration("gitlab") => vec![self.hosting.gitlab_base_url.as_deref()],
            Login::Integration("azure-devops") => vec![self.hosting.azure_organization.as_deref()],
            Login::Integration("jira") => vec![self.jira.site_url.as_deref(), self.jira.email.as_deref()],
            Login::Integration("trello") => vec![self.trello.api_key.as_deref()],
            Login::Integration(_) => Vec::new(),
            // The other one with the same key counts too.
            Login::Ai(name) => [self.ai.provider(name), self.ai.twin(name)]
                .map(|one| one.map(|one| one.base_url.as_str()))
                .into(),
        }
    }

    /// Until the answer is dropped, no other program changes this secret or what
    /// it was made for. An error when one did since these settings were read:
    /// then nobody here knows what the secret in the store is for.
    pub fn turn(&self, login: Login) -> Result<Turn, StoreError> {
        let turn = Turn::take(&Self::dir())?;
        let disk = self.on_disk()?;
        match disk.is_none_or(|disk| disk.place(login) == self.place(login)) {
            true => Ok(turn),
            false => Err(StoreError::Moved),
        }
    }

    /// The secret that goes with these settings, and with no others.
    pub fn secret(&self, login: Login) -> Result<Option<String>, StoreError> {
        let _turn = self.turn(login)?;
        let (kind, target) = login.name();
        Ok(self.vault().get(kind, target))
    }

    /// Stores a secret that was made for what these settings say, or forgets it.
    pub fn set_secret(&self, login: Login, secret: Option<&str>) -> Result<(), StoreError> {
        let _turn = self.turn(login)?;
        let (vault, (kind, target)) = (self.vault(), login.name());
        let done = match secret {
            Some(secret) => vault.set(kind, target, secret),
            None => vault.forget(kind, target),
        };
        done.map_err(stuck)
    }

    /// Takes over what the file says about accounts, and tells whether that is
    /// something else. For whoever only wants to know: a file that cannot be read
    /// changes nothing.
    pub fn read_accounts(&mut self) -> bool {
        let Ok(Some(disk)) = self.on_disk() else { return false };
        let is_new = !self.has_accounts_of(&disk);
        let Self { ai, oauth, hosting, jira, trello, .. } = disk;
        (self.ai, self.oauth, self.hosting, self.jira, self.trello) = (ai, oauth, hosting, jira, trello);
        is_new
    }

    pub fn has_accounts_of(&self, other: &Self) -> bool {
        (&self.ai, &self.oauth, &self.hosting, &self.jira, &self.trello)
            == (&other.ai, &other.oauth, &other.hosting, &other.jira, &other.trello)
    }

    /// Changes a part of the settings and gives the secret that goes with it
    /// another value, or none: both or neither. `save` changes and saves settings
    /// as [`change`](Self::change) does. An error says what is true afterwards.
    ///
    /// First the old secret goes, last the new one comes. So there is no moment,
    /// not even after a crash, when a secret stands beside a server it was not
    /// made for. For other programs all of it is one step.
    pub fn change_login<P: Clone>(
        &mut self,
        login: Login,
        secret: Option<&str>,
        part: fn(&mut Self) -> &mut P,
        change: impl FnOnce(&mut P),
        save: impl Fn(&mut Self, &mut dyn FnMut(&mut Self)) -> Result<(), String>,
    ) -> Result<(), StoreError> {
        let _turn = self.turn(login)?;
        let (vault, (kind, target)) = (self.vault(), login.name());
        let old_secret = vault.read(kind, target).map_err(stuck)?;
        vault.forget(kind, target).map_err(stuck)?;
        let put_back = |error: String| match old_secret.as_deref().map(|old| vault.set(kind, target, old)) {
            Some(Err(e)) => {
                let gone = "The token or key is gone too, and has to be typed again";
                StoreError::Login(format!("{error}. {gone}: {e}"))
            }
            _ => StoreError::Login(error),
        };

        // As the file has it: another program may have changed something else.
        let mut old = part(self).clone();
        let mut change = Some(change);
        save(self, &mut |settings| {
            if let Some(change) = change.take() {
                old = part(settings).clone();
                change(part(settings));
            }
        })
        .map_err(put_back)?;
        let Some(secret) = secret else { return Ok(()) };
        let Err(e) = vault.set(kind, target, secret).map_err(stuck) else { return Ok(()) };
        match save(self, &mut |settings| *part(settings) = old.clone()) {
            Ok(()) => Err(put_back(e.to_string())),
            // The old secret is not for what is saved now.
            Err(undo) => {
                Err(StoreError::Login(format!("{e}. The rest was saved, and could not be undone: {undo}")))
            }
        }
    }
}

fn stuck(error: keyring::v1::Error) -> StoreError {
    StoreError::Login(format!("the stored token or key could not be changed: {error}"))
}
