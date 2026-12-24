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
//!    reader thread answers `ESC[1;1R` once on Windows, so headless
//!    consumers (tests, daemons) work without a terminal emulator
//!    present. It keeps that query to itself: a terminal emulator would
//!    answer again, and ConPTY then swallows the first key. Upstream: wezterm#6783; same fix as turborepo#11816 /
//!    nx#38178.
//! 2. Teardown: ConPTY keeps the output pipe open after the child exits,
//!    so pipe EOF is not an exit signal on Windows. A waiter thread polls
//!    the child handle; once it is gone the waiter releases the writer and
//!    the master (in that order, per Microsoft's teardown guidance).
//!    Releasing the master runs `ClosePseudoConsole`, which flushes and
//!    closes the pipe — that is what unblocks the reader. It is dropped on
//!    a background thread because `ClosePseudoConsole` can block on a full
//!    pipe (microsoft/terminal#17716); the reader is draining, so it won't.

mod launch;
mod open;
pub use launch::{launch, open_in_editor, open_terminal};
pub use open::{open_folder, open_url};

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

/// Takes the first cursor-position query out of the output, also when it is
/// split across reads. Later ones are the shell's and are not touched.
#[cfg(windows)]
#[derive(Default)]
struct CursorQuery {
    /// The end of the last read, when it could be the start of the query.
    held: Vec<u8>,
    answered: bool,
}

#[cfg(windows)]
impl CursorQuery {
    const TEXT: &'static [u8] = b"\x1b[6n";

    /// What to pass on of `data`. Calls `answer` when the query is complete.
    fn take_from(&mut self, data: Vec<u8>, answer: impl FnOnce()) -> Vec<u8> {
        if self.answered {
            return data;
        }
        let mut data = [std::mem::take(&mut self.held), data].concat();
        let length = Self::TEXT.len();
        if let Some(at) = data.windows(length).position(|part| part == Self::TEXT) {
            self.answered = true;
            data.drain(at..at + length);
            answer();
        } else if let Some(part) = (1..length).rev().find(|&part| data.ends_with(&Self::TEXT[..part])) {
            self.held = data.split_off(data.len() - part);
        }
        data
    }
}

/// One unit of output from [`PtySession::recv`].
#[derive(Debug)]
pub enum Output {
    /// Raw PTY bytes. May split a multi-byte UTF-8 sequence across calls;
    /// accumulate and let the terminal emulator (xterm.js) do the decoding.
    Data(Vec<u8>),
    /// The shell process exited. All buffered output is delivered before
    /// this (mpsc is FIFO), and once seen it is sticky: every later `recv`
    /// returns `Eof` again.
    Eof,
}

/// How to start a session.
pub struct SpawnOpts {
    pub cols: u16,
    pub rows: u16,
    /// Working directory for the shell; `None` → inherit the app's cwd.
    pub cwd: Option<PathBuf>,
    /// Program to run; `None` → [`default_shell`].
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

struct Inner {
    /// `Some` while the session lives; the waiter thread `take`s it once the
    /// shell exits so the PTY backend can tear down (see module docs).
    master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>,
    /// Same take-on-exit pattern as `master`. The reader thread answers
    /// ConPTY's startup cursor-position query through it while it is `Some`.
    writer: Arc<Mutex<Option<Box<dyn Write + Send>>>>,
    rx: Mutex<mpsc::Receiver<Output>>,
    // `spawn_command` hands back `Box<dyn Child + Send + Sync>`; the Arc is
    // shared with the waiter thread (polls exit), the plain Mutex with
    // `kill`. Bounds keep `Arc<Inner>` Send+Sync so the emitter thread can
    // block on `recv` while commands write/resize.
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    pid: Option<u32>,
    /// Set once `Eof` has been handed out; makes later recvs sticky.
    eof: AtomicBool,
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
        let shell = match opts.shell {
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

        let (tx, rx) = mpsc::channel::<Output>();
        let child = Arc::new(Mutex::new(child));
        let master_slot = Arc::new(Mutex::new(Some(pair.master)));
        let writer_slot = Arc::new(Mutex::new(Some(writer)));
        let inner = Arc::new(Inner {
            master: Arc::clone(&master_slot),
            writer: Arc::clone(&writer_slot),
            rx: Mutex::new(rx),
            child: Arc::clone(&child),
            pid,
            eof: AtomicBool::new(false),
        });

        // Reader thread: pumps PTY output into the channel. It does not
        // decide when the session ends (on Windows the pipe stays open past
        // child exit — the waiter thread ends it); it just reports whatever
        // the pipe gives: data, then EOF/error once the backend tears down.
        let writer_for_dsr = Arc::clone(&writer_slot);
        thread::spawn(move || {
            let mut buf = vec![0u8; 4096];
            #[cfg(windows)]
            let mut query = CursorQuery::default();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break, // EOF: backend closed the pipe
                    Ok(n) => {
                        let data = buf[..n].to_vec();
                        #[cfg(windows)]
                        let data = query.take_from(data, || {
                            // Best effort: if the writer is already
                            // released the session is dying anyway.
                            if let Ok(mut slot) = locked(&writer_for_dsr) {
                                if let Some(w) = slot.as_mut() {
                                    let _ = w.write_all(b"\x1b[1;1R");
                                }
                            }
                        });
                        if !data.is_empty() && tx.send(Output::Data(data)).is_err() {
                            break; // consumer gone
                        }
                    }
                    Err(_) => break,
                }
            }
            // Whatever unblocked us (natural EOF on Unix, backend teardown
            // on Windows, consumer gone), the stream is over: tell the
            // consumer so it can finish and drop the session.
            let _ = tx.send(Output::Eof);
        });

