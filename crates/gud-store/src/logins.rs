//! Settings that a secret goes with: the server a token is for, the address of
//! an AI provider and its key.

use crate::credentials::{AI, INTEGRATION};
use crate::Settings;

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
    /// Changes a part of the settings and gives the secret that goes with it
    /// another value, or none: both or neither. `save` changes and saves settings
    /// as [`change`](Self::change) does. An error says what is true afterwards.
    ///
    /// First the old secret goes, last the new one comes. So there is no moment,
    /// not even after a crash, when a secret stands beside a server it was not
    /// made for.
    pub fn change_login<P: Clone>(
        &mut self,
        login: Login,
        secret: Option<&str>,
        part: fn(&mut Self) -> &mut P,
        change: impl FnOnce(&mut P),
        save: impl Fn(&mut Self, &mut dyn FnMut(&mut Self)) -> Result<(), String>,
    ) -> Result<(), String> {
        let (vault, (kind, target)) = (self.vault(), login.name());
        let stuck = |e: keyring::v1::Error| format!("the stored token or key could not be changed: {e}");
        let old_secret = vault.read(kind, target).map_err(stuck)?;
        vault.forget(kind, target).map_err(stuck)?;
        let put_back = |error: String| match old_secret.as_deref().map(|old| vault.set(kind, target, old)) {
            Some(Err(e)) => format!("{error}. The token or key is gone too, and has to be typed again: {e}"),
            _ => error,
        };

        let old = part(self).clone();
        let mut change = Some(change);
        save(self, &mut |settings| {
            if let Some(change) = change.take() {
                change(part(settings));
            }
        })
        .map_err(put_back)?;
        let Some(secret) = secret else { return Ok(()) };
        let Err(e) = vault.set(kind, target, secret).map_err(stuck) else { return Ok(()) };
        match save(self, &mut |settings| *part(settings) = old.clone()) {
            Ok(()) => Err(put_back(e)),
            // The old secret is not for what is saved now.
            Err(undo) => Err(format!("{e}. The rest was saved, and could not be undone: {undo}")),
        }
    }
}
