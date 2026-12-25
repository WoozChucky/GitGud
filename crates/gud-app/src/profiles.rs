//! Profiles: listing, creating, changing, deleting, switching, and the
//! per-profile window session.
//!
//! Lock order: `profiles` before `settings`.

use gud_store::{ProfileDraft, Profiles, Session, Settings, PATIENCE};

use crate::Core;

impl Core {
    /// Fails like [`get_settings`](Self::get_settings) while the settings could
    /// not be loaded.
    pub fn list_profiles(&self) -> Result<Profiles, String> {
        self.load()?;
        Ok(self.profiles().lock().map_err(|e| e.to_string())?.clone())
    }

    pub fn create_profile(&self, draft: ProfileDraft) -> Result<Profiles, String> {
        let mut profiles = self.profiles().lock().map_err(|e| e.to_string())?;
        self.loaded()?;
        let current = self.settings().lock().map_err(|e| e.to_string())?.clone();
        let (id, damaged) = profiles
            .change(|list| {
                let id = list.create(&Settings::dir(), draft)?;
                current.for_new_profile(&id).save()?;
                Ok(id)
            })
            .map_err(|e| e.to_string())?;
        self.note_damaged(damaged);
        let list = profiles.clone();
        drop(profiles);
        self.forget_profile(&id);
        Ok(list)
    }

    pub fn update_profile(&self, id: String, draft: ProfileDraft) -> Result<Profiles, String> {
        let mut profiles = self.profiles().lock().map_err(|e| e.to_string())?;
        self.loaded()?;
        let ((), damaged) = profiles.change(|list| list.update(&id, draft)).map_err(|e| e.to_string())?;
        self.note_damaged(damaged);
        self.set_scope(&profiles);
        Ok(profiles.clone())
    }

    /// Removes the profile, its settings file, its secrets and its notices.
    /// Repositories on disk are not touched.
    pub fn delete_profile(&self, id: String) -> Result<Profiles, String> {
        let mut profiles = self.profiles().lock().map_err(|e| e.to_string())?;
        self.loaded()?;
        let deleted = profiles.change(|list| {
            list.remove(&id)?;
            Settings::load_profile(&id)
        });
        let (settings, damaged) = deleted.map_err(|e| e.to_string())?;
        self.note_damaged(damaged);
        // Before anybody can make a new profile with this id.
        let erased = settings.erase();
        let list = profiles.clone();
        drop(profiles);
        self.forget_profile(&id);
        erased.map_err(|e| e.to_string())?;
        Ok(list)
    }

    /// Repositories that were open are no longer watched: the interface closes
    /// them, and opens those of the new profile. Nothing changes when the
    /// settings of that one cannot be read.
    pub fn switch_profile(&self, id: String) -> Result<Profiles, String> {
        let mut profiles = self.profiles().lock().map_err(|e| e.to_string())?;
        self.loaded()?;
        {
            let mut settings = self.settings().lock().map_err(|e| e.to_string())?;
            // Every change is saved as it is made, unless that failed.
            self.save_unsaved(&mut settings);
            let loaded = profiles.change(|list| {
                list.activate(&id)?;
                Settings::read_from(&Settings::dir(), &id, PATIENCE)
            });
            let ((loaded, damaged), damaged_list) = loaded.map_err(|e| e.to_string())?;
            self.note_damaged(damaged_list.into_iter().chain(damaged));
            self.replace_settings(&mut settings, loaded);
            // The open repositories were those of the other profile. Still
            // under the lock, so that none is of the new one yet.
            self.stop_watching(None);
        }
        self.set_scope(&profiles);
        Ok(profiles.clone())
    }

    /// Remembers the open tabs. The profile is explicit because the interface
    /// saves with a delay and may have switched since.
    pub fn set_session(&self, session: Session, profile: String) -> Result<(), String> {
        self.note_in_settings(&profile, "tabs", move |s| s.session = Some(session.clone()))
    }
}
