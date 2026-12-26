//! Git process executor — the single place GitGud spawns git.
//!
//! Strategy: all writes go through the real git binary so hooks,
//! LFS filters, credential helpers and GPG behave exactly as on the CLI.
//! Phase 0 scope: run-to-completion + env contract. Cancellation, progress
//! streaming and askpass env wiring arrive in Phase 2.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use serde::Serialize;
use tokio::process::Command;
use tokio::sync::OnceCell;

/// Environment variables the git executor sets for the helper processes.
pub mod env {
    pub const COMMAND_ID: &str = "GUD_COMMAND_ID";
    pub const SOCKET_PORT: &str = "GUD_SOCKET_PORT";
    pub const ASKPASS_SESSION_ID: &str = "GUD_ASKPASS_SESSION_ID";
    pub const ASKPASS_SESSION_ID_SIGN: &str = "GUD_ASKPASS_SESSION_ID_SIGN";
    pub const ASKPASS_SSH_KEY: &str = "GUD_ASKPASS_SSH_KEY";
    pub const ASKPASS_SSH_KEY_SIGN: &str = "GUD_ASKPASS_SSH_KEY_SIGN";
    pub const GPG_PROGRAM: &str = "GUD_GPG_PROGRAM";
    pub const DEBUG_ASKPASS: &str = "GUD_DEBUG_ASKPASS";
    pub const DEBUG_SEQ_EDITOR: &str = "GUD_DEBUG_SEQEDITOR";
    pub const DEBUG_EDITOR: &str = "GUD_DEBUG_EDITOR";
}

#[derive(thiserror::Error, Debug)]
pub enum GitError {
    #[error("failed to spawn git: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("{}", said(*code, stderr))]
    Failed { code: Option<i32>, stderr: String },
    #[error("git output was not valid UTF-8")]
    NonUtf8,
    /// Reserved: gitoxide read-backend failure. No backend ships
    /// yet — the [`GraphSource`](crate::ops::graph::GraphSource) seam is
    /// ready for a future gix graph backend; this variant lands with it.
    #[error("gix read backend: {0}")]
    Gix(String),
    #[error("io error: {0}")]
    Io(#[source] std::io::Error),
    /// External-tool configuration/launch problem (Phase 6 part 6c): missing
    /// tool config, unparseable template, tool not on
    /// PATH. Messages are user-facing guidance (English).
    #[error("{0}")]
    Tool(String),
    /// Out-of-range argument from the caller (reset
    /// modes). Distinct from [`GitError::Failed`], which means git itself
    /// rejected something.
    #[error("{0}")]
    InvalidArg(String),
    /// The file is in another conflict than the caller has seen, or in none.
    #[error("the file is in another conflict now, or in none")]
    OtherConflict,
}

/// Git's own words. They say what went wrong, and a number does not.
fn said(code: Option<i32>, stderr: &str) -> String {
    // The helper that asks for passwords has said why there is no answer.
    let tells = |line: &&str| !line.contains("unable to read askpass response");
    let words = stderr.trim().lines().filter(tells).collect::<Vec<_>>().join("\n");
    match (words.is_empty(), code) {
        (false, _) => words,
        (true, Some(code)) => format!("git exited with {code}"),
        (true, None) => "git was stopped".to_owned(),
    }
}

/// Askpass wiring for spawned git processes (Phase 2). When
/// set, every git run gets `GIT_ASKPASS` + a fresh session id, so
/// credential prompts route to the running app.
#[derive(Debug, Clone)]
pub struct AskpassConfig {
    /// Path to the `gud-askpass` helper binary.
    pub bin: PathBuf,
    /// Socket service port. `None` = the helper reads the announced port
    /// from the port file (the app writes it at startup; precise enough
    /// until multi-instance lands).
    pub socket_port: Option<u16>,
}

/// Sequence-editor wiring for `git rebase -i` (Phase 3). When
/// set, git launches the helper instead of a terminal editor; the helper
/// asks the running app to show and edit the todo.
#[derive(Debug, Clone)]
pub struct SequenceEditorConfig {
    /// Path to the `gud-seqeditor` helper binary.
    pub bin: PathBuf,
    /// Socket service port. `None` = the helper reads the announced port
    /// from the port file (same contract as [`AskpassConfig`]).
    pub socket_port: Option<u16>,
}

/// Commit-message editor wiring for GIT_EDITOR launches (Phase 3 part 2). When
/// set, git launches the helper instead of a terminal
/// editor for every message edit (`rebase --continue` after a conflict
/// stop, reword/squash todo stops, plain `git commit` without `-m`,
/// merge messages); the helper asks the running app to show and edit the
/// message.
#[derive(Debug, Clone)]
pub struct EditorConfig {
    /// Path to the `gud-editor` helper binary.
    pub bin: PathBuf,
    /// Socket service port. `None` = the helper reads the announced port
    /// from the port file (same contract as [`AskpassConfig`]).
    pub socket_port: Option<u16>,
}

/// Hears about every git command of an executor and its clones, on the task
/// that waits for it and before the result is handed on.
pub trait CommandWatcher: std::fmt::Debug + Send + Sync {
    fn started(&self, command_id: &str);
    /// The git process is not there any more. A helper it started may be, and
    /// hold its output open: [`ended`](Self::ended) waits for that one too.
    fn exited(&self, command_id: &str);
    /// The last word about a command. `code` is `None` when git was stopped or
    /// could not be started, and when nobody waits for it any more, in which
    /// case it may still run.
    fn ended(&self, command_id: &str, code: Option<i32>, stderr: &str);
}

/// In front of the id of a command that runs for nobody. No profile can have
/// this name, as theirs are lowercase. Without anything in front of its slash,
/// the shell of Git for Windows would make a path of the id.
const UNKNOWN: &str = "Unknown";

/// Who git runs for: the active profile. Shared by every clone of an
/// executor, so switching profile applies to all of them at once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitScope {
    /// Prefixes the command id (`<profile>/<uuid>`), so a credential prompt
    /// is answered for the profile the command started in even when another
    /// one became active meanwhile. Empty while it is not known which profile
    /// is the active one; then the prefix is one no profile has.
    pub profile: String,
    /// Commit identity; empty = git's own configuration.
    pub user_name: String,
    pub user_email: String,
}

