//! Profile commands: list, create, edit, delete, switch, and the per-profile
//! window session.
//!
//! Lock order: `profiles` before `settings`.

use gud_app::core::scope;
use gud_app::Core;
use gud_store::{ProfileDraft, Profiles, Session, Settings};
use tauri::State;

#[tauri::command]
pub fn list_profiles(state: State<'_, Core>) -> Result<Profiles, String> {
    Ok(state.profiles.lock().map_err(|e| e.to_string())?.clone())
}

#[tauri::command]
pub fn create_profile(state: State<'_, Core>, draft: ProfileDraft) -> Result<Profiles, String> {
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
pub fn update_profile(state: State<'_, Core>, id: String, draft: ProfileDraft) -> Result<Profiles, String> {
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
pub fn delete_profile(state: State<'_, Core>, id: String) -> Result<Profiles, String> {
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
pub fn switch_profile(state: State<'_, Core>, id: String) -> Result<Profiles, String> {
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
pub fn set_session(state: State<'_, Core>, session: Session, profile: String) -> Result<(), String> {
    state.update_settings(&profile, |s| s.session = Some(session))
}
