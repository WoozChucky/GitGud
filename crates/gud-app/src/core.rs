//! The state of a running GitGud and the few rules for using it.
//!
//! Lock order: `profiles` before `settings`; nothing else is held together,
//! and no lock is held across an `.await`.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gud_git::{GitExecutor, GitScope};
use gud_ipc::SocketService;
use gud_store::{Profiles, Settings, Vault};
use gud_terminal::PtySession;
use gud_watch::FsWatcher;
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::editor::EditorHub;
use crate::events::EventSink;
use crate::prompts::PromptHub;
use crate::rebase::RebaseHub;
use crate::run::Queue;

/// What a program has to say about itself before there is a [`Core`].
pub struct CoreOptions {
    /// Where events go.
    pub events: Arc<dyn EventSink>,
    /// The runtime all work runs on. It has to outlive the core.
    pub runtime: Handle,
    /// The folder of the program, where Git's helpers are. Empty when it is
    /// not known; Git then cannot ask for anything.
    pub helpers: PathBuf,
    /// The version the program reports itself as.
    pub version: &'static str,
}

/// GitGud without an interface. Clones are the same GitGud.
#[derive(Clone)]
pub struct Core(Arc<Inner>);

#[doc(hidden)]
pub struct Inner {
    /// Tells the interface what it did not ask for.
    pub events: Arc<dyn EventSink>,
    runtime: Handle,
    version: &'static str,
    pub profiles: Mutex<Profiles>,
    /// Settings of the active profile.
    pub settings: Mutex<Settings>,
    pub executor: GitExecutor,
    /// Kept alive for the process lifetime; the port file is cleared on exit.
    pub ipc: Mutex<Option<SocketService>>,
    /// Credential-prompt bridge (ask_pass domain ↔ UI), Phase 2.
    pub hub: Arc<PromptHub>,
    /// Rebase todo-editor bridge (seq_editor domain ↔ UI), Phase 3.
    pub rebase_hub: Arc<RebaseHub>,
    /// Commit-message editor bridge (editor domain ↔ UI), Phase 3 part 2.
    pub editor_hub: Arc<EditorHub>,
    /// FS watchers, one per open repo (Phase 4 part 1; multi-repo since
    /// part 3). `open_repo` inserts (skipping a live watcher for
    /// the same path); `close_repo` removes — dropping the entry stops the
    /// watcher, same mechanism as the old single-slot replace.
    pub watcher: Mutex<HashMap<PathBuf, FsWatcher>>,
    /// Live PTY terminal sessions keyed by frontend-assigned id
    /// (Phase 4 part 2), each paired with the repo path it was
    /// opened for (part 3) so `close_repo` can kill a repo's shells. The
    /// emitter thread for a session holds its own `Arc`, so a
    /// replaced/closed session is fully released once its emitter sees EOF.
    pub terms: Mutex<HashMap<String, (PathBuf, Arc<PtySession>)>>,
    /// Repo path from a first-launch argument (`gitgud://…` URI or plain
    /// directory), resolved in `setup` and pulled once by the frontend at
    /// boot. Emitting an event during setup would race the
    /// webview's listener registration; the pull pattern has no race.
    pub pending_open: Mutex<Option<String>>,
    /// Clones in progress, by the id the interface gave them.
    pub clones: Mutex<HashMap<String, oneshot::Sender<()>>>,
    /// Stops the browser sign-in in progress, also by being replaced.
    pub sign_in: Mutex<Option<oneshot::Sender<()>>>,
    /// One command at a time talks to a repository's remotes: two would
    /// fight over the same refs, and the one the user asked for could fail.
    pub remote_turns: Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
    /// For what has to happen one after the other.
    queue: Queue,
}

/// Lets the commands that are still in the Tauri shell reach the state, as
/// `core.settings` and so on. Goes away with the last of them; code in this
/// crate uses the functions below instead.
impl std::ops::Deref for Core {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        &self.0
    }
}

/// The state, for the commands in this crate.
#[allow(dead_code)] // until the commands have moved here
impl Core {
    pub(crate) fn events(&self) -> &Arc<dyn EventSink> {
        &self.0.events
    }