/// Quote a helper path for `GIT_SEQUENCE_EDITOR`. Git launches the editor
/// through a shell (empirically verified on Windows: `sh -c`), so an
/// unquoted path loses its backslashes to sh escaping even without
/// spaces — on Windows the value is always double-quoted; elsewhere only
/// when it contains whitespace (double quotes keep sh from word-splitting
/// while avoiding single-quote edge cases).
#[cfg(windows)]
fn quote_editor_command(bin: &Path) -> String {
    format!("\"{}\"", bin.to_string_lossy())
}

#[cfg(not(windows))]
fn quote_editor_command(bin: &Path) -> String {
    let s = bin.to_string_lossy();
    if s.chars().any(char::is_whitespace) {
        format!("\"{s}\"")
    } else {
        s.into_owned()
    }
}

/// Configured executor. `system()` resolves the git binary through the
/// system-first/bundled-fallback chain; explicit binaries via
/// [`GitExecutor::with_bin`].
#[derive(Debug, Clone)]
pub struct GitExecutor {
    bin: PathBuf,
    askpass: Option<AskpassConfig>,
    seq_editor: Option<SequenceEditorConfig>,
    editor: Option<EditorConfig>,
    extra_env: Vec<(String, String)>,
    scope: Arc<RwLock<Option<GitScope>>>,
    watcher: Option<Arc<dyn CommandWatcher>>,
    /// See [`for_reading`](GitExecutor::for_reading).
    is_for_reading: bool,
    /// See [`plain`](GitExecutor::plain).
    is_plain: bool,
    /// See [`once`](GitExecutor::once).
    answers: Option<Arc<Answers>>,
}

/// What git has said, by the folder it was asked in and the question.
#[derive(Debug, Default)]
struct Answers(Mutex<HashMap<Question, Arc<OnceCell<Answer>>>>);

type Question = (PathBuf, Vec<String>);

/// The id of the command, and how it ended.
type Answer = (String, std::process::Output);

/// Result of one git invocation, correlated by `command_id`.
#[derive(Debug, Clone, Serialize)]
pub struct GitRun {
    pub command_id: String,
    pub args: Vec<String>,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// One command, from its start until the watcher has heard of its end.
struct Watched {
    watcher: Option<Arc<dyn CommandWatcher>>,
    command_id: String,
}

impl Watched {
    fn exited(&self) {
        if let Some(watcher) = &self.watcher {
            watcher.exited(&self.command_id);
        }
    }

    fn end(mut self, code: Option<i32>, stderr: &[u8]) {
        if let Some(watcher) = self.watcher.take() {
            watcher.ended(&self.command_id, code, &String::from_utf8_lossy(stderr));
        }
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        if let Some(watcher) = self.watcher.take() {
            watcher.ended(&self.command_id, None, "");
        }
    }
}

fn succeeded(run: GitRun) -> Result<GitRun, GitError> {
    if run.code != Some(0) {
        return Err(GitError::Failed { code: run.code, stderr: run.stderr });
    }
    Ok(run)
}

impl GitExecutor {
    /// System git: the resolution chain (`GUD_GIT_BIN` override → PATH →
    /// Windows common locations → bundled beside the executable), falling
    /// back to a bare `git` (spawn-time PATH resolution, unchanged error
    /// surface) when nothing is found.
    pub fn system() -> Self {
        Self {
            bin: crate::resolve::resolve_git_bin().unwrap_or_else(|| PathBuf::from("git")),
            askpass: None,
            seq_editor: None,
            editor: None,
            extra_env: Vec::new(),
            scope: Arc::default(),
            watcher: None,
            is_for_reading: false,
            is_plain: false,
            answers: None,
        }
    }

    /// Explicit binary (bundled git, tests, user override).
    pub fn with_bin(bin: impl Into<PathBuf>) -> Self {
        Self {
            bin: bin.into(),
            askpass: None,
            seq_editor: None,
            editor: None,
            extra_env: Vec::new(),
            scope: Arc::default(),
            watcher: None,
            is_for_reading: false,
            is_plain: false,
            answers: None,
        }
    }

    /// Attach askpass wiring (GIT_ASKPASS + session env contract).
    pub fn with_askpass(mut self, cfg: AskpassConfig) -> Self {
        self.askpass = Some(cfg);
        self
    }

    pub fn askpass(&self) -> Option<&AskpassConfig> {
        self.askpass.as_ref()
    }

    /// Attach sequence-editor wiring (GIT_SEQUENCE_EDITOR + port env).
    pub fn with_sequence_editor(mut self, cfg: SequenceEditorConfig) -> Self {
        self.seq_editor = Some(cfg);
        self
    }

    pub fn sequence_editor(&self) -> Option<&SequenceEditorConfig> {
        self.seq_editor.as_ref()
    }

    /// Attach commit-message editor wiring (GIT_EDITOR + port env).
    pub fn with_editor(mut self, cfg: EditorConfig) -> Self {
        self.editor = Some(cfg);
        self
    }

    pub fn editor(&self) -> Option<&EditorConfig> {
        self.editor.as_ref()
    }

    /// Set an extra env var on every spawned git process, applied after
    /// the built-in contract (so it overrides the contract and the
    /// ambient env). Test seam + escape hatch: the rebase op tests pin
    /// `GIT_EDITOR=true` so conflict-continue commits stay hermetic;
    /// app-side message editing uses [`with_editor`](Self::with_editor)
    /// instead (Phase 3 part 2).
    pub fn with_env(mut self, key: &str, value: impl Into<String>) -> Self {
        self.extra_env.push((key.to_string(), value.into()));
        self
    }

