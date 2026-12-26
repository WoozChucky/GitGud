//! gud-terminal — embedded PTY terminal sessions (pure crate, UI-agnostic).
//!
//! Wraps portable-pty (ConPTY on Windows, forkpty/openpty elsewhere):
//! spawns a shell in a PTY, streams its output on a reader thread, and
//! exposes blocking-with-timeout reads so UI code can drive it without an
//! async runtime. Output is raw bytes — a multi-byte UTF-8 character can
//! split across chunks, so consumers must accumulate bytes, never assume
//! text boundaries.
//!
//! Windows/ConPTY quirks (handled here, not by consumers):
//!
//! 1. Startup: portable-pty 0.9.0 creates ConPTY with
//!    `PSEUDOCONSOLE_INHERIT_CURSOR`, and ConPTY then sends a
//!    cursor-position query (`ESC[6n`) at session start and blocks the
//!    child process until the host answers with a position report. The
//!    reader thread answers `ESC[1;1R` on Windows and takes the query out
//!    of the output: a terminal that saw it would answer again, and the
//!    shell reads that answer as a key. Later queries come from programs
//!    and are passed on. Upstream: wezterm#6783; same fix as
//!    turborepo#11816 / nx#38178.
//! 2. Teardown: ConPTY keeps the output pipe open after the child exits,
//!    so pipe EOF is not an exit signal on Windows. A waiter thread waits
//!    for the child; once it is gone the waiter releases the writer and
//!    the master (in that order, per Microsoft's teardown guidance).
//!    Releasing the master runs `ClosePseudoConsole`, which flushes and
//!    closes the pipe — that is what unblocks the reader. It is dropped on
//!    a background thread because `ClosePseudoConsole` can block on a full
//!    pipe (microsoft/terminal#17716). The pipe empties as the consumer
//!    reads, or by itself after `kill`, which gives up all output.
//! 3. Input: ConPTY can forget to tell the program about it, so that Enter does
//!    nothing until the next key. A fourth thread makes it look again shortly
//!    after the last input, see `wake`.

mod launch;
mod open;
mod programs;
mod stream;
#[cfg(windows)]
mod wake;
pub use launch::{launch, open_in_editor, open_terminal};
pub use open::{open_folder, open_url, web_address};
pub use programs::have_programs;

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, TryLockError};
use std::thread;
use std::time::Duration;

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

use stream::Queue;

/// One unit of output from [`PtySession::recv`].
#[derive(Debug)]
pub enum Output {
    /// Raw PTY bytes, at most 64 KiB. May split a multi-byte UTF-8 sequence
    /// across calls; accumulate and let the terminal emulator do the decoding.
    Data(Vec<u8>),
    /// The shell process exited. All buffered output is delivered before
    /// this, and once seen it is sticky: every later `recv` returns `Eof`
    /// again.
    Eof,
}

/// How to start a session.
pub struct SpawnOpts {
    pub cols: u16,
    pub rows: u16,
    /// Working directory for the shell; `None` → inherit the app's cwd.
    pub cwd: Option<PathBuf>,
    /// Program to run; `None` or blank → [`default_shell`].
    pub shell: Option<String>,
    /// Arguments for the program (interactive shells: empty).
    pub args: Vec<String>,
}

impl Default for SpawnOpts {
    fn default() -> Self {
        Self { cols: 80, rows: 24, cwd: None, shell: None, args: Vec::new() }
    }
}

/// Lock helper: `?` on `Mutex::lock()` would need `MutexGuard<T>: Send`
/// (i.e. `T: Send + Sync`) for the `PoisonError` → `anyhow` conversion,
/// which our `dyn MasterPty`/`dyn Write + Send` payloads don't satisfy.
/// Mapping to `anyhow!` sidesteps that; poisoning is effectively
/// unreachable (no panicking code runs while holding these locks).
fn locked<T>(m: &Mutex<T>) -> anyhow::Result<std::sync::MutexGuard<'_, T>> {
    m.lock().map_err(|e| anyhow::anyhow!("terminal mutex poisoned: {e}"))
}

/// The end of the pipe that input is written to, until the shell has exited.
type Writer = Arc<Mutex<Option<Box<dyn Write + Send>>>>;

