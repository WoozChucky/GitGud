//! GitGud settings & persistent state.
//!
//! Settings live in `%APPDATA%/GitGud/settings.toml` (platform config dir),
//! or in `profiles/<id>.toml` next to it for profiles other than the default.
//! Pure crate — no tokio/webview deps.

pub mod ai;
pub mod credentials;
mod logins;
pub mod profiles;
mod shared;

pub use credentials::Vault;
pub use logins::Login;
pub use profiles::{is_valid_id, Profile, ProfileDraft, Profiles, DEFAULT_PROFILE};
pub use shared::Turn;

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

const DEFAULT_DISCOVER_DEPTH: usize = 4;
const MAX_RECENTS: usize = 20;
/// How long to wait for a file that something else has open, such as a virus
/// scanner.
pub const PATIENCE: Duration = Duration::from_millis(500);

/// `gud` is a download of its own, which updates do not replace. Up to 0.1.4 it
/// drops every field it does not know when it saves, so a new one here can get
/// lost. `ui-state.json` is safe from that.
///
/// Every struct in it has `serde(default)`: one field that is missing would make
/// the whole file count as damaged.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The profile these settings belong to; decides where they are saved,
    /// whatever profile is active by then. Not part of the file.
    #[serde(skip)]
    pub profile: String,
    /// Open repository tabs, restored at start.
    pub session: Option<Session>,
    /// Where the last clone went.
    pub clone_dir: Option<PathBuf>,
    /// Which git credentials were remembered in the OS store (never the
    /// secrets), so deleting the profile can delete them too.
    pub remembered: Vec<Remembered>,
    /// Roots scanned for repository discovery.
    pub repo_roots: Vec<PathBuf>,
    /// Recently opened repositories (most recent first).
    pub recent_repos: Vec<PathBuf>,
    /// Starred repositories (favorites section): add pushes
    /// front + dedups, so index 0 is the most recently favorited.
    pub favorite_repos: Vec<PathBuf>,
    /// Max directory depth for discovery scans.
    pub discover_depth: usize,
    /// AI subsystem config (part 5; API keys live in the keyring, not here).
    pub ai: ai::AiSettings,
    /// Preferences subset edited by the settings UI (Phase 4 part 4).
    pub ui: UiSettings,
    /// OAuth app client IDs (Phase 5 part 5m). Client IDs are
    /// public config — they live here; access tokens still go to the OS
    /// credential store via `credentials::integration_set_token`.
    pub oauth: OAuthSettings,
    /// Self-hosted server root URLs (Phase 5 part 5n):
    /// GitHub Enterprise Server / self-hosted GitLab. `None` = cloud
    /// only. Values are normalized at write time (scheme required,
    /// trailing `/` stripped) by the callers; tokens stay in the OS
    /// credential store.
    pub hosting: HostingSettings,
    /// Jira integration (Phase 6 part 6j): non-secret
    /// connection config. The API token / PAT stays in the OS
    /// credential store (target `"jira"`).
    pub jira: JiraSettings,
    /// Trello integration (Phase 6 part 6k): the API key is
    /// public-by-Trello's-own-docs (an account-level identifier, like
    /// the OAuth client IDs) so it lives here; the user token stays in
    /// the OS credential store (target `"trello"`).
    pub trello: TrelloSettings,
}

/// Repository tabs in order, and the one in front.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub tabs: Vec<SessionTab>,
    pub active: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionTab {
    pub path: String,
    pub alias: Option<String>,
    /// The repository this one is a submodule of.
    pub parent: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Remembered {
    pub kind: String,
    pub target: String,
}

/// Trello connection settings. `api_key` comes from
/// `https://trello.com/app-key`; the token comes from the authorize
/// page and is stored via `credentials::integration_set_token("trello", …)`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrelloSettings {
    pub api_key: Option<String>,
}

/// Jira connection settings. `site_url` is the site root
/// (`https://acme.atlassian.net` for Cloud, a Server/DC base URL
/// otherwise — the adapter picks the mode by hostname); `email` is the
/// Basic-auth username for Cloud and stays `None` for Server PAT auth.
/// Values are normalized at write time by the callers (scheme required,
/// trailing `/` stripped).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct JiraSettings {
    pub site_url: Option<String>,
    pub email: Option<String>,
}

/// OAuth client IDs per provider. `None` = not configured;
/// the UI/CLI then point at the provider's app-registration page.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OAuthSettings {
    pub github_client_id: Option<String>,
    pub gitlab_client_id: Option<String>,
}