    pub fn with_watcher(mut self, watcher: Arc<dyn CommandWatcher>) -> Self {
        self.watcher = Some(watcher);
        self
    }

    /// A copy whose commands end when nobody waits for them any more: whoever
    /// drops the future of one stops git, with the helpers it started. Only for
    /// commands that change nothing. All others run to their end, or they
    /// would leave a lock or half of a change behind.
    pub fn for_reading(&self) -> Self {
        Self { is_for_reading: true, ..self.clone() }
    }

    /// A copy that asks git the same thing only once, and gives the same answer
    /// again. Only for reading what belongs together, such as one refresh, and
    /// to be dropped after it: what changes meanwhile is not seen. Holds for
    /// [`run`](Self::run) and its variants without input.
    pub fn once(&self) -> Self {
        Self { answers: Some(Arc::default()), ..self.clone() }
    }

    /// A copy whose commands cannot ask for a password, for what nobody waits
    /// for: a remote that needs one fails.
    pub fn without_prompts(&self) -> Self {
        self.clone()
            .with_env("GIT_ASKPASS", "")
            .with_env("SSH_ASKPASS", "")
            // Git Credential Manager would open its own sign-in window.
            .with_env("GCM_INTERACTIVE", "never")
    }

    /// A copy for questions that git answers by itself, from its refs, commits
    /// and settings: `rev-parse`, `for-each-ref`, `log` without changes, and
    /// the like.
    ///
    /// The `git` that is found first on Windows is a small program that sets up
    /// PATH and more for what git may start, then starts the real one and waits;
    /// and each comes with a `conhost`. Here the real one is started, without
    /// any console: one process in place of three. So this is not for anything
    /// that can start a hook, a filter, a helper, ssh or a program of the user.
    /// That is also any command which looks at files in the folder or at what
    /// changed in them, such as `status`, `diff` and `show`.
    ///
    /// One thing can still start: in a partial clone git fetches an object that
    /// a ref names and that is not there. That may fail for want of what the
    /// wrapper sets up, and never asks for a password, nor GitGud for a login it
    /// knows. Then the object stays missing, and a list with that ref is told to
    /// be incomplete.
    pub fn plain(&self) -> Self {
        let Some(real) = self.real() else { return self.clone() };
        Self { bin: real, is_plain: true, ..self.without_prompts() }
    }

    /// The program that `bin` starts, if that is known to be the wrapper of Git
    /// for Windows: another one may set up something of its own. Looks each
    /// time, because an update can move it.
    fn real(&self) -> Option<PathBuf> {
        const SYSTEMS: [&str; 4] = ["mingw64", "clangarm64", "ucrt64", "mingw32"];
        // Somebody wants to have other parts of Git than those beside it.
        const PLACE: &str = "GIT_EXEC_PATH";
        let is_told = std::env::var_os(PLACE).is_some() || self.extra_env.iter().any(|(key, _)| key == PLACE);
        let is_named = |path: &Path, names: &[&str]| {
            path.file_name().is_some_and(|name| names.iter().any(|other| name.eq_ignore_ascii_case(other)))
        };
        if !cfg!(windows) || is_told || !is_named(&self.bin, &["git.exe"]) {
            return None;
        }
        let folder = self.bin.parent()?;
        let root = folder.parent()?;
        let of = |system: &Path| {
            let git = system.join("bin").join("git.exe");
            (git.is_file() && system.join("libexec").join("git-core").is_dir()).then_some(git)
        };
        if is_named(folder, &["bin"]) && is_named(root, &SYSTEMS) {
            return of(root);
        }
        let mut found = SYSTEMS.iter().filter_map(|system| of(&root.join(system)));
        let real = found.next().filter(|_| is_named(folder, &["cmd", "bin"]))?;
        found.next().is_none().then_some(real)
    }

    /// Applies to every git command started from now on, by this executor
    /// and its clones.
    pub fn set_scope(&self, scope: GitScope) {
        *self.scope.write().unwrap_or_else(|e| e.into_inner()) = Some(scope);
    }

    /// A copy that keeps the profile of now, whichever is chosen later.
    pub fn as_now(&self) -> Self {
        self.within(self.scope())
    }

    /// A copy that runs for this profile, whichever is chosen.
    pub fn within(&self, scope: Option<GitScope>) -> Self {
        Self { scope: Arc::new(RwLock::new(scope)), ..self.clone() }
    }

