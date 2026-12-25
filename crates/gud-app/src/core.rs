//! The state of a running GitGud and the few rules for using it.
//!
//! Lock order: `profiles`, then `settings`, then `unsaved`, then one of
//! `watchers`, `damaged` and `not_loaded`; nothing else is held together, and
//! no lock is held across an `.await`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Duration;

use gud_git::{GitExecutor, GitScope};
use gud_ipc::SocketService;
use gud_store::{DamagedFile, Login, Profiles, Settings, PATIENCE};
use gud_terminal::PtySession;
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::account::{ProfileId, OTHER_PROFILE};
use crate::editor::EditorHub;
use crate::events::{Event, EventSink};
use crate::lifecycle::interface::Interface;
use crate::lifecycle::lock_soon;
use crate::prompts::{GitWatcher, PromptHub};
use crate::rebase::RebaseHub;
use crate::repos::Watchers;
use crate::run::{Queue, RunningList};
use crate::start::Opening;
use crate::ui_state::Store;
use crate::updating::Updates;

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
    /// The one this program shows.
    pub interface: Interface,
    /// What it was started with, without the program itself and without what was
    /// meant for this start only. After an update the new version opens it again.
    pub opened: Vec<OsString>,
}

/// GitGud without an interface. Clones are the same GitGud.
///
/// One that is made for a single command also knows for which profile that was
/// given, see [`Core::as_now`]. Its Git writes under the name of that profile and
/// gets its logins, whichever is the active one by then.
#[derive(Clone)]
pub struct Core(Arc<Inner>, Option<Arc<Asker>>);

/// The profile a command was given in.
struct Asker {
    scope: GitScope,
    /// From the first use on.
    git: OnceLock<GitExecutor>,
}

type Change = Box<dyn Fn(&mut Settings) + Send>;

pub(crate) struct Damaged {
    pub file: DamagedFile,
    /// The interface knows.
    pub is_told: bool,
    /// Something was saved in its place, so it can be damaged anew.
    pub is_replaced: bool,
}

impl Damaged {
    fn new(file: DamagedFile) -> Self {
        Self { file, is_told: false, is_replaced: false }
    }
}

/// A change of the active profile that could not be saved yet.
struct Unsaved {
    profile: String,
    /// What it is about: a later change of the same takes its place.
    about: String,
    change: Change,
}

/// The core for what the core itself keeps, which would otherwise keep the
/// core.
pub(crate) struct WeakCore(Weak<Inner>);

impl WeakCore {
    pub fn upgrade(&self) -> Option<Core> {
        self.0.upgrade().map(|inner| Core(inner, None))
    }
}