struct Inner {
    /// `Some` while the session lives; the waiter thread `take`s it once the
    /// shell exits so the PTY backend can tear down (see module docs).
    master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>,
    /// Same take-on-exit pattern as `master`. The reader thread answers
    /// ConPTY's startup cursor-position query through it while it is `Some`.
    writer: Writer,
    #[cfg(windows)]
    wake: Arc<wake::Wake>,
    output: Arc<Queue>,
    // `spawn_command` hands back `Box<dyn Child + Send + Sync>`; the Arc is
    // shared with the waiter thread, the plain Mutex with `kill`. Bounds
    // keep `Arc<Inner>` Send+Sync so the emitter thread can block on `recv`
    // while commands write/resize.
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    pid: Option<u32>,
    /// Set by the waiter before the output ends; `None` inside when the
    /// system did not say.
    exit: Arc<OnceLock<Option<u32>>>,
}

/// A live PTY session. `recv`/`send`/`resize`/`kill` are thread-safe; the
/// owning app normally keeps sessions behind an `Arc` (map value) so an
/// emitter thread can block on `recv` while commands write/resize.
pub struct PtySession {
    inner: Arc<Inner>,
}

impl PtySession {
    /// Spawn a shell (or `opts.shell`) in a new PTY. Wires the reader and
    /// writer up front — `try_clone_reader`/`take_writer` are once-only.
    pub fn spawn(opts: SpawnOpts) -> anyhow::Result<Self> {
        let pty_system = native_pty_system();
        let pair = pty_system.openpty(PtySize {
            rows: opts.rows,
            cols: opts.cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;
        let shell = match opts.shell.filter(|shell| !shell.trim().is_empty()) {
            Some(s) => s,
            None => default_shell().ok_or_else(|| {
                anyhow::anyhow!("no default shell found (set SHELL/ComSpec, or pass SpawnOpts::shell)")
            })?,
        };
        let mut cmd = CommandBuilder::new(&shell);
        for arg in &opts.args {
            cmd.arg(arg);
        }
        if let Some(cwd) = &opts.cwd {
            cmd.cwd(cwd);
        }
        let child = pair.slave.spawn_command(cmd)?;
        let pid = child.process_id();
        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;

        let output = Arc::new(Queue::default());
        let exit = Arc::new(OnceLock::new());
        let child = Arc::new(Mutex::new(child));
        let master_slot = Arc::new(Mutex::new(Some(pair.master)));
        let writer_slot = Arc::new(Mutex::new(Some(writer)));
        #[cfg(windows)]
        let wake = Arc::new(wake::Wake::default());
        let inner = Arc::new(Inner {
            master: Arc::clone(&master_slot),
            writer: Arc::clone(&writer_slot),
            #[cfg(windows)]
            wake: Arc::clone(&wake),
            output: Arc::clone(&output),
            child: Arc::clone(&child),
            pid,
            exit: Arc::clone(&exit),
        });

        // Reader thread: pumps PTY output into the queue. It does not
        // decide when the session ends (on Windows the pipe stays open past
        // child exit — the waiter thread ends it); it just reports whatever
        // the pipe gives: data, then EOF/error once the backend tears down.
        #[cfg(windows)]
        let (writer_for_answer, wake_for_output) = (Arc::clone(&writer_slot), Arc::clone(&wake));
        thread::spawn(move || {
            let mut buf = vec![0u8; stream::PIECE];
            #[cfg(windows)]
            let (mut question, mut listener) = (stream::Question::default(), wake::Listener::default());
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                #[cfg(windows)]
                {
                    let (passed_on, asked) = question.take(&buf[..n]);
                    if asked {
                        // Best effort: if the writer is already released the
                        // session is dying anyway.
                        if let Ok(mut slot) = locked(&writer_for_answer) {
                            if let Some(w) = slot.as_mut() {
                                let _ = w.write_all(b"\x1b[1;1R");
                            }
                        }
                    }
                    wake_for_output.set_wanted(listener.take(&passed_on));
                    output.push(&passed_on);
                }
                #[cfg(not(windows))]
                output.push(&buf[..n]);
            }
            #[cfg(windows)]
            output.push(question.rest());
            // Natural EOF on Unix, backend teardown on Windows: the stream
            // is over, so tell the consumer to finish and drop the session.
            output.end();
        });

        #[cfg(windows)]
        {
            let (wake, writer) = (Arc::clone(&wake), Arc::clone(&writer_slot));
            thread::spawn(move || wake_the_program(&wake, &writer));
        }

        // Waiter thread: owns session teardown. It never holds the child
        // lock while it could block, so `kill` stays available — and once
        // the shell is gone releases the writer, then the master (documented
        // order: input side first, then the console handle). Releasing the
        // master is what ends the session on Windows (see module docs,
        // quirk 2).
        thread::spawn(move || {
            let _ = exit.set(wait_for_exit(&child));
            #[cfg(windows)]
            wake.end();
            release(writer_slot);
            if let Ok(mut slot) = locked(&master_slot) {
                if let Some(master) = slot.take() {
                    // Background: ClosePseudoConsole can block on a full
                    // pipe until the consumer has read what is in it.
                    thread::spawn(move || drop(master));
                }
            }
        });

        Ok(Self { inner })
    }

    /// Blocking read with a timeout. `None` = nothing arrived within
    /// `timeout`, or before [`PtySession::interrupt`] (session still
    /// running). `Some(Data)` / `Some(Eof)` as documented on [`Output`].
    pub fn recv(&self, timeout: Duration) -> Option<Output> {
        self.inner.output.pop(timeout)
    }

    /// Makes a `recv` that waits on another thread return at once, or the
    /// next one if none does. Output is not affected.
    pub fn interrupt(&self) {
        self.inner.output.interrupt();
    }

    /// Write input bytes to the PTY (keyboard input from the UI). The
    /// shell echoes it back through `recv` — never echo client-side.
    /// Errors once the shell exited and the waiter released the writer;
    /// input typed in that gap is lost either way. Blocks while the program
    /// does not take its input, so never call it where that would hurt.
    /// Characters and escape sequences have to be whole: something else can be
    /// sent after `data` (see module docs, quirk 3).
    pub fn send(&self, data: &[u8]) -> anyhow::Result<()> {
        let mut slot = locked(&self.inner.writer)?;
        let Some(writer) = slot.as_mut() else { anyhow::bail!("terminal session is closing") };
        #[cfg(windows)]
        self.inner.wake.before(data);
        writer.write_all(data)?;
        #[cfg(windows)]
        self.inner.wake.after(data);
        Ok(())
    }

    /// Resize the PTY (call when the terminal viewport changes). A no-op
    /// once the session is tearing down (master released).
    pub fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        let slot = locked(&self.inner.master)?;
        if let Some(master) = slot.as_ref() {
            master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;
        }
        Ok(())
    }