    pub fn scope(&self) -> Option<GitScope> {
        self.scope.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn command_id(&self) -> String {
        let id = uuid::Uuid::new_v4();
        match self.scope() {
            Some(scope) if scope.profile.is_empty() => format!("{UNKNOWN}/{id}"),
            Some(scope) => format!("{}/{id}", scope.profile),
            None => id.to_string(),
        }
    }

    pub fn bin(&self) -> &Path {
        &self.bin
    }

    /// Build a git command with the standard env contract. The caller
    /// selects stdin: [`run`](Self::run) passes `Stdio::null()`,
    /// [`run_with_stdin`](Self::run_with_stdin) passes `Stdio::piped()`.
    fn build_command(&self, cwd: &Path, args: &[&str], command_id: &str, stdin: Stdio) -> Command {
        let mut cmd = Command::new(&self.bin);
        #[cfg(windows)]
        {
            // Git runs are non-interactive (piped stdio +
            // GIT_TERMINAL_PROMPT=0), so the child must never be handed a
            // console: under Windows Terminal that console is a ConPTY
            // session, which tears down mid-launch when the app's process
            // tree dies — surfacing "error … when launching …" in a terminal.
            // Same flag the app's tool/updater/cli
            // spawns already use; it does not touch the piped I/O.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            // None at all, for what starts nothing that could want one.
            const DETACHED_PROCESS: u32 = 0x0000_0008;
            cmd.creation_flags(if self.is_plain { DETACHED_PROCESS } else { CREATE_NO_WINDOW });
        }
        cmd.args(args)
            .current_dir(cwd)
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("GIT_TERMINAL_PROMPT", "0")
            // Reading must not write: a status that refreshes the index would
            // wake the file watcher, and could block a commit in a terminal.
            .env("GIT_OPTIONAL_LOCKS", "0")
            // GitGud and its interfaces look for git's own words. For messages
            // this counts more than any other variable, LC_ALL included, and
            // hooks keep the user's locale in everything else.
            .env("LANGUAGE", "en")
            .env(env::COMMAND_ID, command_id);
        if let Some(cfg) = &self.askpass {
            // Askpass env contract: the
            // helper finds the app via the port (env when known, port
            // file otherwise) and correlates prompts by session id (one
            // session per git command here).
            cmd.env("GIT_ASKPASS", &cfg.bin)
                .env(env::ASKPASS_SESSION_ID, command_id)
                .env(env::ASKPASS_SESSION_ID_SIGN, format!("{command_id}-sign"));
            if let Some(port) = cfg.socket_port {
                cmd.env(env::SOCKET_PORT, port.to_string());
            }
        }
        if let Some(cfg) = &self.seq_editor {
            // Sequence-editor contract: git launches the helper
            // with the todo path as its only argument; the helper finds the
            // app via the port (env when known, port file otherwise).
            cmd.env("GIT_SEQUENCE_EDITOR", quote_editor_command(&cfg.bin));
            if let Some(port) = cfg.socket_port {
                cmd.env(env::SOCKET_PORT, port.to_string());
            }
        }
        if let Some(cfg) = &self.editor {
            // Commit-message editor contract: git launches the
            // helper with the message file path as its only argument —
            // the same single-arg shape as the sequence editor.
            cmd.env("GIT_EDITOR", quote_editor_command(&cfg.bin));
            if let Some(port) = cfg.socket_port {
                cmd.env(env::SOCKET_PORT, port.to_string());
            }
        }
        if let Some(scope) = self.scope() {
            // Command-level configuration, on top of whatever the
            // environment already carries.
            let base: usize =
                std::env::var("GIT_CONFIG_COUNT").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
            let identity = [("user.name", &scope.user_name), ("user.email", &scope.user_email)];
            let mut count = base;
            for (key, value) in identity.into_iter().filter(|(_, value)| !value.is_empty()) {
                cmd.env(format!("GIT_CONFIG_KEY_{count}"), key)
                    .env(format!("GIT_CONFIG_VALUE_{count}"), value);
                count += 1;
            }
            if count > base {
                cmd.env("GIT_CONFIG_COUNT", count.to_string());
            }
        }
        // Caller overrides last: they win over the built-in contract and
        // the ambient env.
        for (key, value) in &self.extra_env {
            cmd.env(key, value);
        }
        cmd
    }

    fn watched(&self, command_id: &str) -> Watched {
        if let Some(watcher) = &self.watcher {
            watcher.started(command_id);
        }
        Watched { watcher: self.watcher.clone(), command_id: command_id.to_string() }
    }

    /// Runs git to its end. `input` is all it can read.
    async fn output(
        &self,
        cwd: &Path,
        args: &[&str],
        command_id: &str,
        input: Option<&[u8]>,
    ) -> Result<std::process::Output, GitError> {
        let stdin = if input.is_some() { Stdio::piped() } else { Stdio::null() };
        let mut cmd = self.build_command(cwd, args, command_id, stdin);
        let watched = self.watched(command_id);
        let mut running =
            Running { child: Some(cmd.spawn().map_err(GitError::Spawn)?), stops: self.is_for_reading };
        let child =
            running.child.as_mut().ok_or_else(|| GitError::Io(std::io::Error::other("no process")))?;
        if let Some(input) = input {
            use tokio::io::AsyncWriteExt;
            let mut stdin = child
                .stdin
                .take()
                .ok_or_else(|| GitError::Io(std::io::Error::other("stdin pipe missing")))?;
            stdin.write_all(input).await.map_err(GitError::Io)?;
        } // Dropping stdin closes the pipe so git sees EOF.
        let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
        let exit = async {
            let status = child.wait().await?;
            watched.exited();
            Ok(status)
        };
        let (status, stdout, stderr) =
            tokio::try_join!(exit, read_to_end(stdout), read_to_end(stderr)).map_err(GitError::Spawn)?;
        watched.end(status.code(), &stderr);
        Ok(std::process::Output { status, stdout, stderr })
    }

    /// Runs git to its end without input, or repeats what it said: see
    /// [`once`](Self::once). A command that could not run is tried again.
    async fn answer(&self, cwd: &Path, args: &[&str]) -> Result<Answer, GitError> {
        let ask = || async {
            let command_id = self.command_id();
            let output = self.output(cwd, args, &command_id, None).await?;
            Ok((command_id, output))
        };
        let Some(answers) = &self.answers else { return ask().await };
        let question = (cwd.to_path_buf(), args.iter().map(|arg| arg.to_string()).collect());
        let answer =
            answers.0.lock().unwrap_or_else(PoisonError::into_inner).entry(question).or_default().clone();
        answer.get_or_try_init(ask).await.cloned()
    }

    /// Decode a finished run into [`GitRun`]. `lossy` swaps invalid bytes
    /// for U+FFFD instead of failing — display-only ops use it (Phase 6
    /// part 6b: `git blame` emits raw file bytes).
    fn finish(
        &self,
        command_id: String,
        args: &[&str],
        output: std::process::Output,
        lossy: bool,
    ) -> Result<GitRun, GitError> {
        let decode = |bytes: Vec<u8>| -> Result<String, GitError> {
            if lossy {
                Ok(String::from_utf8_lossy(&bytes).into_owned())
            } else {
                String::from_utf8(bytes).map_err(|_| GitError::NonUtf8)
            }
        };
        let stdout = decode(output.stdout)?;
        let stderr = decode(output.stderr)?;
        Ok(GitRun {
            command_id,
            args: args.iter().map(|a| a.to_string()).collect(),
            code: output.status.code(),
            stdout,
            stderr,
        })
    }

    /// Run git in `cwd` with the standard env contract. Captures stdout and
    /// stderr separately; a non-zero exit is not an error here (see
    /// [`run_ok`](Self::run_ok)).
    pub async fn run(&self, cwd: &Path, args: &[&str]) -> Result<GitRun, GitError> {
        let (command_id, output) = self.answer(cwd, args).await?;
        self.finish(command_id, args, output, false)
    }

    /// Like [`run`](Self::run), but decodes output as lossy UTF-8 (U+FFFD
    /// for invalid bytes). For display-only ops where git may echo raw file
    /// bytes — `git blame` on binary/latin-1 files (Phase 6 part 6b), commits
    /// in an undeclared encoding. Never use for patches or file
    /// contents that are written back.
    pub async fn run_lossy(&self, cwd: &Path, args: &[&str]) -> Result<GitRun, GitError> {
        let (command_id, output) = self.answer(cwd, args).await?;
        self.finish(command_id, args, output, true)
    }

    /// Like [`run`](Self::run), but feeds `input` to the child's stdin and
    /// closes it (EOF) before waiting. Used for patch input — `git apply`
    /// reads the patch from stdin (Phase 6 part 6a).
    pub async fn run_with_stdin(&self, cwd: &Path, args: &[&str], input: &[u8]) -> Result<GitRun, GitError> {
        self.feed(cwd, args, input, false).await
    }

    /// [`run_with_stdin`](Self::run_with_stdin), decoding like
    /// [`run_lossy`](Self::run_lossy).
    pub async fn run_lossy_with_stdin(
        &self,
        cwd: &Path,
        args: &[&str],
        input: &[u8],
    ) -> Result<GitRun, GitError> {
        self.feed(cwd, args, input, true).await
    }

    async fn feed(&self, cwd: &Path, args: &[&str], input: &[u8], lossy: bool) -> Result<GitRun, GitError> {
        let command_id = self.command_id();
        let output = self.output(cwd, args, &command_id, Some(input)).await?;
        self.finish(command_id, args, output, lossy)
    }

    /// Like [`run`](Self::run) but errors on non-zero exit.
    pub async fn run_ok(&self, cwd: &Path, args: &[&str]) -> Result<GitRun, GitError> {
        succeeded(self.run(cwd, args).await?)
    }

    /// Like [`run_lossy`](Self::run_lossy) but errors on non-zero exit.
    pub async fn run_ok_lossy(&self, cwd: &Path, args: &[&str]) -> Result<GitRun, GitError> {
        succeeded(self.run_lossy(cwd, args).await?)
    }

    /// Runs git and reports each line of stderr as it arrives; progress
    /// meters redraw with `\r`, which counts as a line end here. Returns the
    /// exit code, or `None` when `cancel` completed first, in which case git
    /// and its helper processes have been stopped.
    pub async fn run_streaming(
        &self,
        cwd: &Path,
        args: &[&str],
        mut on_line: impl FnMut(&str),
        cancel: impl std::future::Future<Output = ()>,
    ) -> Result<Option<Option<i32>>, GitError> {
        use tokio::io::AsyncReadExt;
        let command_id = self.command_id();
        let mut cmd = self.build_command(cwd, args, &command_id, Stdio::null());
        cmd.stdout(Stdio::null()).kill_on_drop(true);
        let watched = self.watched(&command_id);
        let mut child = cmd.spawn().map_err(GitError::Spawn)?;
        let mut stderr =
            child.stderr.take().ok_or_else(|| GitError::Io(std::io::Error::other("stderr pipe missing")))?;
        let mut said = Vec::new();
        let read = async {
            let mut line = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = stderr.read(&mut chunk).await.map_err(GitError::Io)?;
                said.extend_from_slice(&chunk[..n]);
                for &byte in &chunk[..n] {
                    if byte != b'\r' && byte != b'\n' {
                        line.push(byte);
                        continue;
                    }
                    if !line.is_empty() {
                        on_line(&String::from_utf8_lossy(&line));
                        line.clear();
                    }
                }
                if n == 0 {
                    if !line.is_empty() {
                        on_line(&String::from_utf8_lossy(&line));
                    }
                    return Ok::<(), GitError>(());
                }
            }
        };
        let exit = async {
            let status = child.wait().await.map_err(GitError::Spawn)?;
            watched.exited();
            Ok(status)
        };
        let status = tokio::select! {
            result = async { tokio::try_join!(exit, read) } => result?.0,
            () = cancel => {
                stop(&mut child).await;
                watched.exited();
                return Ok(None);
            }
        };
        watched.end(status.code(), &said);
        Ok(Some(status.code()))
    }

