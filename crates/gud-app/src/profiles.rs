//! Profiles: listing, creating, changing, deleting, switching, and the
//! per-profile window session.
//!
//! Lock order: `profiles` before `settings`.

use gud_store::{ProfileDraft, Profiles, Session, Settings};

use crate::core::scope;
use crate::Core;

impl Core {
    pub fn list_profiles(&self) -> Result<Profiles, String> {
        Ok(self.profiles().lock().map_err(|e| e.to_string())?.clone())
    }

    pub fn create_profile(&self, draft: ProfileDraft) -> Result<Profiles, String> {
        let mut profiles = self.profiles().lock().map_err(|e| e.to_string())?;
        let mut next = profiles.clone();
        let id = next.create(&Settings::dir(), draft).map_err(|e| e.to_string())?;
        self.settings()
            .lock()
            .map_err(|e| e.to_string())?
            .for_new_profile(&id)
            .save()
            .map_err(|e| e.to_string())?;
        next.save().map_err(|e| e.to_string())?;
        *profiles = next.clone();
        drop(profiles);
        self.forget_profile(&id);
        Ok(next)
    }

    pub fn update_profile(&self, id: String, draft: ProfileDraft) -> Result<Profiles, String> {
        let mut profiles = self.profiles().lock().map_err(|e| e.to_string())?;
        let mut next = profiles.clone();
        next.update(&id, draft).map_err(|e| e.to_string())?;
        next.save().map_err(|e| e.to_string())?;
        *profiles = next;
        self.executor().set_scope(scope(&profiles));
        Ok(profiles.clone())
    }

    /// Removes the profile, its settings file, its secrets and its notices.
    /// Repositories on disk are not touched.
    pub fn delete_profile(&self, id: String) -> Result<Profiles, String> {
        let mut profiles = self.profiles().lock().map_err(|e| e.to_string())?;
        let mut next = profiles.clone();
        next.remove(&id).map_err(|e| e.to_string())?;
        let settings = Settings::load_profile(&id);
        next.save().map_err(|e| e.to_string())?;
        *profiles = next.clone();
        // Before anybody can make a new profile with this id.
        let erased = settings.erase();
        drop(profiles);
        self.forget_profile(&id);
        erased.map_err(|e| e.to_string())?;
        Ok(next)
    }

    pub fn switch_profile(&self, id: String) -> Result<Profiles, String> {
        let mut profiles = self.profiles().lock().map_err(|e| e.to_string())?;
        let mut next = profiles.clone();
        next.activate(&id).map_err(|e| e.to_string())?;
        next.save().map_err(|e| e.to_string())?;
        *profiles = next;
        // Every change is saved as it is made, so nothing is lost here.
        *self.settings().lock().map_err(|e| e.to_string())? = Settings::load_profile(&id);
        self.executor().set_scope(scope(&profiles));
        Ok(profiles.clone())
    }

    /// Remembers the open tabs. The profile is explicit because the interface
    /// saves with a delay and may have switched since.
    pub fn set_session(&self, session: Session, profile: String) -> Result<(), String> {
        self.update_settings(&profile, |s| s.session = Some(session))
    }
}