struct Inner {
    /// Tells the interface what it did not ask for.
    events: Arc<dyn EventSink>,
    runtime: Handle,
    version: &'static str,
    interface: Interface,
    /// Without any, and nobody active, while the list could not be read.
    profiles: Mutex<Profiles>,
    /// Settings of the active profile. Defaults while they could not be read,
    /// but always under the id of that profile, which is empty when unknown.
    settings: Mutex<Settings>,
    /// What could not be saved of them yet.
    unsaved: Mutex<Vec<Unsaved>>,
    /// Settings files that were found damaged, until the interface was told and
    /// they were saved.
    damaged: Mutex<Vec<Damaged>>,
    /// Why profiles or settings could not be loaded at the start. Until both
    /// are, GitGud saves neither, or it would replace them.
    not_loaded: Mutex<Option<String>>,
    /// Another GitGud has the settings now, see `let_go`.
    let_go: AtomicBool,
    /// The interface waited in vain for the last of its changes to be saved.
    not_awaited: AtomicBool,
    /// Whether this run has left the mark of `save_all`.
    marked: AtomicBool,
    /// The folder of the program, where Git's helpers are.
    helpers: PathBuf,
    /// Git without its helpers. Shares its scope with the one below.
    git: GitExecutor,
    /// Git with its helpers, from `start` or the first use on.
    executor: OnceLock<GitExecutor>,
    /// Kept alive for the process lifetime; the port file is cleared on exit.
    ipc: Mutex<Option<SocketService>>,
    /// Credential-prompt bridge (ask_pass domain ↔ UI), Phase 2.
    hub: Arc<PromptHub>,
    /// Rebase todo-editor bridge (seq_editor domain ↔ UI), Phase 3.
    rebase_hub: Arc<RebaseHub>,
    /// Commit-message editor bridge (editor domain ↔ UI), Phase 3 part 2.
    editor_hub: Arc<EditorHub>,
    /// FS watchers, one per open repo (Phase 4 part 1; multi-repo since
    /// part 3). `open_repo` inserts (skipping a live watcher for
    /// the same path); `close_repo` removes.
    watchers: Mutex<Watchers>,
    /// Live PTY terminal sessions keyed by frontend-assigned id
    /// (Phase 4 part 2), each paired with the repo path it was
    /// opened for (part 3) so `close_repo` can kill a repo's shells. The
    /// emitter thread for a session holds its own `Arc`, so a
    /// replaced/closed session is fully released once its emitter sees EOF.
    terms: Mutex<HashMap<String, (PathBuf, Arc<PtySession>)>>,
    /// Repositories others ask to open.
    opening: Arc<Opening>,
    /// Clones in progress, by the id the interface gave them.
    clones: Mutex<HashMap<String, oneshot::Sender<()>>>,
    /// Stops the browser sign-in in progress, also by being replaced.
    sign_in: Mutex<Option<oneshot::Sender<()>>>,
    /// One command at a time talks to a repository's remotes: two would
    /// fight over the same refs, and the one the user asked for could fail.
    remote_turns: Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
    /// For what has to happen one after the other.
    queue: Queue,
    running: Arc<RunningList>,
    /// Read when it is first needed.
    ui_state: OnceLock<Store>,
    updates: Updates,
}

/// The state, for the commands in this crate.
impl Core {
    /// For what an interface has to send itself.
    pub fn events(&self) -> &Arc<dyn EventSink> {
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

    pub(crate) fn interface(&self) -> Interface {
        self.0.interface
    }

    /// The folder of the program.
    pub(crate) fn helpers(&self) -> &Path {
        &self.0.helpers
    }

    pub(crate) fn profiles(&self) -> &Mutex<Profiles> {
        &self.0.profiles
    }

    /// Settings of the active profile.
    pub(crate) fn settings(&self) -> &Mutex<Settings> {
        &self.0.settings
    }

    fn unsaved(&self) -> MutexGuard<'_, Vec<Unsaved>> {
        self.0.unsaved.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn damaged(&self) -> MutexGuard<'_, Vec<Damaged>> {
        self.0.damaged.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn executor(&self) -> &GitExecutor {
        let all = || self.0.executor.get_or_init(|| with_helpers(self.0.git.clone(), &self.0.helpers, None));
        let Some(asker) = &self.1 else { return all() };
        asker.git.get_or_init(|| {
            let (git, profile) = (all(), &asker.scope.profile);
            // The same one may have another name by now, and it may only have
            // become known which one it is.
            let is_active = git.scope().is_some_and(|scope| scope.profile == *profile);
            match is_active || profile.is_empty() {
                true => git.as_now(),
                false => git.within(Some(asker.scope.clone())),
            }
        })
    }

    /// The same GitGud for one command that is given now: it belongs to the
    /// active profile, also when another one is chosen before it begins.
    pub fn as_now(&self) -> Self {
        if self.1.is_some() {
            return self.clone();
        }
        self.within(self.0.git.scope().unwrap_or_default())
    }

    /// The same for an interface whose commands arrive a little later: this is
    /// the profile that it shows. An error when that one was deleted. None while
    /// the interface does not know any.
    pub fn of(&self, profile: Option<&ProfileId>) -> Result<Self, String> {
        let profiles = self.profiles().lock().map_err(|e| e.to_string())?;
        match profile {
            Some(profile) if !profiles.active.is_empty() => {
                let scope = scope_of(&profiles, profile.as_str()).ok_or(OTHER_PROFILE)?;
                Ok(self.within(scope))
            }
            _ => Ok(self.as_now()),
        }
    }

    fn within(&self, scope: GitScope) -> Self {
        Self(self.0.clone(), Some(Arc::new(Asker { scope, git: OnceLock::new() })))
    }

    /// The settings of the active profile, for a command that changes them. An
    /// error when it was given in another one.
    pub(crate) fn own_settings(&self) -> Result<MutexGuard<'_, Settings>, String> {
        let settings = self.settings().lock().map_err(|e| e.to_string())?;
        let given_in = self.1.as_ref().map(|asker| &asker.scope.profile).filter(|id| !id.is_empty());
        match given_in.is_none_or(|profile| *profile == settings.profile) {
            true => Ok(settings),
            false => Err(OTHER_PROFILE.into()),
        }
    }