/// Self-hosted server root URLs per provider. `None` = not
/// configured (cloud only). Origins on these hosts resolve to the
/// provider with a derived API base (`{root}/api/v3` / `/api/v4`).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostingSettings {
    pub github_base_url: Option<String>,
    pub gitlab_base_url: Option<String>,
    /// The Azure DevOps organization the stored token was made for. Its
    /// repositories can only be listed by naming it.
    pub azure_organization: Option<String>,
}

/// Preferences subset (settings view). The view replaces this
/// struct wholesale, so it never overlaps fields mutated elsewhere
/// (`ai` via ai_* commands, roots/recents via their own commands).
// Default derives through to ConfirmSettings/DisplaySettings' impls below.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    /// Terminal program override; `None` = gud-terminal auto-detect.
    pub terminal_shell: Option<String>,
    /// External editor program; `None` = auto (VS Code's `code`
    /// when on PATH).
    pub external_editor: Option<String>,
    /// Confirm-before action toggles.
    pub confirm: ConfirmSettings,
    /// Display options (graph-row rendering).
    pub display: DisplaySettings,
    /// UI locale; `None` = Auto (navigator.language
    /// prefix match against shipped locales, else en).
    pub locale: Option<String>,
    /// External merge/diff tool preferences (Phase 6 part 6c).
    pub tools: ToolSettings,
    /// Named editor profiles (Phase 6 part 6d): the ⋯ menu can
    /// open any repo in any saved profile; `external_editor` stays the
    /// single default. Lives in the `ui` subset so the settings view's
    /// wholesale replace (`set_ui_settings`) is the one write path.
    pub editor_profiles: Vec<EditorProfile>,
    /// Looking for news on the remotes without being asked.
    pub sync: SyncSettings,
    /// What the notification list tells about.
    pub notify: NotifySettings,
}

/// `minutes` between background fetches of the open repository, which also
/// reload its pull requests and issues. 0 = never.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncSettings {
    pub minutes: u32,
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self { minutes: 1 }
    }
}

/// News found in the background that is worth a notification.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifySettings {
    /// Commits on the upstream of the checked-out branch.
    pub commits: bool,
    pub pulls: bool,
    pub issues: bool,
}

impl Default for NotifySettings {
    fn default() -> Self {
        Self { commits: true, pulls: true, issues: true }
    }
}

/// A saved named editor: display name + program token (bare name
/// resolved via the editor's cmd+start wrapper, or a full path).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorProfile {
    pub name: String,
    pub program: String,
}

/// External tool overrides. Each field is a tool NAME (resolved
/// via `mergetool.<name>.cmd` / `difftool.<name>.cmd` in git config) or a
/// program path (heuristic: contains a separator or ends .exe/.cmd/.bat/
/// .com). `None` = fall back to git config (`merge.guitool` → `merge.tool`
/// for merges, `diff.guitool` → `diff.tool` for diffs).
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolSettings {
    pub merge_tool: Option<String>,
    pub diff_tool: Option<String>,
}

/// Confirm-before gates. By default everything asks, except committing to
/// the main branch.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfirmSettings {
    pub delete_remote_force: bool,
    pub detached_head_commit: bool,
    pub amend: bool,
    pub default_branch_commit: bool,
}

impl Default for ConfirmSettings {
    fn default() -> Self {
        Self {
            delete_remote_force: true,
            detached_head_commit: true,
            amend: true,
            default_branch_commit: false,
        }
    }
}

/// Display options; `author_date` is `"relative"` or `"absolute"`.
/// `graph_avatars` gates the runtime Gravatar fetches in the commit graph
/// (Phase 7d): default ON, no bundled avatar assets.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplaySettings {
    pub author_date: String,
    pub graph_avatars: bool,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self { author_date: "relative".to_string(), graph_avatars: true }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            profile: DEFAULT_PROFILE.to_string(),
            session: None,
            clone_dir: None,
            remembered: Vec::new(),
            repo_roots: Vec::new(),
            recent_repos: Vec::new(),
            favorite_repos: Vec::new(),
            discover_depth: DEFAULT_DISCOVER_DEPTH,
            ai: ai::AiSettings::default(),
            ui: UiSettings::default(),
            oauth: OAuthSettings::default(),
            hosting: HostingSettings::default(),
            jira: JiraSettings::default(),
            trello: TrelloSettings::default(),
        }
    }
}

impl UiSettings {
    /// These with what an interface changed from `before` to `after`. Others
    /// change them too: another GitGud, or somebody in the file.
    pub fn with_changes(&self, before: &Self, after: &Self) -> Result<Self, StoreError> {
        shared::merged(self, before, after)
    }
}