        // Waiter thread: owns session teardown. Polls the child — it never
        // holds the child lock while it could block, so `kill` stays
        // available — and once the shell is gone releases the writer, then
        // the master (documented order: input side first, then the console
        // handle). Releasing the master is what ends the session on
        // Windows (see module docs, quirk 2).
        let child_for_wait = Arc::clone(&child);
        let writer_for_wait = Arc::clone(&writer_slot);
        let master_for_wait = Arc::clone(&master_slot);
        thread::spawn(move || {
            loop {
                let done = match child_for_wait.lock() {
                    Ok(mut c) => match c.try_wait() {
                        Ok(Some(_)) => true, // exited (and reaped)
                        Ok(None) => false,   // still running
                        Err(_) => true,      // handle gone; give up
                    },
                    Err(_) => true, // poisoned; give up
                };
                if done {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
            if let Ok(mut slot) = locked(&writer_for_wait) {
                drop(slot.take());
            }
            if let Ok(mut slot) = locked(&master_for_wait) {
                if let Some(master) = slot.take() {
                    // Background: ClosePseudoConsole can block on a full
                    // pipe; the reader is draining, so it will not — but
                    // never tear down on a thread the app is waiting on.
                    thread::spawn(move || drop(master));
                }
            }
        });

        Ok(Self { inner })
    }

    /// Blocking read with a timeout. `None` = nothing arrived within
    /// `timeout` (session still running). `Some(Data)` / `Some(Eof)` as
    /// documented on [`Output`].
    pub fn recv(&self, timeout: Duration) -> Option<Output> {
        if self.inner.eof.load(Ordering::Acquire) {
            return Some(Output::Eof);
        }
        match self.inner.rx.lock().ok()?.recv_timeout(timeout) {
            Ok(out @ (Output::Data(_) | Output::Eof)) => {
                if matches!(out, Output::Eof) {
                    self.inner.eof.store(true, Ordering::Release);
                }
                Some(out)
            }
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                self.inner.eof.store(true, Ordering::Release);
                Some(Output::Eof)
            }
        }
    }

    /// Write input bytes to the PTY (keyboard input from the UI). The
    /// shell echoes it back through `recv` — never echo client-side.
    /// Errors once the shell exited and the waiter released the writer;
    /// input typed in that gap is lost either way.
    pub fn send(&self, data: &[u8]) -> anyhow::Result<()> {
        let mut slot = locked(&self.inner.writer)?;
        match slot.as_mut() {
            Some(w) => w.write_all(data)?,
            None => anyhow::bail!("terminal session is closing"),
        }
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

    /// Terminate the shell. The waiter thread notices the exit and releases
    /// the PTY handles, so consumers still drain buffered output before
    /// `Eof`.
    pub fn kill(&self) -> anyhow::Result<()> {
        locked(&self.inner.child)?.kill()?;
        Ok(())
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

    #[cfg(windows)]
    #[test]
    fn only_the_first_cursor_query_is_taken_out() {
        let run = |reads: &[&str]| {
            let (mut query, mut answers) = (CursorQuery::default(), 0);
            let passed: Vec<u8> = reads
                .iter()
                .flat_map(|read| query.take_from(read.as_bytes().to_vec(), || answers += 1))
                .collect();
            (String::from_utf8(passed).unwrap(), answers)
        };
        assert_eq!(run(&["\x1b[6n", "hello"]), ("hello".into(), 1));
        assert_eq!(run(&["a\x1b", "[", "6nb\x1b[6n"]), ("ab\x1b[6n".into(), 1));
        assert_eq!(run(&["a\x1b[", "2Jb\x1b", "\x1b[6nc"]), ("a\x1b[2Jb\x1bc".into(), 1));
        assert_eq!(run(&["no query"]), ("no query".into(), 0));
    }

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
