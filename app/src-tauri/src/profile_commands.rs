//! Profile commands: list, create, edit, delete, switch, and the per-profile
//! window session.
//!
//! Lock order: `profiles` before `settings`.

use gud_git::GitScope;
use gud_store::{ProfileDraft, Profiles, Session, Settings, Vault};
use tauri::State;

use crate::AppInner;

/// The identity and prompt scope git runs with for the active profile.
pub fn scope(profiles: &Profiles) -> GitScope {
    let (user_name, user_email) =
        profiles.get(&profiles.active).map(|p| (p.git_name.clone(), p.git_email.clone())).unwrap_or_default();
    GitScope { profile: profiles.active.clone(), user_name, user_email }
}

impl AppInner {
    /// The active profile's secrets. Commands that wait for the network take
    /// it first and keep it, so a result lands in the profile that asked.
    pub fn vault(&self) -> Result<Vault, String> {
        Ok(self.settings.lock().map_err(|e| e.to_string())?.vault())
    }

    /// Changes and saves the settings of `profile`, active or not.
    pub fn update_settings(&self, profile: &str, change: impl FnOnce(&mut Settings)) -> Result<(), String> {
        let profiles = self.profiles.lock().map_err(|e| e.to_string())?;
        if profiles.get(profile).is_none() {
            return Err("this profile no longer exists".into());
        }
        let mut active = self.settings.lock().map_err(|e| e.to_string())?;
        if active.profile == profile {
            change(&mut active);
            return active.save().map_err(|e| e.to_string());
        }
        let mut other = Settings::load_profile(profile);
        change(&mut other);
        other.save().map_err(|e| e.to_string())
    }

    /// Stores a token, unless its profile was deleted while the provider
    /// was answering.
    pub fn store_token(&self, vault: &Vault, provider: &str, token: &str) -> Result<(), String> {
        let profiles = self.profiles.lock().map_err(|e| e.to_string())?;
        if profiles.get(vault.profile()).is_none() {
            return Err("this profile no longer exists".into());
        }
        vault.set_token(provider, token).map_err(|e| e.to_string())
    }
}

#[tauri::command]
pub fn list_profiles(state: State<'_, AppInner>) -> Result<Profiles, String> {
    Ok(state.profiles.lock().map_err(|e| e.to_string())?.clone())
}

#[tauri::command]
pub fn create_profile(state: State<'_, AppInner>, draft: ProfileDraft) -> Result<Profiles, String> {
    let mut profiles = state.profiles.lock().map_err(|e| e.to_string())?;
    let mut next = profiles.clone();
    let id = next.create(&Settings::dir(), draft).map_err(|e| e.to_string())?;
    state
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .for_new_profile(&id)
        .save()
        .map_err(|e| e.to_string())?;
    next.save().map_err(|e| e.to_string())?;
    *profiles = next;
    Ok(profiles.clone())
}

#[tauri::command]
pub fn update_profile(
    state: State<'_, AppInner>,
    id: String,
    draft: ProfileDraft,
) -> Result<Profiles, String> {
    let mut profiles = state.profiles.lock().map_err(|e| e.to_string())?;
    let mut next = profiles.clone();
    next.update(&id, draft).map_err(|e| e.to_string())?;
    next.save().map_err(|e| e.to_string())?;
    *profiles = next;
    state.executor.set_scope(scope(&profiles));
    Ok(profiles.clone())
}

/// Removes the profile, its settings file and its secrets. Repositories on
/// disk are not touched.
#[tauri::command]
pub fn delete_profile(state: State<'_, AppInner>, id: String) -> Result<Profiles, String> {
    let mut profiles = state.profiles.lock().map_err(|e| e.to_string())?;
    let mut next = profiles.clone();
    next.remove(&id).map_err(|e| e.to_string())?;
    let settings = Settings::load_profile(&id);
    next.save().map_err(|e| e.to_string())?;
    *profiles = next;
    settings.erase().map_err(|e| e.to_string())?;
    Ok(profiles.clone())
}

#[tauri::command]
pub fn switch_profile(state: State<'_, AppInner>, id: String) -> Result<Profiles, String> {
    let mut profiles = state.profiles.lock().map_err(|e| e.to_string())?;
    let mut next = profiles.clone();
    next.activate(&id).map_err(|e| e.to_string())?;
    next.save().map_err(|e| e.to_string())?;
    *profiles = next;
    // Every change is saved as it is made, so nothing is lost here.
    *state.settings.lock().map_err(|e| e.to_string())? = Settings::load_profile(&id);
    state.executor.set_scope(scope(&profiles));
    Ok(profiles.clone())
}

/// Remembers the open tabs. The profile is explicit because the interface
/// saves with a delay and may have switched since.
#[tauri::command]
pub fn set_session(state: State<'_, AppInner>, session: Session, profile: String) -> Result<(), String> {
    state.update_settings(&profile, |s| s.session = Some(session))
}