impl Settings {
    /// Config directory: `GUD_CONFIG_DIR` when set to a non-empty value, else
    /// the platform config dir + `GitGud`. The variable is only for tests and
    /// for copies to try things with: such a copy runs beside the user's GitGud
    /// and has names of its own for its credentials.
    pub fn dir() -> PathBuf {
        match Self::own_dir() {
            Some(dir) => PathBuf::from(dir),
            None => dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("GitGud"),
        }
    }

    /// The folder in `GUD_CONFIG_DIR`, if one is set.
    pub fn own_dir() -> Option<String> {
        std::env::var("GUD_CONFIG_DIR").ok().filter(|dir| !dir.trim().is_empty())
    }

    /// The active profile's settings file.
    pub fn path() -> PathBuf {
        let active = Profiles::load().map(|profiles| profiles.active);
        profiles::settings_file(&Self::dir(), active.as_deref().unwrap_or(DEFAULT_PROFILE))
    }

    /// Load the active profile's settings; defaults when the file is missing
    /// or damaged. Never defaults for a file that is only out of reach just
    /// now: saving them would replace what is in it.
    pub fn load() -> Result<Self, StoreError> {
        Self::load_profile(&Profiles::load()?.active)
    }

    pub fn load_profile(id: &str) -> Result<Self, StoreError> {
        Ok(Self::read_from(&Self::dir(), id, PATIENCE)?.0)
    }

    /// Like [`load_profile`](Self::load_profile), and says when the defaults
    /// are there because the file is damaged.
    pub fn read_from(
        dir: &Path,
        id: &str,
        patience: Duration,
    ) -> Result<(Self, Option<DamagedFile>), StoreError> {
        let (settings, damaged) = read_toml::<Self>(&profiles::settings_file(dir, id), patience)?;
        Ok((Self { profile: id.to_string(), ..settings.unwrap_or_default() }, damaged))
    }

    /// What the file says now. None when there is none, or a damaged one, which
    /// the next change replaces: what is known here counts then.
    pub(crate) fn on_disk(&self) -> Result<Option<Self>, StoreError> {
        let content = read_file(&self.file(), PATIENCE)?.unwrap_or_default();
        if content.trim_ascii().is_empty() {
            return Ok(None);
        }
        Ok(parse::<Self>(&content).ok().map(|settings| Self { profile: self.profile.clone(), ..settings }))
    }

    /// The file these settings are saved in.
    pub fn file(&self) -> PathBuf {
        profiles::settings_file(&Self::dir(), &self.profile)
    }

    /// Writes the file of a new profile. One that exists is replaced, whatever
    /// others wrote to it: use [`change`](Self::change) for that.
    pub fn save(&self) -> Result<(), StoreError> {
        self.save_to(&Self::dir())
    }

    pub fn save_to(&self, dir: &Path) -> Result<(), StoreError> {
        write_toml(&profiles::settings_file(dir, &self.profile), self)
    }

    /// Changes the settings and saves them. What other programs changed since
    /// they were loaded stays, and is known here afterwards; so do fields only
    /// a newer version knows, and comments. After an error nothing has changed.
    /// The file may have been damaged since: then what was known here is saved,
    /// and the user has to be told where the copy is.
    pub fn change(&mut self, change: impl FnOnce(&mut Self)) -> Result<Option<DamagedFile>, StoreError> {
        self.change_in(&Self::dir(), change)
    }

    pub fn change_in(
        &mut self,
        dir: &Path,
        change: impl FnOnce(&mut Self),
    ) -> Result<Option<DamagedFile>, StoreError> {
        let profile = self.profile.clone();
        let file = profiles::settings_file(dir, &profile);
        shared::change(dir, &file, self, |settings| {
            settings.profile = profile;
            change(settings);
            Ok(())
        })
        .map(|((), damaged)| damaged)
    }

    /// The secrets that go with these settings.
    pub fn vault(&self) -> Vault {
        Vault::new(&self.profile)
    }

    /// What a new profile starts from: the preferences, but none of the
    /// repositories, accounts or providers.
    pub fn for_new_profile(&self, id: &str) -> Self {
        Self { profile: id.to_string(), ui: self.ui.clone(), ..Self::default() }
    }

    /// Notes a credential that was put in the OS store.
    pub fn note_remembered(&mut self, kind: &str, target: &str) {
        let entry = Remembered { kind: kind.to_string(), target: target.to_string() };
        if !self.remembered.contains(&entry) {
            self.remembered.push(entry);
        }
    }

    /// Notes that a credential is not in the OS store any more.
    pub fn note_forgotten(&mut self, kind: &str, target: &str) {
        self.remembered.retain(|entry| (&*entry.kind, &*entry.target) != (kind, target));
    }