    /// Runs git and reports what it prints as it arrives, in pieces that end
    /// anywhere. `input` goes to its stdin. Returns the exit code and stderr, or
    /// `None` when `cancel` completed first, in which case git has been stopped.
    /// If the caller drops this instead, git ends when it next prints something.
    ///
    /// `on_output` may take a while to be there: git starts at once, and when
    /// the pipe is full it waits.
    pub async fn run_reading<F: FnMut(&[u8])>(
        &self,
        cwd: &Path,
        args: &[&str],
        input: &[u8],
        on_output: impl std::future::Future<Output = F>,
        cancel: impl std::future::Future<Output = ()>,
    ) -> Result<Option<(Option<i32>, String)>, GitError> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let command_id = self.command_id();
        let mut cmd = self.build_command(cwd, args, &command_id, Stdio::piped());
        cmd.kill_on_drop(true);
        let watched = self.watched(&command_id);
        let mut child = cmd.spawn().map_err(GitError::Spawn)?;
        let missing = || GitError::Io(std::io::Error::other("pipe missing"));
        let mut stdin = child.stdin.take().ok_or_else(missing)?;
        let mut stdout = child.stdout.take().ok_or_else(missing)?;
        let mut stderr = child.stderr.take().ok_or_else(missing)?;
        // All at once, or git could wait for a pipe that nobody empties.
        let work = async {
            let write = async {
                // Git may end without reading it all; its exit code tells why.
                let _ = stdin.write_all(input).await;
                drop(stdin);
            };
            let read = async { read_pieces(&mut stdout, on_output.await).await };
            let mut errors = Vec::new();
            let (_, read, _) = tokio::join!(write, read, stderr.read_to_end(&mut errors));
            read.map(|()| errors).map_err(GitError::Io)
        };
        let exit = async {
            let status = child.wait().await.map_err(GitError::Spawn)?;
            watched.exited();
            Ok(status)
        };
        let (status, stderr) = tokio::select! {
            biased; // or another piece could be reported after `cancel`
            () = cancel => {
                stop(&mut child).await;
                watched.exited();
                return Ok(None);
            }
            result = async { tokio::try_join!(exit, work) } => result?,
        };
        watched.end(status.code(), &stderr);
        Ok(Some((status.code(), String::from_utf8_lossy(&stderr).into_owned())))
    }