    /// Terminate the shell; what else runs in its console ends with it. Output
    /// that was not read yet is given up, so that the session ends even when
    /// nobody reads. `Eof` follows once the console is closed.
    pub fn kill(&self) -> anyhow::Result<()> {
        self.inner.output.give_up();
        locked(&self.inner.child)?.kill()?;
        Ok(())
    }

    /// How the shell ended. Known when `recv` has returned `Eof`, unless the
    /// system did not say; `None` while it runs.
    pub fn exit_code(&self) -> Option<u32> {
        self.inner.exit.get().copied().flatten()
    }

    /// OS process id of the shell (portable-pty reports it as an Option).
    pub fn pid(&self) -> Option<u32> {
        self.inner.pid
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        // Best effort: never leak a shell process. The waiter thread then
        // notices the exit and releases the PTY handles. Errors (e.g. the
        // shell already exited) are fine — we are on the way out anyway.
        let _ = self.kill();
    }
}

/// Waits until the shell has ended and returns its exit code.
#[cfg(windows)]
fn wait_for_exit(child: &Mutex<Box<dyn Child + Send + Sync>>) -> Option<u32> {
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    let handle = child.lock().ok()?.as_raw_handle()?;
    let mut code = 0;
    // SAFETY: the caller's reference keeps the child, which owns the handle,
    // until this returns. Waiting needs no lock, so `kill` stays available.
    let known = unsafe {
        WaitForSingleObject(handle.cast(), INFINITE) == WAIT_OBJECT_0
            && GetExitCodeProcess(handle.cast(), &mut code) != 0
    };
    known.then_some(code)
}