    /// Removes the settings file and every secret of a deleted profile.
    pub fn erase(self) -> Result<(), StoreError> {
        let vault = self.vault();
        for provider in credentials::PROVIDERS {
            let _ = vault.delete_token(provider); // most were never stored
        }
        for provider in &self.ai.providers {
            let _ = vault.delete_ai_key(&provider.name);
        }
        for entry in &self.remembered {
            let _ = vault.delete(&entry.kind, &entry.target);
        }
        match std::fs::remove_file(self.file()) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Record a recently opened repo (dedup, most-recent-first, capped).
    pub fn add_recent(&mut self, path: PathBuf) {
        self.recent_repos.retain(|p| p != &path);
        self.recent_repos.insert(0, path);
        self.recent_repos.truncate(MAX_RECENTS);
    }

    /// Register a discovery root (dedup).
    pub fn add_root(&mut self, path: PathBuf) {
        if !self.repo_roots.contains(&path) {
            self.repo_roots.push(path);
        }
    }

    /// Star a repo (dedup, most-recently-favorited first).
    pub fn add_favorite(&mut self, path: PathBuf) {
        self.favorite_repos.retain(|p| p != &path);
        self.favorite_repos.insert(0, path);
    }

    /// Unstar a repo (no-op when not favorited).
    pub fn remove_favorite(&mut self, path: &Path) {
        self.favorite_repos.retain(|p| p != path);
    }
}

/// Convenience: does `path` look like a git repository (dir or worktree file)?
pub fn is_repo_root(path: &Path) -> bool {
    path.join(".git").exists()
}

/// A file with something in it that is no settings. GitGud goes on as if it
/// were missing, and the next save replaces it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DamagedFile {
    pub file: PathBuf,
    /// Where its content was copied to.
    pub copy: PathBuf,
}

/// Nothing when the file is missing or damaged. A damaged file is copied
/// aside first: the next save would otherwise replace it for good. An error
/// when that is not possible, or the file cannot be opened within `patience`.
fn read_toml<T: serde::de::DeserializeOwned>(
    path: &Path,
    patience: Duration,
) -> Result<(Option<T>, Option<DamagedFile>), StoreError> {
    let Some(content) = read_file(path, patience)? else { return Ok((None, None)) };
    match parse(&content) {
        Ok(value) => Ok((Some(value), None)),
        Err(reason) => Ok((None, Some(put_aside(path, &content, &reason)?))),
    }
}