    /// Raw-byte capture: stdout stays `Vec<u8>` (no UTF-8 decoding), stderr
    /// decodes lossily (diagnostics only, never parsed). For ops where git
    /// emits file content verbatim — blob extraction for external merge
    /// tools (Phase 6 part 6c). Returns `(exit code, stdout,
    /// stderr)`; the caller maps non-zero exits to [`GitError::Failed`].
    pub async fn run_bytes(
        &self,
        cwd: &Path,
        args: &[&str],
    ) -> Result<(Option<i32>, Vec<u8>, String), GitError> {
        let (_, output) = self.answer(cwd, args).await?;
        Ok((output.status.code(), output.stdout, String::from_utf8_lossy(&output.stderr).into_owned()))
    }
}

async fn read_to_end(pipe: Option<impl tokio::io::AsyncRead + Unpin>) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let mut all = Vec::new();
    if let Some(mut pipe) = pipe {
        pipe.read_to_end(&mut all).await?;
    }
    Ok(all)
}

/// A process, and whether it stops when nobody waits for it any more.
struct Running {
    child: Option<tokio::process::Child>,
    stops: bool,
}

impl Drop for Running {
    fn drop(&mut self) {
        // Without an id it has ended by itself.
        let child = self.child.take().filter(|child| self.stops && child.id().is_some());
        let Some(mut child) = child else { return };
        // To end only this process is not enough. The `git` that is found first
        // on Windows is a small program that starts the real one and waits.
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => drop(runtime.spawn(async move { stop(&mut child).await })),
            Err(_) => drop(child.start_kill()),
        }
    }
}

/// Stops git together with the helpers it started (`git-remote-https`,
/// `index-pack`), which would otherwise keep downloading for a while.
async fn stop(child: &mut tokio::process::Child) {
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .await;
    }
    let _ = child.kill().await;
}