    /// Switching, and what is changed in the active profile.
    pub(crate) fn set_scope(&self, profiles: &Profiles) {
        self.0.git.set_scope(scope(profiles));
    }

    /// Tells the helpers of all git commands from now on where GitGud listens.
    /// A command that ran before this left them to look into the port file.
    pub(crate) fn listens_on(&self, port: u16) {
        let _ = self.0.executor.set(with_helpers(self.0.git.clone(), &self.0.helpers, Some(port)));
    }

    pub(crate) fn queue(&self) -> &Queue {
        &self.0.queue
    }

    pub(crate) fn running(&self) -> &Arc<RunningList> {
        &self.0.running
    }

    pub(crate) fn ui_state_store(&self) -> &OnceLock<Store> {
        &self.0.ui_state
    }

    pub(crate) fn updates(&self) -> &Updates {
        &self.0.updates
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

    pub(crate) fn watchers(&self) -> MutexGuard<'_, Watchers> {
        self.0.watchers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn terms(&self) -> &Mutex<HashMap<String, (PathBuf, Arc<PtySession>)>> {
        &self.0.terms
    }

    pub(crate) fn opening(&self) -> &Arc<Opening> {
        &self.0.opening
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
        let git = GitExecutor::system();
        // Startup diagnostics: which git binary the resolution chain picked - the
        // only "which git" surface until a diagnostics UI exists.
        eprintln!("GitGud: using git: {}", git.bin().display());

        let Read { profiles, settings, damaged, not_loaded } = read_all(PATIENCE);
        if let Some(reason) = &not_loaded {
            eprintln!("GitGud: starting without settings: {reason}");
        }
        git.set_scope(scope(&profiles));

        let inner = Arc::new_cyclic(|core| Inner {
            opening: Arc::new(Opening::new(options.events.clone())),
            events: options.events,
            runtime: options.runtime,
            version: options.version,
            interface: options.interface,
            settings: Mutex::new(settings),
            unsaved: Mutex::default(),
            damaged: Mutex::new(damaged.into_iter().map(Damaged::new).collect()),
            not_loaded: Mutex::new(not_loaded),
            let_go: AtomicBool::new(false),
            not_awaited: AtomicBool::new(false),
            marked: AtomicBool::new(false),
            profiles: Mutex::new(profiles),
            clones: Mutex::new(HashMap::new()),
            sign_in: Mutex::new(None),
            remote_turns: Mutex::default(),
            helpers: options.helpers,
            git: git.with_watcher(Arc::new(GitWatcher(WeakCore(core.clone())))),
            executor: OnceLock::new(),
            ipc: Mutex::new(None),
            hub: Arc::new(PromptHub::new()),
            rebase_hub: Arc::new(RebaseHub::new()),
            editor_hub: Arc::new(EditorHub::new()),
            watchers: Mutex::default(),
            terms: Mutex::new(HashMap::new()),
            queue: Queue::default(),
            running: Arc::default(),
            ui_state: OnceLock::new(),
            updates: Updates::new(options.version, options.opened),
        });
        Self(inner, None)
    }

    fn not_loaded(&self) -> MutexGuard<'_, Option<String>> {
        self.0.not_loaded.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// An error while GitGud has no settings, for whatever would save some.
    pub(crate) fn loaded(&self) -> Result<(), String> {
        self.not_loaded().clone().map_or(Ok(()), Err)
    }

    /// Git for what writes commits or tags. An error while it is not known which
    /// profile is the active one, and with it whose name they would carry.
    /// It stays that name, also when another profile is chosen before Git is done.
    pub(crate) fn author(&self) -> Result<GitExecutor, String> {
        let git = self.executor().as_now();
        if git.scope().is_none_or(|scope| scope.profile.is_empty()) {
            self.loaded()
                .map_err(|e| format!("GitGud does not know yet which profile's name to use: {e}"))?;
        }
        Ok(git)
    }

    /// Tries again what failed at the start. Only for commands that tell the
    /// interface what is in there: it may only replace what it has seen.
    pub(crate) fn load(&self) -> Result<(), String> {
        if self.loaded().is_ok() {
            return Ok(());
        }
        let mut profiles = self.profiles().lock().map_err(|e| e.to_string())?;
        let mut settings = self.settings().lock().map_err(|e| e.to_string())?;
        if self.loaded().is_ok() {
            return Ok(()); // meanwhile
        }
        // Without waiting: the interface asks again.
        let read = read_all(Duration::ZERO);
        // The list alone helps too, and one that was read before still does.
        if !read.profiles.active.is_empty() {
            self.set_scope(&read.profiles);
            (*profiles, *settings) = (read.profiles, read.settings);
            self.note_damaged(read.damaged);
            *self.not_loaded() = read.not_loaded.clone();
        }
        read.not_loaded.map_or(Ok(()), Err)
    }

    /// The settings of `profile` as they are on disk. Fails when they are
    /// there but cannot be read.
    pub(crate) fn load_settings(&self, profile: &str) -> Result<Settings, String> {
        let (settings, damaged) =
            Settings::read_from(&Settings::dir(), profile, PATIENCE).map_err(|e| e.to_string())?;
        self.note_damaged(damaged);
        Ok(settings)
    }

    /// Each is told about once, however often it is read.
    pub(crate) fn note_damaged(&self, files: impl IntoIterator<Item = DamagedFile>) {
        let mut known = self.damaged();
        let before = known.len();
        for file in files {
            if known.iter().all(|other| other.file != file) {
                known.push(Damaged::new(file));
            }
        }
        if known.len() > before {
            // Whoever calls this has locks, and the interface may ask at once.
            let events = self.events().clone();
            self.runtime().spawn(async move { events.send(Event::SettingsDamaged) });
        }
    }

    /// Whether the settings belong to another GitGud, which then is the only
    /// one that writes them.
    pub(crate) fn has_let_go(&self) -> bool {
        self.0.let_go.load(Ordering::SeqCst)
    }

    pub(crate) fn set_let_go(&self, let_go: bool) {
        // Not while somebody saves some, unless that takes for ever.
        let _settings = lock_soon(self.settings());
        self.0.let_go.store(let_go, Ordering::SeqCst);
    }

    /// Changes settings and saves them, unless GitGud has none. What the file
    /// held before is gone then, so it can be damaged anew.
    fn save_change(&self, settings: &mut Settings, change: impl FnOnce(&mut Settings)) -> Result<(), String> {
        self.loaded()?;
        if self.has_let_go() {
            return Err("GitGud is changing to its other interface".into());
        }
        let known = settings.clone();
        let mut is_known = true;
        let change = |settings: &mut Settings| {
            is_known = settings.has_accounts_of(&known);
            change(settings);
        };
        let damaged = settings.change(change).map_err(|e| e.to_string())?;
        if !is_known {
            self.tell_accounts(); // others changed them
        }
        // It may be known since it was loaded, or have been damaged meanwhile.
        self.note_damaged(damaged);
        let file = settings.file();
        let mut known = self.damaged();
        known.iter_mut().filter(|one| one.file.file == file).for_each(|one| one.is_replaced = true);
        known.retain(|one| !(one.is_told && one.is_replaced));
        Ok(())
    }

    /// Changes and saves the settings of `profile`, active or not. After an
    /// error nothing has changed.
    pub fn update_settings(&self, profile: &str, change: impl FnOnce(&mut Settings)) -> Result<(), String> {
        self.settings_in(profile, |settings| self.change_settings(settings, change))
    }

    /// Works on the settings of `profile`, active or not. An error when there is
    /// no such profile any more.
    pub(crate) fn settings_in<T>(
        &self,
        profile: &str,
        work: impl FnOnce(&mut Settings) -> Result<T, String>,
    ) -> Result<T, String> {
        let profiles = self.profiles().lock().map_err(|e| e.to_string())?;
        self.loaded()?;
        if profiles.get(profile).is_none() {
            return Err("this profile no longer exists".into());
        }
        let mut active = self.settings().lock().map_err(|e| e.to_string())?;
        if active.profile == profile {
            return work(&mut active);
        }
        work(&mut self.load_settings(profile)?)
    }

    /// Changes a part of `settings`, saves them, and gives the secret that goes
    /// with them another value, or none. See [`Settings::change_login`].
    pub(crate) fn change_login<P: Clone>(
        &self,
        settings: &mut Settings,
        login: Login,
        secret: Option<&str>,
        part: fn(&mut Settings) -> &mut P,
        change: impl FnOnce(&mut P),
    ) -> Result<(), String> {
        let save = |settings: &mut Settings, change: &mut dyn FnMut(&mut Settings)| {
            self.change_settings(settings, change)
        };
        settings.change_login(login, secret, part, change, save).map_err(|e| self.refused(settings, e))
    }

    /// The same for what GitGud notes by itself, such as the open tabs, and
    /// nobody would do again. When it cannot be saved in the active profile it
    /// counts all the same, and is saved with the next change, when another
    /// profile takes over or at the end. Until then it takes the place of what
    /// was to be saved about the same thing before.
    pub(crate) fn note_in_settings(
        &self,
        profile: &str,
        about: impl Into<String>,
        change: impl Fn(&mut Settings) + Send + 'static,
    ) -> Result<(), String> {
        let profiles = self.profiles().lock().map_err(|e| e.to_string())?;
        self.note_with(&profiles, profile, about, change)
    }

    /// The same for whoever has the list of profiles.
    pub(crate) fn note_with(
        &self,
        profiles: &Profiles,
        profile: &str,
        about: impl Into<String>,
        change: impl Fn(&mut Settings) + Send + 'static,
    ) -> Result<(), String> {
        let about = about.into();
        self.loaded()?;
        if profiles.get(profile).is_none() {
            return Err("this profile no longer exists".into());
        }
        let mut active = self.settings().lock().map_err(|e| e.to_string())?;
        if active.profile != profile {
            return self.save_change(&mut self.load_settings(profile)?, change);
        }
        self.unsaved().retain(|other| other.about != about);
        self.change_settings(&mut active, &change).inspect_err(|_| {
            change(&mut active);
            let profile = profile.to_string();
            self.unsaved().push(Unsaved { profile, about, change: Box::new(change) });
        })
    }

    /// Changes settings and saves them, and also what could not be saved in
    /// their profile before. After an error nothing has changed.
    pub(crate) fn change_settings(
        &self,
        settings: &mut Settings,
        change: impl FnOnce(&mut Settings),
    ) -> Result<(), String> {
        let mut unsaved = self.unsaved();
        self.save_change(settings, |settings| {
            for earlier in unsaved.iter() {
                if earlier.profile == settings.profile {
                    (earlier.change)(settings);
                }
            }
            change(settings);
        })?;
        unsaved.retain(|earlier| earlier.profile != settings.profile);
        Ok(())
    }

    /// Tries a last time to save what could not be, before the settings of the
    /// active profile are gone.
    /// False when it failed again.
    pub(crate) fn save_unsaved(&self, active: &mut Settings) -> bool {
        if self.unsaved().is_empty() {
            return true;
        }
        let saved = self.change_settings(active, |_| ());
        if let Err(e) = &saved {
            eprintln!("GitGud: some settings could not be saved: {e}");
        }
        saved.is_ok()
    }

    /// For the interface, before it ends: whether it had to go on without the
    /// answer that the last changes of tabs or settings are saved.
    pub fn is_not_awaited(&self, not_awaited: bool) {
        self.0.not_awaited.store(not_awaited, Ordering::SeqCst);
    }

    /// Whether anything may be lost although all was tried. `saved` is what is
    /// known otherwise. The first value is whether this run said so before.
    pub(crate) fn mark(&self, saved: bool) -> (bool, bool) {
        let is_behind = !saved || self.0.not_awaited.load(Ordering::SeqCst);
        (self.0.marked.swap(is_behind, Ordering::SeqCst), is_behind)
    }

    /// Others are the active ones from now on, so nothing is left to save.
    pub(crate) fn replace_settings(&self, active: &mut Settings, others: Settings) {
        *active = others;
        self.unsaved().clear();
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

/// The list of profiles, the settings of the active one, which of the two
/// files were damaged, and why one that is there could not be read.
struct Read {
    profiles: Profiles,
    settings: Settings,
    damaged: Vec<DamagedFile>,
    not_loaded: Option<String>,
}

/// Never takes the default profile for the active one: without the list nobody
/// is, and without the settings it is still known who.
fn read_all(patience: Duration) -> Read {
    let folder = Settings::dir();
    let mut read = Read {
        profiles: Profiles { active: String::new(), profiles: Vec::new() },
        settings: Settings { profile: String::new(), ..Settings::default() },
        damaged: Vec::new(),
        not_loaded: None,
    };
    let result = Profiles::read_from(&folder, patience).and_then(|(profiles, damaged)| {
        read.settings.profile = profiles.active.clone();
        read.profiles = profiles;
        read.damaged.extend(damaged);
        Settings::read_from(&folder, &read.profiles.active, patience)
    });
    match result {
        Ok((settings, damaged)) => {
            read.settings = settings;
            read.damaged.extend(damaged);
        }
        Err(e) => read.not_loaded = Some(e.to_string()),
    }
    read
}

/// The identity and prompt scope git runs with for the active profile.
fn scope(profiles: &Profiles) -> GitScope {
    let unknown = || GitScope { profile: profiles.active.clone(), ..GitScope::default() };
    scope_of(profiles, &profiles.active).unwrap_or_else(unknown)
}

fn scope_of(profiles: &Profiles, id: &str) -> Option<GitScope> {
    let profile = profiles.get(id)?;
    let (user_name, user_email) = (profile.git_name.clone(), profile.git_email.clone());
    Some(GitScope { profile: id.into(), user_name, user_email })
}

/// The helpers Git asks through. Without a port they look it up in the port
/// file.
fn with_helpers(git: GitExecutor, helpers: &Path, socket_port: Option<u16>) -> GitExecutor {
    let git = match helper_bin(helpers, "gud-askpass") {
        Some(bin) => git.with_askpass(gud_git::AskpassConfig { bin, socket_port }),
        None => {
            eprintln!("GitGud: gud-askpass not found next to the executable; credential prompts disabled");
            git
        }
    };
    let git = match helper_bin(helpers, "gud-seqeditor") {
        Some(bin) => git.with_sequence_editor(gud_git::SequenceEditorConfig { bin, socket_port }),
        None => {
            eprintln!("GitGud: gud-seqeditor not found next to the executable; interactive rebase todo editing disabled");
            git
        }
    };
    match helper_bin(helpers, "gud-editor") {
        Some(bin) => git.with_editor(gud_git::EditorConfig { bin, socket_port }),
        None => {
            eprintln!("GitGud: gud-editor not found next to the executable; commit-message editing disabled");
            git
        }
    }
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