    /// For work that needs tokio although its caller is not on it.
    pub(crate) fn runtime(&self) -> &Handle {
        &self.0.runtime
    }

    /// The version the program reports itself as.
    pub(crate) fn version(&self) -> &'static str {
        self.0.version
    }

    pub(crate) fn profiles(&self) -> &Mutex<Profiles> {
        &self.0.profiles
    }

    /// Settings of the active profile.
    pub(crate) fn settings(&self) -> &Mutex<Settings> {
        &self.0.settings
    }

    pub(crate) fn executor(&self) -> &GitExecutor {
        &self.0.executor
    }

    pub(crate) fn queue(&self) -> &Queue {
        &self.0.queue
    }

    pub(crate) fn ipc(&self) -> &Mutex<Option<SocketService>> {
        &self.0.ipc
    }

    pub(crate) fn hub(&self) -> &Arc<PromptHub> {
        &self.0.hub
    }

    pub(crate) fn rebase_hub(&self) -> &Arc<RebaseHub> {
        &self.0.rebase_hub
    }

    pub(crate) fn editor_hub(&self) -> &Arc<EditorHub> {
        &self.0.editor_hub
    }

    pub(crate) fn watcher(&self) -> &Mutex<HashMap<PathBuf, FsWatcher>> {
        &self.0.watcher
    }

    pub(crate) fn terms(&self) -> &Mutex<HashMap<String, (PathBuf, Arc<PtySession>)>> {
        &self.0.terms
    }

    pub(crate) fn pending_open(&self) -> &Mutex<Option<String>> {
        &self.0.pending_open
    }

    pub(crate) fn clones(&self) -> &Mutex<HashMap<String, oneshot::Sender<()>>> {
        &self.0.clones
    }

    /// Not `sign_in`, which is what a function that signs in is called.
    pub(crate) fn sign_in_stop(&self) -> &Mutex<Option<oneshot::Sender<()>>> {
        &self.0.sign_in
    }
}

impl Core {
    /// Loads profiles and settings. Nothing runs yet.
    pub fn new(options: CoreOptions) -> Self {
        let executor = match helper_bin(&options.helpers, "gud-askpass") {
            Some(bin) => {
                // Port resolved lazily by the helper via the port file (the app
                // writes it in setup, before any git command can run).
                GitExecutor::system().with_askpass(gud_git::AskpassConfig { bin, socket_port: None })
            }
            None => {
                eprintln!(
                    "GitGud: gud-askpass not found next to the executable; credential prompts disabled"
                );
                GitExecutor::system()
            }
        };
        let executor = match helper_bin(&options.helpers, "gud-seqeditor") {
            Some(bin) => {
                executor.with_sequence_editor(gud_git::SequenceEditorConfig { bin, socket_port: None })
            }
            None => {
                eprintln!("GitGud: gud-seqeditor not found next to the executable; interactive rebase todo editing disabled");
                executor
            }
        };
        let executor = match helper_bin(&options.helpers, "gud-editor") {
            Some(bin) => executor.with_editor(gud_git::EditorConfig { bin, socket_port: None }),
            None => {
                eprintln!(
                    "GitGud: gud-editor not found next to the executable; commit-message editing disabled"
                );
                executor
            }
        };
        // Startup diagnostics: which git binary the resolution chain picked - the
        // only "which git" surface until a diagnostics UI exists.
        eprintln!("GitGud: using git: {}", executor.bin().display());

        let profiles = Profiles::load();
        executor.set_scope(scope(&profiles));

        Self(Arc::new(Inner {
            events: options.events,
            runtime: options.runtime,
            version: options.version,
            settings: Mutex::new(Settings::load_profile(&profiles.active)),
            profiles: Mutex::new(profiles),
            clones: Mutex::new(HashMap::new()),
            sign_in: Mutex::new(None),
            remote_turns: Mutex::default(),
            executor,
            ipc: Mutex::new(None),
            hub: Arc::new(PromptHub::new()),
            rebase_hub: Arc::new(RebaseHub::new()),
            editor_hub: Arc::new(EditorHub::new()),
            watcher: Mutex::new(HashMap::new()),
            terms: Mutex::new(HashMap::new()),
            pending_open: Mutex::new(None),
            queue: Queue::default(),
        }))
    }

