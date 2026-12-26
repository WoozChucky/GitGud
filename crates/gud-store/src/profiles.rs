//! Profiles: self-contained workspaces (work, personal, a client...), each
//! with its own repositories, preferences, integrations, secrets and git
//! identity.
//!
//! `profiles.toml` lists them and names the active one. The `default`
//! profile keeps its settings in `settings.toml`, so installations that
//! predate profiles need no migration; every other profile uses
//! `profiles/<id>.toml` with the same schema.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{read_toml, shared, write_toml, DamagedFile, Settings, StoreError, PATIENCE};

pub const DEFAULT_PROFILE: &str = "default";
const DEFAULT_COLOR: &str = "#45c4b0";
const MAX_NAME: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub color: String,
    /// Commit identity; empty = whatever git itself is configured with.
    #[serde(default)]
    pub git_name: String,
    #[serde(default)]
    pub git_email: String,
}

/// The editable part of a profile.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ProfileDraft {
    pub name: String,
    pub color: String,
    pub git_name: String,
    pub git_email: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Profiles {
    pub active: String,
    pub profiles: Vec<Profile>,
    /// The ids of deleted ones, which no other gets: a command may still wait
    /// for the one that had it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gone: Vec<String>,
}

impl Default for Profiles {
    fn default() -> Self {
        Self { active: DEFAULT_PROFILE.to_string(), profiles: vec![default_profile()], gone: Vec::new() }
    }
}

fn default_profile() -> Profile {
    Profile {
        id: DEFAULT_PROFILE.to_string(),
        name: "Default".to_string(),
        color: DEFAULT_COLOR.to_string(),
        git_name: String::new(),
        git_email: String::new(),
    }
}