/// Reports what `from` has, piece by piece.
async fn read_pieces(
    mut from: impl tokio::io::AsyncRead + Unpin,
    mut on_piece: impl FnMut(&[u8]),
) -> std::io::Result<()> {
    use tokio::io::AsyncReadExt;
    let mut piece = vec![0; 64 * 1024];
    loop {
        let n = from.read(&mut piece).await?;
        if n == 0 {
            return Ok(());
        }
        on_piece(&piece[..n]);
        // While there is always more, nothing else would get a turn: not even
        // the look at whether to stop.
        tokio::task::yield_now().await;
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_failure_is_told_in_the_words_of_git() {
        let told = |code, stderr: &str| GitError::Failed { code, stderr: stderr.into() }.to_string();
        assert_eq!(told(Some(128), "fatal: not a repository\n"), "fatal: not a repository");
        assert_eq!(told(Some(1), " \n"), "git exited with 1");
        assert_eq!(told(None, ""), "git was stopped");
        let cancelled = "error: cancelled\nerror: unable to read askpass response from 'x.exe'\nfatal: no";
        assert_eq!(told(Some(128), cancelled), "error: cancelled\nfatal: no");
    }

    /// Git is often ahead of the reading, so that there is always more.
    #[tokio::test]
    async fn cancelling_is_noticed_after_each_piece() {
        let output = vec![b'x'; 1024 * 1024];
        let (cancel, cancelled) = tokio::sync::oneshot::channel();
        let (mut cancel, mut pieces) = (Some(cancel), 0);
        let read = read_pieces(&output[..], |_| {
            pieces += 1;
            if let Some(cancel) = cancel.take() {
                cancel.send(()).unwrap();
            }
        });
        tokio::select! {
            biased;
            _ = cancelled => {}
            _ = read => {}
        }
        assert_eq!(pieces, 1);
    }

    /// The askpass env contract must reach the spawned child. Uses `cmd`
    /// to echo the GUD_* vars back (CI + dev are both Windows).
    #[tokio::test]
    async fn askpass_env_contract_reaches_child() {
        let cfg = AskpassConfig { bin: PathBuf::from(r"C:\gud\gud-askpass.exe"), socket_port: Some(43123) };
        let exec = GitExecutor::with_bin("cmd").with_askpass(cfg);
        let run = exec
            .run(
                &std::env::temp_dir(),
                &[
                    "/C",
                    "echo AP=%GIT_ASKPASS% PT=%GUD_SOCKET_PORT% S=%GUD_ASKPASS_SESSION_ID% SS=%GUD_ASKPASS_SESSION_ID_SIGN% CID=%GUD_COMMAND_ID%",
                ],
            )
            .await
            .unwrap();
        let out = run.stdout;
        assert!(out.contains("AP=C:\\gud\\gud-askpass.exe"), "GIT_ASKPASS: {out}");
        assert!(out.contains("PT=43123"), "port: {out}");
        // Session ids are uuids; just assert they are present and distinct.
        assert!(out.contains("S=") && !out.contains("S= "), "session: {out}");
        assert!(out.contains("SS="), "sign session: {out}");
        assert!(out.contains("CID="), "command id: {out}");
    }

    /// Without askpass wiring, git gets no askpass contract (cmd leaves
    /// unset `%VAR%` literal, so use `if defined`).
    #[tokio::test]
    async fn no_askpass_means_no_contract_vars() {
        let exec = GitExecutor::with_bin("cmd");
        let run = exec
            .run(&std::env::temp_dir(), &["/C", "if defined GIT_ASKPASS (echo SET) else (echo UNSET)"])
            .await
            .unwrap();
        assert_eq!(run.stdout.trim(), "UNSET");
    }

    /// The sequence-editor env contract must reach the spawned child.
    #[tokio::test]
    async fn sequence_editor_env_contract_reaches_child() {
        let cfg = SequenceEditorConfig {
            bin: PathBuf::from(r"C:\gud\gud-seqeditor.exe"),
            socket_port: Some(43124),
        };
        let exec = GitExecutor::with_bin("cmd").with_sequence_editor(cfg);
        let run = exec
            .run(
                &std::env::temp_dir(),
                &["/C", "echo SE=%GIT_SEQUENCE_EDITOR% PT=%GUD_SOCKET_PORT% CID=%GUD_COMMAND_ID%"],
            )
            .await
            .unwrap();
        let out = run.stdout;
        assert!(out.contains("SE=\"C:\\gud\\gud-seqeditor.exe\""), "GIT_SEQUENCE_EDITOR: {out}");
        assert!(out.contains("PT=43124"), "port: {out}");
        assert!(out.contains("CID="), "command id: {out}");
    }

    /// Windows: git runs the editor through sh, which eats unquoted
    /// backslashes — the path is always double-quoted there.
    #[test]
    fn editor_command_is_quoted_for_the_shell() {
        assert_eq!(
            quote_editor_command(Path::new(r"C:\gud\gud-seqeditor.exe")),
            r#""C:\gud\gud-seqeditor.exe""#
        );
        assert_eq!(
            quote_editor_command(Path::new(r"C:\Program Files\gud\gud-seqeditor.exe")),
            r#""C:\Program Files\gud\gud-seqeditor.exe""#
        );
    }

    /// Without sequence-editor wiring, git gets no GIT_SEQUENCE_EDITOR.
    #[tokio::test]
    async fn no_sequence_editor_means_no_var() {
        // The child inherits the parent env; when the parent already has the
        // var set (dev shells, probe leftovers), inheritance — not the
        // executor — makes it "defined", so the contract is untestable.
        if std::env::var_os("GIT_SEQUENCE_EDITOR").is_some() {
            eprintln!("skipping: GIT_SEQUENCE_EDITOR already set in parent env");
            return;
        }
        let exec = GitExecutor::with_bin("cmd");
        let run = exec
            .run(
                &std::env::temp_dir(),
                &["/C", "if defined GIT_SEQUENCE_EDITOR (echo SET) else (echo UNSET)"],
            )
            .await
            .unwrap();
        assert_eq!(run.stdout.trim(), "UNSET");
    }

    /// Caller env overrides reach the child (applied after the built-in
    /// contract). The rebase tests pin GIT_EDITOR=true this way.
    #[tokio::test]
    async fn with_env_overrides_reach_child() {
        let exec = GitExecutor::with_bin("cmd").with_env("GIT_EDITOR", "true");
        let run = exec.run(&std::env::temp_dir(), &["/C", "echo ED=%GIT_EDITOR%"]).await.unwrap();
        assert_eq!(run.stdout.trim(), "ED=true");
    }

    /// The commit-message editor env contract must reach the spawned
    /// child.
    #[tokio::test]
    async fn editor_env_contract_reaches_child() {
        let cfg = EditorConfig { bin: PathBuf::from(r"C:\gud\gud-editor.exe"), socket_port: Some(43125) };
        let exec = GitExecutor::with_bin("cmd").with_editor(cfg);
        let run = exec
            .run(
                &std::env::temp_dir(),
                &["/C", "echo ED=%GIT_EDITOR% PT=%GUD_SOCKET_PORT% CID=%GUD_COMMAND_ID%"],
            )
            .await
            .unwrap();
        let out = run.stdout;
        assert!(out.contains("ED=\"C:\\gud\\gud-editor.exe\""), "GIT_EDITOR: {out}");
        assert!(out.contains("PT=43125"), "port: {out}");
        assert!(out.contains("CID="), "command id: {out}");
    }

    /// Without editor wiring, git gets no GIT_EDITOR from the executor.
    #[tokio::test]
    async fn no_editor_means_no_var() {
        // Same ambient-env caveat as `no_sequence_editor_means_no_var`:
        // dev shells carry GIT_EDITOR, so inheritance — not the executor
        // — would make it "defined".
        if std::env::var_os("GIT_EDITOR").is_some() {
            eprintln!("skipping: GIT_EDITOR already set in parent env");
            return;
        }
        let exec = GitExecutor::with_bin("cmd");
        let run = exec
            .run(&std::env::temp_dir(), &["/C", "if defined GIT_EDITOR (echo SET) else (echo UNSET)"])
            .await
            .unwrap();
        assert_eq!(run.stdout.trim(), "UNSET");
    }

    /// Files where Git for Windows has them.
    #[cfg(windows)]
    fn installed(root: &Path, systems: &[&str]) -> PathBuf {
        for system in systems {
            std::fs::create_dir_all(root.join(system).join("libexec/git-core")).unwrap();
            std::fs::create_dir_all(root.join(system).join("bin")).unwrap();
            std::fs::write(root.join(system).join("bin").join("git.exe"), "").unwrap();
        }
        std::fs::create_dir_all(root.join("cmd")).unwrap();
        for name in ["git.exe", "git.cmd", "other.exe"] {
            std::fs::write(root.join("cmd").join(name), "").unwrap();
        }
        root.join("cmd").join("git.exe")
    }

    #[cfg(windows)]
    #[test]
    fn only_the_wrapper_of_git_for_windows_is_passed_by() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path();
        let plain = |bin: &Path| GitExecutor::with_bin(bin).plain().bin().to_path_buf();
        let one = installed(&root.join("one"), &["mingw64"]);
        let real = root.join("one").join("mingw64").join("bin").join("git.exe");
        assert_eq!(plain(&one), real);
        assert_eq!(plain(&real), real);
        let console = |bin: &Path| GitExecutor::with_bin(bin).plain().is_plain;
        assert!(console(&one) && console(&real));

        // Whatever somebody else has made sets up something.
        for other in ["git.cmd", "other.exe"] {
            let other = one.with_file_name(other);
            assert_eq!(plain(&other), other);
            assert!(!console(&other));
        }
        let shims = root.join("one").join("shims");
        std::fs::create_dir(&shims).unwrap();
        std::fs::write(shims.join("git.exe"), "").unwrap();
        assert_eq!(plain(&shims.join("git.exe")), shims.join("git.exe"));
        assert_eq!(plain(Path::new("git")), Path::new("git"));
        let two = installed(&root.join("two"), &["mingw64", "clangarm64"]);
        assert_eq!(plain(&two), two, "nobody knows which");
    }

    /// What was found is not kept: an update takes it away or brings another.
    #[cfg(windows)]
    #[test]
    fn an_update_of_git_counts_at_once() {
        let tmp = tempfile::TempDir::new().unwrap();
        let exec = GitExecutor::with_bin(installed(tmp.path(), &["mingw64"]));
        let real = |system: &str| tmp.path().join(system).join("bin").join("git.exe");
        assert_eq!(exec.plain().bin(), real("mingw64"));
        std::fs::remove_file(real("mingw64")).unwrap();
        assert_eq!(exec.plain().bin(), exec.bin(), "it is gone");
        installed(tmp.path(), &["clangarm64"]);
        assert_eq!(exec.plain().bin(), real("clangarm64"));
    }

    #[cfg(windows)]
    #[test]
    fn who_names_the_parts_of_git_gets_those() {
        let exec = GitExecutor::system();
        if std::env::var_os("GIT_EXEC_PATH").is_some() {
            assert!(!exec.plain().is_plain);
            return;
        }
        assert!(exec.plain().is_plain, "{:?}", exec.bin());
        assert!(!exec.with_env("GIT_EXEC_PATH", "C:/other").plain().is_plain);
        // The same where the whole program was started with it.
        let name = "executor::tests::who_names_the_parts_of_git_gets_those";
        let mut again = std::process::Command::new(std::env::current_exe().unwrap());
        let ended = again.args([name, "--exact"]).env("GIT_EXEC_PATH", "C:/other").output().unwrap();
        let said = String::from_utf8_lossy(&ended.stdout);
        assert!(ended.status.success() && said.contains("1 passed"), "{said}");
    }

    /// `run_bytes` keeps stdout verbatim (blob extraction): bytes
    /// that are not valid UTF-8 survive untouched, and the exit code is
    /// reported rather than erroring. Fixture avoids a leading UTF-16 BOM
    /// (FF FE): probe-verified, cmd's `type` mangles BOM-prefixed files —
    /// irrelevant in production (git cat-file, the real blob source, is
    /// byte-safe) but a fixture trap.
    #[tokio::test]
    async fn run_bytes_preserves_raw_stdout() {
        let dir = std::env::temp_dir().join(format!("gud-runbytes-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let blob = dir.join("blob.bin");
        let raw: Vec<u8> = vec![0x41, 0xFF, 0xFE, 0x00, 0xC3, 0x28, 0x0D, 0x0A];
        std::fs::write(&blob, &raw).unwrap();
        let exec = GitExecutor::with_bin("cmd");
        let (code, out, _err) = exec.run_bytes(&dir, &["/C", "type", "blob.bin"]).await.unwrap();
        assert_eq!(code, Some(0));
        assert_eq!(out, raw, "stdout bytes must round-trip verbatim");
        let (code, _out, err) = exec.run_bytes(&dir, &["/C", "exit", "3"]).await.unwrap();
        assert_eq!(code, Some(3));
        assert!(err.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }
    /// `cmd` waits for `ping` as the first `git` on Windows waits for the real
    /// one. The file cannot be deleted while one of them has it open.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_read_ends_when_nobody_waits_for_it_and_all_else_goes_on() {
        let dir = tempfile::TempDir::new().unwrap();
        let exec = GitExecutor::with_bin("cmd");
        for (exec, seconds, file) in [(exec.for_reading(), "60", "read.txt"), (exec, "4", "write.txt")] {
            let file = dir.path().join(file);
            let name = file.file_name().unwrap().to_str().unwrap().to_owned();
            let args = ["/C", "ping", "-n", seconds, "127.0.0.1", ">", name.as_str()];
            let run = exec.run(dir.path(), &args);
            let is_dropped = tokio::time::timeout(std::time::Duration::from_millis(700), run).await.is_err();
            assert!(is_dropped && file.exists(), "it runs");
            let start = std::time::Instant::now();
            while std::fs::remove_file(&file).is_err() {
                assert!(start.elapsed().as_secs() < 20, "{name} is still written");
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            // Four pings take three seconds, one of which may have passed.
            let went_on = start.elapsed().as_millis() > 1500;
            assert_eq!(went_on, name == "write.txt", "{name} {:?}", start.elapsed());
        }
    }
}