    /// The active profile's secrets. Commands that wait for the network take
    /// it first and keep it, so a result lands in the profile that asked.
    pub fn vault(&self) -> Result<Vault, String> {
        Ok(self.settings().lock().map_err(|e| e.to_string())?.vault())
    }

    /// Changes and saves the settings of `profile`, active or not.
    pub fn update_settings(&self, profile: &str, change: impl FnOnce(&mut Settings)) -> Result<(), String> {
        let profiles = self.profiles().lock().map_err(|e| e.to_string())?;
        if profiles.get(profile).is_none() {
            return Err("this profile no longer exists".into());
        }
        let mut active = self.settings().lock().map_err(|e| e.to_string())?;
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
        let profiles = self.profiles().lock().map_err(|e| e.to_string())?;
        if profiles.get(vault.profile()).is_none() {
            return Err("this profile no longer exists".into());
        }
        vault.set_token(provider, token).map_err(|e| e.to_string())
    }

    /// Who talks to the repository's remotes, for a command that would rather
    /// give up than wait.
    pub fn remote_turns(&self, path: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut turns = self.0.remote_turns.lock().unwrap_or_else(|e| e.into_inner());
        turns.entry(PathBuf::from(path)).or_default().clone()
    }

    /// Waits for the repository's turn; dropping the guard ends it.
    pub async fn remote_turn(&self, path: &str) -> tokio::sync::OwnedMutexGuard<()> {
        self.remote_turns(path).lock_owned().await
    }

    /// Runs work to its end, also when the caller stops waiting for it. Git
    /// does not stop with its caller, so without this a repository's turn
    /// would be over while Git still talks to the remote.
    pub(crate) async fn to_the_end<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, String>> + Send + 'static,
    ) -> Result<T, String> {
        match self.runtime().spawn(work).await {
            Ok(result) => result,
            Err(e) => match e.try_into_panic() {
                Ok(panic) => std::panic::resume_unwind(panic),
                Err(e) => Err(e.to_string()), // the runtime is shutting down
            },
        }
    }
}

/// The identity and prompt scope git runs with for the active profile.
pub fn scope(profiles: &Profiles) -> GitScope {
    let (user_name, user_email) =
        profiles.get(&profiles.active).map(|p| (p.git_name.clone(), p.git_email.clone())).unwrap_or_default();
    GitScope { profile: profiles.active.clone(), user_name, user_email }
}

/// Locate a helper binary in the program's folder (dev: workspace target
/// dir; packaged: beside the app binary). `None` disables the wiring —
/// the corresponding git flow then fails fast instead of hanging on a
/// terminal prompt.
fn helper_bin(dir: &Path, name: &str) -> Option<PathBuf> {
    // An empty path would mean whatever folder GitGud was started in.
    if dir.as_os_str().is_empty() {
        return None;
    }
    let name = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    let candidate = dir.join(&name);
    if candidate.exists() {
        return Some(candidate);
    }
    // Packaged Windows (NSIS): the bundler installs `bundle.resources` into
    // `$INSTDIR\resources`, not beside the exe.
    let in_resources = dir.join("resources").join(&name);
    in_resources.exists().then_some(in_resources)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_are_only_looked_up_in_the_programs_folder() {
        let name = if cfg!(windows) { "helper.exe" } else { "helper" };
        let folder = tempfile::tempdir().unwrap();
        let (beside, installed) = (folder.path().join(name), folder.path().join("resources").join(name));
        assert_eq!(helper_bin(folder.path(), "helper"), None);
        std::fs::create_dir(folder.path().join("resources")).unwrap();
        std::fs::write(&installed, "").unwrap();
        assert_eq!(helper_bin(folder.path(), "helper"), Some(installed));
        std::fs::write(&beside, "").unwrap();
        assert_eq!(helper_bin(folder.path(), "helper"), Some(beside));

        // An unknown folder is not the current one, even if a helper is there.
        let reachable = folder.path().join("helper");
        assert_eq!(helper_bin(Path::new(""), reachable.to_str().unwrap()), None);
    }
}