/// Nothing when there is no such file.
fn read_file(path: &Path, patience: Duration) -> Result<Option<Vec<u8>>, StoreError> {
    match while_in_use_for(patience, || std::fs::read(path)) {
        Ok(content) => Ok(Some(content)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(reason) => Err(StoreError::Unreadable { file: path.to_path_buf(), reason }),
    }
}

/// An error says why this is no settings file.
fn parse<T: serde::de::DeserializeOwned>(content: &[u8]) -> Result<T, String> {
    let text = std::str::from_utf8(content).map_err(|e| e.to_string())?;
    toml::from_str(text).map_err(|e| e.to_string())
}

/// Copies what is in a damaged file, which is about to be replaced.
fn put_aside(path: &Path, content: &[u8], reason: &str) -> Result<DamagedFile, StoreError> {
    let copy = copy_aside(path, content)
        .map_err(|reason| StoreError::Uncopied { file: path.to_path_buf(), reason })?;
    eprintln!("GitGud: {} is damaged and gets replaced: {reason}", path.display());
    eprintln!("GitGud: what was in it is in {}", copy.display());
    Ok(DamagedFile { file: path.to_path_buf(), copy })
}

/// Puts the content of a damaged file next to it and returns where. An older
/// copy of something else stays.
fn copy_aside(path: &Path, content: &[u8]) -> std::io::Result<PathBuf> {
    let mut number = 1;
    loop {
        let mut copy = path.as_os_str().to_owned();
        copy.push(if number == 1 { ".broken".to_string() } else { format!(".broken-{number}") });
        let copy = PathBuf::from(copy);
        match std::fs::File::create_new(&copy) {
            Ok(mut file) => {
                let written = file.write_all(content).and_then(|()| file.sync_all());
                drop(file);
                return match written {
                    Ok(()) => Ok(copy),
                    Err(e) => {
                        let _ = std::fs::remove_file(&copy); // it would pass for a copy
                        Err(e)
                    }
                };
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                if std::fs::read(&copy)? == content {
                    return Ok(copy);
                }
                number += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

fn write_toml<T: Serialize>(path: &Path, value: &T) -> Result<(), StoreError> {
    Ok(replace_file(path, toml::to_string_pretty(value)?.as_bytes())?)
}

/// Writes through a temporary file, so that neither a crash nor a power cut
/// leaves half a file, and another GitGud that reads meanwhile never meets one.
pub fn replace_file(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let write = || {
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(contents)?;
        file.sync_all()
    };
    write().and_then(|()| while_in_use(|| std::fs::rename(&temporary, path))).inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
}

/// Virus scanners, backups and the like open files for a moment, and Windows
/// refuses others meanwhile. Does `work` again until that moment is over.
pub fn while_in_use<T>(work: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    while_in_use_for(PATIENCE, work)
}

fn while_in_use_for<T>(
    patience: Duration,
    mut work: impl FnMut() -> std::io::Result<T>,
) -> std::io::Result<T> {
    let start = Instant::now();
    loop {
        match work() {
            Err(e) if is_in_use(&e) && start.elapsed() < patience => {
                std::thread::sleep(Duration::from_millis(20));
            }
            done => return done,
        }
    }
}

fn is_in_use(error: &std::io::Error) -> bool {
    // Access denied, sharing violation, lock violation. The first can also be
    // meant for good, which nobody can tell apart.
    cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

#[derive(thiserror::Error, Debug)]
pub enum StoreError {
    #[error("{0}")]
    Profile(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{} could not be read: {reason}", file.display())]
    Unreadable { file: PathBuf, reason: std::io::Error },
    #[error("{} is damaged, and no copy of it could be made: {reason}", file.display())]
    Uncopied { file: PathBuf, reason: std::io::Error },
    #[error("settings parse error: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("settings serialize error: {0}")]
    Ser(#[from] toml::ser::Error),
    #[error("another program is changing the settings of GitGud right now")]
    Busy,
    /// Another program did, since these settings were read.
    #[error("nothing was done: the server or the address of this account was changed meanwhile")]
    Moved,
    /// Settings and their secret were not both changed, and what is true now.
    #[error("{0}")]
    Login(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_roundtrip() {
        let s = Settings::default();
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.discover_depth, DEFAULT_DISCOVER_DEPTH);
        assert!(back.repo_roots.is_empty());
    }

    /// Written out without `..Default::default()`, so that a new field has to come
    /// here too.
    fn all_filled() -> Settings {
        let some = |text: &str| Some(text.to_string());
        Settings {
            profile: DEFAULT_PROFILE.into(),
            session: Some(Session {
                tabs: vec![SessionTab { path: "/a".into(), alias: some("A"), parent: some("/b") }],
                active: some("/a"),
            }),
            clone_dir: Some("/src".into()),
            remembered: vec![Remembered { kind: "pw".into(), target: "https://example.invalid".into() }],
            repo_roots: vec!["/src".into()],
            recent_repos: vec!["/a".into()],
            favorite_repos: vec!["/b".into()],
            discover_depth: 7,
            ai: ai::AiSettings {
                providers: vec![ai::ProviderConfig {
                    name: "local".into(),
                    base_url: "http://localhost:1/v1".into(),
                    models: vec!["small".into()],
                    default_model: some("small"),
                }],
                active: some("local"),
                user_instructions: "Be short".into(),
                commit_message_model: some("small"),
                explain_model: some("small"),
            },
            ui: UiSettings {
                terminal_shell: some("pwsh"),
                external_editor: some("vim"),
                confirm: ConfirmSettings {
                    delete_remote_force: false,
                    detached_head_commit: false,
                    amend: false,
                    default_branch_commit: true,
                },
                display: DisplaySettings { author_date: "absolute".into(), graph_avatars: false },
                locale: some("es"),
                tools: ToolSettings { merge_tool: some("kdiff3"), diff_tool: some("kdiff3") },
                editor_profiles: vec![EditorProfile { name: "Vim".into(), program: "vim".into() }],
                sync: SyncSettings { minutes: 5 },
                notify: NotifySettings { commits: false, pulls: false, issues: false },
            },
            oauth: OAuthSettings { github_client_id: some("a"), gitlab_client_id: some("b") },
            hosting: HostingSettings {
                github_base_url: some("https://a.invalid"),
                gitlab_base_url: some("https://b.invalid"),
                azure_organization: some("example"),
            },
            jira: JiraSettings { site_url: some("https://c.invalid"), email: some("ada@example.com") },
            trello: TrelloSettings { api_key: some("key") },
        }
    }

    /// The way to every field, the sections and those within lists too.
    fn ways(value: &toml::Value, way: &[String], all: &mut Vec<Vec<String>>) {
        let within: Vec<(String, &toml::Value)> = match value {
            toml::Value::Table(table) => table.iter().map(|(key, value)| (key.clone(), value)).collect(),
            toml::Value::Array(list) => {
                list.iter().enumerate().map(|(at, one)| (at.to_string(), one)).collect()
            }
            _ => return,
        };
        for (key, inner) in within {
            let way = [way, &[key]].concat();
            if value.is_table() {
                all.push(way.clone());
            }
            ways(inner, &way, all);
        }
    }

    fn without(value: &toml::Value, way: &[String]) -> toml::Value {
        let mut left = value.clone();
        let (last, before) = way.split_last().unwrap();
        let mut at = &mut left;
        for key in before {
            at = match at {
                toml::Value::Array(list) => &mut list[key.parse::<usize>().unwrap()],
                table => &mut table[key.as_str()],
            };
        }
        at.as_table_mut().unwrap().remove(last);
        left
    }

    #[test]
    fn a_field_that_is_missing_costs_nothing_else() {
        let all = toml::Value::try_from(all_filled()).unwrap();
        let mut fields = Vec::new();
        ways(&all, &[], &mut fields);
        assert!(fields.len() > 50, "{fields:?}");
        for way in fields {
            let left = without(&all, &way);
            let read: Settings = toml::from_str(&toml::to_string(&left).unwrap())
                .unwrap_or_else(|error| panic!("without {}: {error}", way.join(".")));
            let read = toml::Value::try_from(read).unwrap();
            assert_ne!(read, all, "{} has its default", way.join("."));
            assert_eq!(without(&read, &way), left, "without {}", way.join("."));
        }
    }

    #[test]
    fn session_and_clone_folder_roundtrip() {
        let session = Session {
            tabs: vec![
                SessionTab { path: "/a".into(), alias: Some("A".into()), parent: None },
                SessionTab { path: "/a/b".into(), alias: None, parent: Some("/a".into()) },
            ],
            active: Some("/b".into()),
        };
        let mut s =
            Settings { session: Some(session), clone_dir: Some(PathBuf::from("/src")), ..Default::default() };
        s.note_remembered("pw", "https://example.invalid");
        s.note_remembered("pw", "https://example.invalid");
        let back: Settings = toml::from_str(&toml::to_string_pretty(&s).unwrap()).unwrap();
        assert_eq!(back.session, s.session);
        assert_eq!(back.clone_dir, s.clone_dir);
        assert_eq!(back.remembered.len(), 1);
        assert_eq!(back.profile, DEFAULT_PROFILE);
    }

    #[test]
    fn old_settings_file_without_ui_gets_defaults() {
        // A settings.toml written before part 4 has no `ui` key at all.
        let legacy = "discover_depth = 4\nrepo_roots = [\"/r\"]\n";
        let s: Settings = toml::from_str(legacy).unwrap();
        assert_eq!(s.ui.terminal_shell, None);
        assert!(s.ui.confirm.delete_remote_force);
        assert!(s.ui.confirm.detached_head_commit);
        assert!(s.ui.confirm.amend);
        assert!(!s.ui.confirm.default_branch_commit);
        assert_eq!(s.ui.display.author_date, "relative");
        assert!(s.ui.display.graph_avatars, "7d default: avatars ON");
        // And it round-trips with the new field (None serializes as absent).
        let text = toml::to_string_pretty(&s).unwrap();
        assert!(!text.contains("terminal_shell"));
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.ui.display.author_date, "relative");
        assert_eq!(back.repo_roots, s.repo_roots);
    }

    /// A settings.toml written before 7d carries a `display` section WITHOUT
    /// `graph_avatars` — the container default must supply it.
    #[test]
    fn pre_7d_display_section_gets_avatar_default() {
        let legacy = "[ui.display]\nauthor_date = \"absolute\"\n";
        let s: Settings = toml::from_str(legacy).unwrap();
        assert_eq!(s.ui.display.author_date, "absolute");
        assert!(s.ui.display.graph_avatars);
    }

    #[test]
    fn add_recent_dedups_and_caps() {
        let mut s = Settings::default();
        for i in 0..30 {
            s.add_recent(PathBuf::from(format!("/r{i}")));
        }
        assert_eq!(s.recent_repos.len(), MAX_RECENTS);
        assert_eq!(s.recent_repos[0], PathBuf::from("/r29"));
        s.add_recent(PathBuf::from("/r29"));
        assert_eq!(s.recent_repos[0], PathBuf::from("/r29"));
        assert_eq!(s.recent_repos.len(), MAX_RECENTS);
    }

    #[test]
    fn favorites_add_front_dedup_remove() {
        let mut s = Settings::default();
        s.add_favorite(PathBuf::from("/a"));
        s.add_favorite(PathBuf::from("/b"));
        s.add_favorite(PathBuf::from("/a")); // moves to front, no dup
        assert_eq!(s.favorite_repos, vec![PathBuf::from("/a"), PathBuf::from("/b")]);
        s.remove_favorite(Path::new("/a"));
        assert_eq!(s.favorite_repos, vec![PathBuf::from("/b")]);
        s.remove_favorite(Path::new("/never-there")); // no-op
        assert_eq!(s.favorite_repos, vec![PathBuf::from("/b")]);
    }

    #[test]
    fn legacy_settings_file_without_favorites_gets_empty_list() {
        // settings.toml written before favorites existed has no `favorite_repos` key.
        let legacy = "discover_depth = 4\nrepo_roots = [\"/r\"]\nrecent_repos = [\"/r\"]\n";
        let s: Settings = toml::from_str(legacy).unwrap();
        assert!(s.favorite_repos.is_empty());
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert!(back.favorite_repos.is_empty());
    }

    #[test]
    fn legacy_settings_file_without_tools_gets_defaults() {
        // settings.toml written before external tools existed has no `ui.tools` table.
        let legacy = "discover_depth = 4\n[ui]\nlocale = \"en\"\n";
        let s: Settings = toml::from_str(legacy).unwrap();
        assert_eq!(s.ui.tools.merge_tool, None);
        assert_eq!(s.ui.tools.diff_tool, None);
        // Round-trip keeps the defaults loadable.
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.ui.tools.merge_tool, None);
        // Set + clear round-trips.
        let mut s = Settings::default();
        s.ui.tools.merge_tool = Some("kdiff3".into());
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.ui.tools.merge_tool.as_deref(), Some("kdiff3"));
    }

    #[test]
    fn editor_profiles_roundtrip_and_legacy_default() {
        // settings.toml written before named editors existed has no `ui.editor_profiles`.
        let legacy = "discover_depth = 4\n[ui]\nlocale = \"en\"\n";
        let s: Settings = toml::from_str(legacy).unwrap();
        assert!(s.ui.editor_profiles.is_empty());
        // Profiles set → round-trip through TOML (array of tables).
        let mut s = Settings::default();
        s.ui.editor_profiles = vec![
            EditorProfile { name: "VS Code".into(), program: "code.cmd".into() },
            EditorProfile { name: "Notepad++".into(), program: "C:\\tools\\notepad++.exe".into() },
        ];
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.ui.editor_profiles, s.ui.editor_profiles);
        // Clearing drops the entries.
        let mut cleared = back;
        cleared.ui.editor_profiles.clear();
        let text2 = toml::to_string_pretty(&cleared).unwrap();
        assert!(!text2.contains("notepad++"));
        let back2: Settings = toml::from_str(&text2).unwrap();
        assert!(back2.ui.editor_profiles.is_empty());
    }

    #[test]
    fn oauth_client_ids_roundtrip_and_legacy_default() {
        // settings.toml written before OAuth sign-in existed has no `oauth` table.
        let legacy = "discover_depth = 4\n";
        let s: Settings = toml::from_str(legacy).unwrap();
        assert_eq!(s.oauth.github_client_id, None);
        assert_eq!(s.oauth.gitlab_client_id, None);
        // Both set → round-trip; clearing one drops it from the file
        // (None serializes as absent, same as the `ui` fields).
        let mut s = Settings::default();
        s.oauth.github_client_id = Some("Iv1.abc".into());
        s.oauth.gitlab_client_id = Some("gl-uid".into());
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.oauth.github_client_id.as_deref(), Some("Iv1.abc"));
        assert_eq!(back.oauth.gitlab_client_id.as_deref(), Some("gl-uid"));
        let mut cleared = back;
        cleared.oauth.gitlab_client_id = None;
        let text2 = toml::to_string_pretty(&cleared).unwrap();
        assert!(!text2.contains("gl-uid"));
        let back2: Settings = toml::from_str(&text2).unwrap();
        assert_eq!(back2.oauth.github_client_id.as_deref(), Some("Iv1.abc"));
        assert_eq!(back2.oauth.gitlab_client_id, None);
    }

    #[test]
    fn hosting_server_urls_roundtrip_and_legacy_default() {
        // settings.toml written before self-hosted servers existed has no `hosting` table.
        let legacy = "discover_depth = 4\n";
        let s: Settings = toml::from_str(legacy).unwrap();
        assert_eq!(s.hosting.github_base_url, None);
        assert_eq!(s.hosting.gitlab_base_url, None);
        let mut s = Settings::default();
        s.hosting.github_base_url = Some("https://git.corp.example".into());
        s.hosting.gitlab_base_url = Some("https://gitlab.internal".into());
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.hosting.github_base_url.as_deref(), Some("https://git.corp.example"));
        assert_eq!(back.hosting.gitlab_base_url.as_deref(), Some("https://gitlab.internal"));
        let mut cleared = back;
        cleared.hosting.gitlab_base_url = None;
        let text2 = toml::to_string_pretty(&cleared).unwrap();
        assert!(!text2.contains("gitlab.internal"));
        let back2: Settings = toml::from_str(&text2).unwrap();
        assert_eq!(back2.hosting.github_base_url.as_deref(), Some("https://git.corp.example"));
        assert_eq!(back2.hosting.gitlab_base_url, None);
    }

    #[test]
    fn jira_settings_roundtrip_and_legacy_default() {
        // settings.toml written before Jira support has no `jira` table.
        let legacy = "discover_depth = 4\n";
        let s: Settings = toml::from_str(legacy).unwrap();
        assert_eq!(s.jira.site_url, None);
        assert_eq!(s.jira.email, None);
        let mut s = Settings::default();
        s.jira.site_url = Some("https://acme.atlassian.net".into());
        s.jira.email = Some("mia@acme.example".into());
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.jira.site_url.as_deref(), Some("https://acme.atlassian.net"));
        assert_eq!(back.jira.email.as_deref(), Some("mia@acme.example"));
        // Disconnect clears both (None serializes as absent).
        let mut cleared = back;
        cleared.jira.site_url = None;
        cleared.jira.email = None;
        let text2 = toml::to_string_pretty(&cleared).unwrap();
        assert!(!text2.contains("acme"));
        let back2: Settings = toml::from_str(&text2).unwrap();
        assert_eq!(back2.jira.site_url, None);
        assert_eq!(back2.jira.email, None);
    }

    #[test]
    fn trello_settings_roundtrip_and_legacy_default() {
        // settings.toml written before Trello support has no `trello` table.
        let legacy = "discover_depth = 4\n";
        let s: Settings = toml::from_str(legacy).unwrap();
        assert_eq!(s.trello.api_key, None);
        let mut s = Settings::default();
        s.trello.api_key = Some("apiKEY123".into());
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.trello.api_key.as_deref(), Some("apiKEY123"));
        // Disconnect clears the key (None serializes as absent).
        let mut cleared = back;
        cleared.trello.api_key = None;
        let text2 = toml::to_string_pretty(&cleared).unwrap();
        assert!(!text2.contains("apiKEY123"));
        let back2: Settings = toml::from_str(&text2).unwrap();
        assert_eq!(back2.trello.api_key, None);
    }

    #[test]
    fn a_file_is_replaced_as_a_whole_or_not_at_all() {
        let folder = tempfile::tempdir().unwrap();
        let names = || -> Vec<_> {
            std::fs::read_dir(folder.path().join("new"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect()
        };
        let file = folder.path().join("new/state.json");
        replace_file(&file, b"a long first text").unwrap();
        replace_file(&file, b"second").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"second");
        assert_eq!(names(), ["state.json"]);

        // A folder in its place cannot be replaced. What was to be written may
        // be private.
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir_all(file.join("x")).unwrap();
        assert!(replace_file(&file, b"third").is_err());
        assert_eq!(names(), ["state.json"], "something is left behind");
    }

    /// 7f: `GUD_CONFIG_DIR` redirects the config dir; unset or
    /// blank falls back to the platform config dir, and the credential names
    /// follow. Single sequential test — the only others that depend on the
    /// variable are those of the credential store, which take the same lock.
    #[test]
    fn config_dir_env_override() {
        let _store = credentials::tests::STORE_LOCK.lock().unwrap();
        let before = std::env::var_os("GUD_CONFIG_DIR");
        let name = || Vault::new(DEFAULT_PROFILE).name("int", "github");
        std::env::remove_var("GUD_CONFIG_DIR");
        let fallback = dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("GitGud");
        assert_eq!(Settings::dir(), fallback, "unset falls back");
        assert_eq!(name(), "int:github");

        std::env::set_var("GUD_CONFIG_DIR", r"Z:\tmp\gg7f-store");
        assert_eq!(Settings::dir(), PathBuf::from(r"Z:\tmp\gg7f-store"));
        assert_eq!(Settings::path(), PathBuf::from(r"Z:\tmp\gg7f-store\settings.toml"));
        assert!(name().starts_with("test-") && name().ends_with("/int:github"), "{}", name());

        std::env::set_var("GUD_CONFIG_DIR", "   ");
        assert_eq!(Settings::dir(), fallback, "blank falls back");
        assert_eq!(name(), "int:github");

        std::env::remove_var("GUD_CONFIG_DIR");
        assert_eq!(Settings::dir(), fallback);
        if let Some(before) = before {
            std::env::set_var("GUD_CONFIG_DIR", before);
        }
    }
}