/// Waits until the shell has ended and returns its exit code.
#[cfg(not(windows))]
fn wait_for_exit(child: &Mutex<Box<dyn Child + Send + Sync>>) -> Option<u32> {
    loop {
        match child.lock().ok()?.try_wait() {
            Ok(Some(status)) => return Some(status.exit_code()),
            Ok(None) => {} // still running
            Err(_) => return None,
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Sends what makes the console look for input again, until the shell is gone.
#[cfg(windows)]
fn wake_the_program(wake: &wake::Wake, writer: &Mutex<Option<Box<dyn Write + Send>>>) {
    while wake.wait() {
        // Together, so that nothing is sent in the middle of input or behind
        // what came just now.
        let Ok(mut slot) = locked(writer) else { return };
        let Some(writer) = slot.as_mut() else { return };
        if wake.take().is_some_and(|report| writer.write_all(report).is_err()) {
            return;
        }
    }
}

/// Closes the input side. When `send` is stuck in it, because the program
/// did not take its input, only closing the console frees it: then the
/// writer is dropped as soon as that has happened.
fn release(writer: Writer) {
    match writer.try_lock() {
        Ok(mut slot) => return drop(slot.take()),
        Err(TryLockError::Poisoned(_)) => return,
        Err(TryLockError::WouldBlock) => {}
    }
    thread::spawn(move || {
        if let Ok(mut slot) = locked(&writer) {
            drop(slot.take());
        }
    });
}

/// Best-effort "the user's default shell" to spawn in a PTY.
///
/// Windows has no single OS-level default-shell setting, so we combine two
/// signals, in order of trust:
///
/// 1. **Windows Terminal's `defaultProfile`** — the closest thing to an
///    authoritative user choice (Windows Terminal is the default terminal
///    application on Windows 11). The well-known anchor GUIDs (Windows
///    PowerShell / PowerShell 7 / Command Prompt) map to their shell; the
///    mapping is only trusted if that program is actually resolvable.
/// 2. **Installed-shell detection** — PowerShell 7 (`pwsh.exe`) > Windows
///    PowerShell (`powershell.exe`) > `%ComSpec%` (cmd.exe), each only if
///    actually found.
///
/// Dynamic WT profiles (WSL, Git Bash, custom) carry per-machine GUIDs that
/// a static map can't resolve, so they fall through to (2). This is a
/// *default*, not a user choice: for the user's explicit pick see
/// [`shell_candidates`] (settings UI shell picker).
/// [`SpawnOpts::shell`] overrides this entirely.
///
/// Unix: `$SHELL`, else `/bin/sh`.
pub fn default_shell() -> Option<String> {
    #[cfg(windows)]
    {
        windows_default_shell()
    }
    #[cfg(not(windows))]
    {
        std::env::var("SHELL").ok().or_else(|| Some("/bin/sh".to_string()))
    }
}

/// Windows shell selection: Windows Terminal's default profile first, then
/// installed-shell detection, then `%ComSpec%`. See [`default_shell`].
#[cfg(windows)]
fn windows_default_shell() -> Option<String> {
    if let Some(s) = windows_terminal_default_shell() {
        return Some(s);
    }
    // Prefer modern PowerShell when no WT signal; bare names are fine because
    // we only return them after confirming they are on PATH (and portable-pty
    // resolves via the OS, which also searches PATH).
    for cand in ["pwsh.exe", "powershell.exe"] {
        if on_path(cand) {
            return Some(cand.to_string());
        }
    }
    std::env::var("ComSpec").ok().or_else(|| Some("cmd.exe".to_string()))
}

/// Well-known Windows Terminal profile GUIDs (stable Microsoft anchors).
/// Dynamic profiles (WSL distros, Git Bash, custom) get per-machine GUIDs we
/// cannot know, so they are intentionally absent. Pure constants, so the
/// mapping stays unit-testable on every platform.
const WT_GUID_WINDOWS_POWERSHELL: &str = "61c54bbd-c2c6-5271-96e7-009a87ff44bf";
const WT_GUID_POWERSHELL_CORE: &str = "574e775e-4f2a-5b96-ac1e-a2962a402336";
const WT_GUID_COMMAND_PROMPT: &str = "0caa0dad-35be-5f56-a8ff-afceeeaa6101";

/// Map a Windows Terminal `defaultProfile` GUID to a shell program name.
/// Case-insensitive; tolerates surrounding `{}`. `None` = unknown/dynamic
/// profile (caller falls back to installed-shell detection).
fn wt_guid_to_shell(guid: &str) -> Option<&'static str> {
    let g = guid.trim().trim_start_matches('{').trim_end_matches('}').trim().to_ascii_lowercase();
    if g == WT_GUID_WINDOWS_POWERSHELL {
        Some("powershell.exe")
    } else if g == WT_GUID_POWERSHELL_CORE {
        Some("pwsh.exe")
    } else if g == WT_GUID_COMMAND_PROMPT {
        Some("cmd.exe")
    } else {
        None
    }
}

/// Strip `//` line and `/* */` block comments from JSONC (Windows Terminal
/// tolerates comments in its settings.json). String-aware: a `//` or `/*`
/// inside a JSON string literal — e.g. a URL or `C:\path` — is preserved.
fn strip_json_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut chars = src.chars().peekable();
    let mut in_string = false;
    let mut escaped = false; // previous char was a backslash inside a string
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                // Line comment: drop through the newline (keep it).
                for nc in chars.by_ref() {
                    if nc == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                // Block comment: drop through the closing `*/`.
                chars.next();
                let mut prev = '\0';
                for nc in chars.by_ref() {
                    if prev == '*' && nc == '/' {
                        break;
                    }
                    prev = nc;
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Extract the `defaultProfile` GUID (no braces, lowercased) from a Windows
/// Terminal settings.json string. `None` if absent or unparseable.
fn wt_default_profile_guid(settings_json: &str) -> Option<String> {
    let cleaned = strip_json_comments(settings_json);
    let v: serde_json::Value = serde_json::from_str(&cleaned).ok()?;
    let guid = v.get("defaultProfile")?.as_str()?;
    Some(guid.trim().trim_start_matches('{').trim_end_matches('}').trim().to_ascii_lowercase())
}

/// Candidate Windows Terminal settings.json locations: packaged stable,
/// packaged preview, then unpackaged (scoop/choco). First readable file whose
/// `defaultProfile` maps to a known, resolvable shell wins.
#[cfg(windows)]
fn windows_terminal_default_shell() -> Option<String> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    let local = std::path::Path::new(&local);
    let candidates = [
        local.join(r"Packages\Microsoft.WindowsTerminal_8wekyb3d8bbwe\LocalState\settings.json"),
        local.join(r"Packages\Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe\LocalState\settings.json"),
        local.join(r"Microsoft\Windows Terminal\settings.json"),
    ];
    for path in candidates {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Some(guid) = wt_default_profile_guid(&text) else {
            continue;
        };
        // Trust the mapping only if that program actually resolves.
        if let Some(shell) = wt_guid_to_shell(&guid) {
            if on_path(shell) {
                return Some(shell.to_string());
            }
        }
    }
    None
}

/// Is `exe` resolvable? Bare names are checked against PATH (we spawn by
/// bare name, so they must be); anything with a path separator is checked
/// as a direct file. Portable: Windows env vars are case-insensitive, so
/// both `PATH`/`Path` spellings work; Unix only has `PATH`.
///
/// Public because the app's "open in external editor" action reuses
/// this check instead of duplicating it.
pub fn on_path(exe: &str) -> bool {
    let p = std::path::Path::new(exe);
    if p.is_absolute() || exe.contains('/') || exe.contains('\\') {
        return p.is_file();
    }
    let Some(path_var) = std::env::var_os("PATH").or_else(|| std::env::var_os("Path")) else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| dir.join(exe).is_file())
}

/// One shell the settings-UI picker can offer. `program` is fed
/// verbatim to [`SpawnOpts::shell`]; `on_path` tells the picker whether a
/// bare-name spawn is expected to work (custom entries entered by hand are
/// the frontend's business, not ours).
#[derive(Debug, Clone, serde::Serialize)]
pub struct ShellCandidate {
    /// Human-readable picker label.
    pub label: String,
    /// Program to spawn (bare name or absolute path).
    pub program: String,
    /// Whether `program` resolves right now.
    pub on_path: bool,
}

/// Shells to offer in the settings-UI picker. Windows: the three installed
/// shell anchors, each PATH-checked. The Windows Terminal default profile
/// is deliberately NOT a candidate — "Auto" (store `None`) resolves to it
/// via [`default_shell`], so listing it would duplicate. Unix: `$SHELL`,
/// then the classic interpreters where present.
pub fn shell_candidates() -> Vec<ShellCandidate> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        for (label, program) in [
            ("Windows PowerShell", "powershell.exe"),
            ("PowerShell 7", "pwsh.exe"),
            ("Command Prompt", "cmd.exe"),
        ] {
            out.push(ShellCandidate {
                label: label.to_string(),
                program: program.to_string(),
                on_path: on_path(program),
            });
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(sh) = std::env::var("SHELL") {
            if !sh.is_empty() {
                let ok = on_path(&sh);
                out.push(ShellCandidate { label: sh.clone(), program: sh, on_path: ok });
            }
        }
        // Absolute paths: on_path already checks the file itself.
        for (label, program) in
            [("Almquist shell", "/bin/sh"), ("Z shell", "/bin/zsh"), ("Bash", "/bin/bash")]
        {
            let ok = on_path(program);
            if ok {
                out.push(ShellCandidate {
                    label: label.to_string(),
                    program: program.to_string(),
                    on_path: ok,
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_shell_is_some() {
        assert!(default_shell().is_some(), "COMSPEC/SHELL should exist");
    }

    #[test]
    fn spawn_opts_defaults_are_sane() {
        let o = SpawnOpts::default();
        assert_eq!((o.cols, o.rows), (80, 24));
        assert!(o.cwd.is_none());
        assert!(o.shell.is_none());
        assert!(o.args.is_empty());
    }

    #[test]
    fn shell_candidates_offer_installed_anchors() {
        let c = shell_candidates();
        assert!(!c.is_empty(), "at least one shell should be offered");
        #[cfg(windows)]
        {
            // SystemRoot is always on PATH, so cmd.exe must be offered and
            // marked resolvable; the PowerShell anchors are always listed
            // (on_path may legitimately be false on a bare machine).
            let cmd = c.iter().find(|x| x.program == "cmd.exe");
            assert!(cmd.is_some(), "cmd.exe candidate missing");
            assert!(cmd.unwrap().on_path);
            assert!(c.iter().any(|x| x.program == "powershell.exe"));
            assert!(c.iter().any(|x| x.program == "pwsh.exe"));
        }
    }

    #[test]
    fn wt_guid_maps_known_anchors() {
        assert_eq!(wt_guid_to_shell("{61c54bbd-c2c6-5271-96e7-009a87ff44bf}"), Some("powershell.exe"));
        assert_eq!(wt_guid_to_shell("{574e775e-4f2a-5b96-ac1e-a2962a402336}"), Some("pwsh.exe"));
        assert_eq!(wt_guid_to_shell("{0caa0dad-35be-5f56-a8ff-afceeeaa6101}"), Some("cmd.exe"));
    }

    #[test]
    fn wt_guid_is_case_and_brace_tolerant() {
        assert_eq!(wt_guid_to_shell("  {61C54BBD-C2C6-5271-96E7-009A87FF44BF}  "), Some("powershell.exe"));
        // Bare (no braces) also works.
        assert_eq!(wt_guid_to_shell("574e775e-4f2a-5b96-ac1e-a2962a402336"), Some("pwsh.exe"));
    }

    #[test]
    fn wt_guid_unknown_returns_none() {
        // A dynamic WSL / custom profile GUID we don't know.
        assert_eq!(wt_guid_to_shell("{2ece5bfe-50ed-5f3a-ab87-5cd4baafed2b}"), None);
        assert_eq!(wt_guid_to_shell(""), None);
    }

    #[test]
    fn strip_comments_line_and_block() {
        let src = "{\n// line comment\n\"a\": 1, /* inline */ \"b\": 2\n}";
        let out = strip_json_comments(src);
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        assert_eq!(v["a"], 1);
        assert_eq!(v["b"], 2);
    }

    #[test]
    fn strip_comments_preserves_string_content() {
        // `//` and `/*` inside a string literal must survive (URLs, paths).
        let src = "{\"u\": \"http://example.com/a//b\", \"p\": \"C:\\\\x/*y*/z\"}";
        let out = strip_json_comments(src);
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        assert_eq!(v["u"], "http://example.com/a//b");
        assert_eq!(v["p"], "C:\\x/*y*/z");
    }

    #[test]
    fn strip_comments_handles_escaped_quote() {
        // An escaped quote inside a string must not end the string early.
        let src = "{\"q\": \"say \\\"hi\\\" // not a comment\"}";
        let out = strip_json_comments(src);
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        assert_eq!(v["q"], "say \"hi\" // not a comment");
    }

    #[test]
    fn wt_default_profile_guid_parses() {
        let src = r#"// comment first
{
  "$schema": "x",
  "defaultProfile": "{61C54BBD-C2C6-5271-96E7-009A87FF44BF}", /* trailing */
  "profiles": []
}"#;
        assert_eq!(wt_default_profile_guid(src).as_deref(), Some("61c54bbd-c2c6-5271-96e7-009a87ff44bf"));
        // Absent key / garbage → None.
        assert_eq!(wt_default_profile_guid("{\"profiles\":[]}").as_deref(), None);
        assert_eq!(wt_default_profile_guid("not json").as_deref(), None);
    }

    #[cfg(windows)]
    #[test]
    fn cmd_is_on_path() {
        // System32 is always on PATH, so cmd.exe must resolve.
        assert!(on_path("cmd.exe"), "cmd.exe should be on PATH");
        assert!(on_path("powershell.exe"), "powershell.exe should be on PATH");
        assert!(!on_path("definitely-not-a-real-shell.exe"));
    }
}