/// Ids become file names and credential names, so nothing else is accepted,
/// not even from a hand-edited `profiles.toml`.
pub fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_color(color: &str) -> bool {
    color.len() == 7 && color.starts_with('#') && color[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn settings_file(dir: &Path, id: &str) -> PathBuf {
    if id == DEFAULT_PROFILE {
        dir.join("settings.toml")
    } else {
        dir.join("profiles").join(format!("{id}.toml"))
    }
}

impl Profiles {
    /// The default profile alone when the file is missing or damaged, but an
    /// error when it is only out of reach just now.
    pub fn load() -> Result<Self, StoreError> {
        Ok(Self::read_from(&Settings::dir(), PATIENCE)?.0)
    }

    /// Replaces the file, whatever others wrote to it: use
    /// [`change`](Self::change) when there can be one.
    pub fn save(&self) -> Result<(), StoreError> {
        self.save_to(&Settings::dir())
    }

    /// Like [`load`](Self::load), and says when the list is the default one
    /// because the file is damaged.
    pub fn read_from(dir: &Path, patience: Duration) -> Result<(Self, Option<DamagedFile>), StoreError> {
        let (list, damaged) = read_toml::<Self>(&dir.join("profiles.toml"), patience)?;
        let mut list = list.unwrap_or_default();
        list.tidy();
        Ok((list, damaged))
    }

    /// Whoever wrote the file, what is used of it makes sense.
    fn tidy(&mut self) {
        let mut seen = std::collections::HashSet::new();
        self.profiles.retain(|p| is_valid_id(&p.id) && seen.insert(p.id.clone()));
        if !seen.contains(DEFAULT_PROFILE) {
            self.profiles.insert(0, default_profile());
        }
        if self.get(&self.active).is_none() {
            self.active = DEFAULT_PROFILE.to_string();
        }
    }

    pub fn save_to(&self, dir: &Path) -> Result<(), StoreError> {
        write_toml(&dir.join("profiles.toml"), self)
    }

    /// Changes the list and saves it, unless `change` refuses. Profiles other
    /// programs made since it was loaded stay, and are known here afterwards.
    /// Like [`Settings::change`], it says when the file was damaged.
    pub fn change<T>(
        &mut self,
        change: impl FnOnce(&mut Self) -> Result<T, StoreError>,
    ) -> Result<(T, Option<DamagedFile>), StoreError> {
        self.change_in(&Settings::dir(), change)
    }

    pub fn change_in<T>(
        &mut self,
        dir: &Path,
        change: impl FnOnce(&mut Self) -> Result<T, StoreError>,
    ) -> Result<(T, Option<DamagedFile>), StoreError> {
        let active = self.active.clone();
        shared::change(dir, &dir.join("profiles.toml"), self, |list| {
            list.active = active; // nobody else decides which one this program shows
            list.tidy();
            change(list)
        })
    }

    pub fn get(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// Checks a draft and returns it cleaned up. `id` is the profile being
    /// edited, which may keep its own name.
    fn check(&self, draft: ProfileDraft, id: Option<&str>) -> Result<ProfileDraft, StoreError> {
        let clean = |text: &str| text.trim().replace(['\r', '\n'], " ");
        let name = clean(&draft.name);
        if name.is_empty() {
            return Err(StoreError::Profile("a profile needs a name".into()));
        }
        if name.chars().count() > MAX_NAME {
            return Err(StoreError::Profile(format!("profile names have at most {MAX_NAME} characters")));
        }
        let taken = |p: &&Profile| Some(p.id.as_str()) != id && p.name.to_lowercase() == name.to_lowercase();
        if self.profiles.iter().find(taken).is_some() {
            return Err(StoreError::Profile(format!("there is already a profile named {name}")));
        }
        let color = if is_color(&draft.color) { draft.color } else { DEFAULT_COLOR.to_string() };
        Ok(ProfileDraft { name, color, git_name: clean(&draft.git_name), git_email: clean(&draft.git_email) })
    }

    /// Adds a profile and returns its id. No other had it before, and it must
    /// also be free on disk: a leftover settings file must never be adopted by
    /// a new profile.
    pub fn create(&mut self, dir: &Path, draft: ProfileDraft) -> Result<String, StoreError> {
        let draft = self.check(draft, None)?;
        let mut slug: String = draft
            .name
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .take(32)
            .collect();
        while slug.contains("--") {
            slug = slug.replace("--", "-");
        }
        let slug = match slug.trim_matches('-') {
            "" => "profile",
            other => other,
        };
        let id = std::iter::once(slug.to_string())
            .chain((2..).map(|n| format!("{slug}-{n}")))
            .find(|id| self.get(id).is_none() && !self.gone.contains(id) && !settings_file(dir, id).exists())
            .expect("the sequence is endless");
        self.profiles.push(Profile {
            id: id.clone(),
            name: draft.name,
            color: draft.color,
            git_name: draft.git_name,
            git_email: draft.git_email,
        });
        Ok(id)
    }

    pub fn update(&mut self, id: &str, draft: ProfileDraft) -> Result<(), StoreError> {
        let draft = self.check(draft, Some(id))?;
        let profile = self.profiles.iter_mut().find(|p| p.id == id).ok_or_else(|| unknown(id))?;
        profile.name = draft.name;
        profile.color = draft.color;
        profile.git_name = draft.git_name;
        profile.git_email = draft.git_email;
        Ok(())
    }

    /// Takes a profile off the list. Its settings file and secrets are the
    /// caller's to remove ([`Settings::erase`]).
    pub fn remove(&mut self, id: &str) -> Result<(), StoreError> {
        if id == DEFAULT_PROFILE {
            return Err(StoreError::Profile("the default profile cannot be deleted".into()));
        }
        if id == self.active {
            return Err(StoreError::Profile("switch to another profile before deleting this one".into()));
        }
        self.get(id).ok_or_else(|| unknown(id))?;
        self.profiles.retain(|p| p.id != id);
        self.gone.push(id.to_owned());
        Ok(())
    }

    pub fn activate(&mut self, id: &str) -> Result<(), StoreError> {
        self.get(id).ok_or_else(|| unknown(id))?;
        self.active = id.to_string();
        Ok(())
    }
}

fn unknown(id: &str) -> StoreError {
    StoreError::Profile(format!("no such profile: {id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Dir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("gud-profiles-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn draft(name: &str) -> ProfileDraft {
        ProfileDraft { name: name.into(), color: "#61afef".into(), ..Default::default() }
    }

    fn profiles(dir: &Dir) -> Profiles {
        Profiles::read_from(&dir.0, Duration::ZERO).unwrap().0
    }

    fn settings(dir: &Dir, id: &str) -> Settings {
        Settings::read_from(&dir.0, id, Duration::ZERO).unwrap().0
    }

    #[test]
    fn an_installation_without_profiles_has_the_default_one() {
        let dir = Dir::new("none");
        std::fs::write(dir.0.join("settings.toml"), "recent_repos = [\"/r\"]\n").unwrap();
        let list = profiles(&dir);
        assert_eq!(list.active, DEFAULT_PROFILE);
        assert_eq!(list.profiles.len(), 1);
        let settings = settings(&dir, &list.active);
        assert_eq!(settings.recent_repos, vec![PathBuf::from("/r")]);
    }

    #[test]
    fn profiles_keep_separate_settings() {
        let dir = Dir::new("separate");
        let mut list = profiles(&dir);
        let work = list.create(&dir.0, draft("Work & Co.")).unwrap();
        assert_eq!(work, "work-co");
        list.activate(&work).unwrap();
        list.save_to(&dir.0).unwrap();

        let mut home = settings(&dir, DEFAULT_PROFILE);
        let mut office = settings(&dir, &work);
        home.add_recent(PathBuf::from("/home"));
        office.add_recent(PathBuf::from("/office"));
        office.save_to(&dir.0).unwrap();
        home.save_to(&dir.0).unwrap();

        assert_eq!(profiles(&dir).active, work);
        assert_eq!(settings(&dir, &work).recent_repos, vec![PathBuf::from("/office")]);
        assert_eq!(settings(&dir, DEFAULT_PROFILE).recent_repos, vec![PathBuf::from("/home")]);
    }

    #[test]
    fn ids_are_unique_and_never_adopt_a_leftover_file() {
        let dir = Dir::new("ids");
        let mut list = profiles(&dir);
        assert_eq!(list.create(&dir.0, draft("Work")).unwrap(), "work");
        assert_eq!(list.create(&dir.0, draft("Work!")).unwrap(), "work-2");
        assert_eq!(list.create(&dir.0, draft("日本")).unwrap(), "profile");
        std::fs::create_dir_all(dir.0.join("profiles")).unwrap();
        std::fs::write(dir.0.join("profiles/client.toml"), "").unwrap();
        assert_eq!(list.create(&dir.0, draft("Client")).unwrap(), "client-2");
    }

    /// A command that still waits for the deleted one must not become one of the
    /// next.
    #[test]
    fn the_id_of_a_deleted_profile_is_not_used_again() {
        let dir = Dir::new("again");
        let mut list = profiles(&dir);
        for id in ["work", "work-2", "work-3"] {
            let new = list.change_in(&dir.0, |list| list.create(&dir.0, draft("Work"))).unwrap().0;
            assert_eq!(new, id);
            list.change_in(&dir.0, |list| list.remove(&new)).unwrap();
            list = profiles(&dir); // also after another start
        }
    }

    #[test]
    fn names_are_required_and_unique() {
        let dir = Dir::new("names");
        let mut list = profiles(&dir);
        assert!(list.create(&dir.0, draft("  ")).is_err());
        assert!(list.create(&dir.0, draft("DEFAULT")).is_err());
        let id = list.create(&dir.0, draft("Work")).unwrap();
        list.update(&id, draft("work")).unwrap(); // may keep its own name
        assert!(list.update(&id, draft("Default")).is_err());
        assert!(list.update("ghost", draft("Ghost")).is_err());
    }

    #[test]
    fn default_and_active_profiles_cannot_be_removed() {
        let dir = Dir::new("remove");
        let mut list = profiles(&dir);
        let id = list.create(&dir.0, draft("Work")).unwrap();
        list.activate(&id).unwrap();
        assert!(list.remove(&id).is_err());
        assert!(list.remove(DEFAULT_PROFILE).is_err());
        list.activate(DEFAULT_PROFILE).unwrap();
        list.remove(&id).unwrap();
        assert!(list.activate(&id).is_err());
    }

    #[test]
    fn a_hand_edited_list_cannot_point_outside_the_config_folder() {
        let dir = Dir::new("edited");
        std::fs::write(
            dir.0.join("profiles.toml"),
            "active = \"../../evil\"\n[[profiles]]\nid = \"../../evil\"\nname = \"Evil\"\n[[profiles]]\nid = \"ok\"\nname = \"Ok\"\n",
        ).unwrap();
        let list = profiles(&dir);
        assert_eq!(list.active, DEFAULT_PROFILE);
        assert_eq!(list.profiles.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["default", "ok"]);
    }

    #[test]
    fn a_damaged_file_is_kept_aside_before_it_is_replaced() {
        let dir = Dir::new("broken");
        let file = dir.0.join("settings.toml");
        let read = || Settings::read_from(&dir.0, DEFAULT_PROFILE, Duration::ZERO).unwrap();
        assert_eq!(read().1, None, "a missing file is not damaged");
        // Cut off, and not even text. No copy replaces another one, but the
        // same content needs only one.
        for (text, copy) in [
            (&b"recent_repos = [oops"[..], "settings.toml.broken"),
            (b"discover_depth = 7\n# \xE9\n", "settings.toml.broken-2"),
            (b"\0\0\0\0", "settings.toml.broken-3"),
            (b"recent_repos = [oops", "settings.toml.broken"),
        ] {
            let copy = dir.0.join(copy);
            std::fs::write(&file, text).unwrap();
            for _ in 0..2 {
                let (settings, damaged) = read();
                assert_eq!(damaged, Some(DamagedFile { file: file.clone(), copy: copy.clone() }));
                assert!(settings.recent_repos.is_empty());
                assert_eq!(settings.profile, DEFAULT_PROFILE);
            }
            read().0.save_to(&dir.0).unwrap();
            assert_eq!(std::fs::read(&copy).unwrap(), text);
            assert_eq!(read().1, None);
        }

        std::fs::write(dir.0.join("profiles.toml"), "active = ").unwrap();
        let (list, damaged) = Profiles::read_from(&dir.0, Duration::ZERO).unwrap();
        assert_eq!(list.active, DEFAULT_PROFILE);
        assert_eq!(damaged.unwrap().copy, dir.0.join("profiles.toml.broken"));
    }

    /// Defaults would replace what is in there with the next save.
    #[test]
    fn nobody_gets_defaults_for_a_file_that_would_be_lost() {
        let dir = Dir::new("uncopied");
        let file = dir.0.join("settings.toml");
        let error = || Settings::read_from(&dir.0, DEFAULT_PROFILE, Duration::ZERO).unwrap_err();
        std::fs::write(&file, "oops").unwrap();
        std::fs::create_dir(dir.0.join("settings.toml.broken")).unwrap();
        assert!(matches!(error(), StoreError::Uncopied { .. }), "{}", error());

        // Something else in its place cannot even be read.
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(matches!(error(), StoreError::Unreadable { .. }), "{}", error());
        std::fs::create_dir(dir.0.join("profiles.toml")).unwrap();
        assert!(Profiles::read_from(&dir.0, Duration::ZERO).is_err());
    }

    #[test]
    fn a_new_profile_starts_with_preferences_only() {
        let mut current = Settings::default();
        current.ui.locale = Some("es".into());
        current.jira.email = Some("mia@acme.example".into());
        current.add_recent(PathBuf::from("/r"));
        let fresh = current.for_new_profile("work");
        assert_eq!(fresh.profile, "work");
        assert_eq!(fresh.ui.locale.as_deref(), Some("es"));
        assert_eq!(fresh.jira.email, None);
        assert!(fresh.recent_repos.is_empty());
    }
}
