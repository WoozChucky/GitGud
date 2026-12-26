//! One GitGud hands over to another: the web interface to the native one or
//! back, and `gitgud.exe` to the native one at a start.
//!
//! The old one starts the new one and gives nothing up before that one has said
//! that it works:
//!
//! - *able*: the new one can show a window. It has read nothing of the user.
//! - *released*: the old one has saved everything and writes no file any more.
//! - *ready*: the new one can be seen. The old one ends.
//!
//! Each is an event of Windows with a name that only these two know. Both wait
//! for the other's process as well, so nobody waits for one that is gone. As
//! long as the new one is not ready, the old one goes on when that fails.

use std::ffi::OsString;
use std::fmt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use super::instance::{pass_on, Heir, Instance};
use super::interface::{self, Interface, Stage};
use super::program::{program_in, MAIN, NATIVE};
use crate::{problems, Core, Running, RunningKind};
use system::{Process, Signal};

/// Tells a program that it takes over: the number in the names of the events,
/// and process and version of who started it. A variable and no argument,
/// because arguments go through an update to the next version.
const VARIABLE: &str = "GITGUD_HANDOVER";
/// The process of a native GitGud that lost the graphics card, and is to be
/// opened again.
const REOPEN: &str = "GITGUD_REOPEN";

/// Exit codes of a program that cannot take over.
pub mod exit {
    /// Its version is not that of the program that started it.
    pub const OTHER_VERSION: i32 = 76;
    /// WebView2 is not there.
    pub const NO_WEBVIEW: i32 = 77;
    /// Who started it never released anything.
    pub const NOT_RELEASED: i32 = 75;
}

/// How long the new one may take until it is able, and from then on until it is
/// ready.
#[derive(Clone, Copy)]
pub struct Limits {
    pub able: Duration,
    pub ready: Duration,
}

const LIMITS: Limits = Limits { able: Duration::from_secs(10), ready: Duration::from_secs(30) };
/// Longer than an old one takes that still wants the new one.
const RELEASE: Duration = Duration::from_secs(45);

/// Why the interface does not change now. Nothing was started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// Git works, a clone runs, or Git waits for an answer.
    Git,
    SignIn,
    /// Something is on its way to a hosting service or a tracker.
    Request,
    /// It is changing already.
    Switch,
    /// The other program is not there or does not fit.
    NotInstalled(String),
    /// What the user typed cannot be saved.
    UnsavedText,
}

/// Why the new program did not take over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failed {
    NotStarted(String),
    WrongVersion,
    /// With what it said about it, if it did.
    Ended {
        code: Option<i32>,
        reason: Option<String>,
    },
    TooLate,
}

/// Technical and in English, as reasons are.
impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotStarted(reason) => write!(f, "it cannot be started: {reason}"),
            Self::WrongVersion => write!(f, "it is of another version"),
            Self::Ended { reason: Some(reason), .. } => write!(f, "{reason}"),
            Self::Ended { code: Some(exit::NO_WEBVIEW), .. } => write!(f, "WebView2 is not installed"),
            // Those of Windows itself are known by their hexadecimal number.
            Self::Ended { code: Some(code), .. } => write!(f, "it ended with the code {code:#x}"),
            Self::Ended { .. } => write!(f, "it ended"),
            Self::TooLate => write!(f, "it did not answer in time"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchError {
    Refused(Refused),
    Failed(Failed),
}

impl From<Refused> for SwitchError {
    fn from(refused: Refused) -> Self {
        Self::Refused(refused)
    }
}

impl From<Failed> for SwitchError {
    fn from(failed: Failed) -> Self {
        Self::Failed(failed)
    }
}

/// What an interface gets to hear: a name it has a text for in each language,
/// and the technical reason, if there is one.
impl fmt::Display for SwitchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(Refused::Git) => write!(f, "busy: git"),
            Self::Refused(Refused::Switch) => write!(f, "busy: switch"),
            Self::Refused(Refused::SignIn) => write!(f, "busy: sign-in"),
            Self::Refused(Refused::Request) => write!(f, "busy: request"),
            Self::Refused(Refused::UnsavedText) => write!(f, "interface: unsavedText"),
            Self::Refused(Refused::NotInstalled(reason)) => write!(f, "interface: failed: {reason}"),
            Self::Failed(failed) => write!(f, "interface: failed: {failed}"),
        }
    }
}

/// What the program that goes has to do itself. All of it is called from the
/// thread that [`switch`] runs on, and has happened when the call returns.
pub trait Leaving {
    /// The window stays in sight but takes nothing more from the user, and the
    /// core has all they did.
    fn hold(&self);
    /// See [`Instance::leave`].
    fn leave(&self);
    /// It came to nothing: the window works again, and further starts come here,
    /// see [`Instance::come_back`].
    fn go_on(&self);
}

/// Changes to the other interface. After that this program has to end at once;
/// the core writes nothing any more. After an error it goes on as before, but
/// may have lost its shells.
///
/// It waits for the other program, so it must not run on the thread of the
/// window, nor on one of tokio's.
pub fn switch(core: &Core, to: Interface, me: &impl Leaving) -> Result<(), SwitchError> {
    let name = match to {
        Interface::Web => MAIN,
        Interface::Native => NATIVE,
    };
    let is_there = || program_in(core.helpers(), name, core.version()).map_err(|reason| reason.about(name));
    switch_as(core, &core.helpers().join(name), is_there, to, me, LIMITS)
}

/// The same with any program and other limits.
#[cfg(feature = "probe")]
pub fn switch_with(
    core: &Core,
    program: &Path,
    to: Interface,
    me: &impl Leaving,
    limits: Limits,
) -> Result<(), SwitchError> {
    switch_as(core, program, || Ok(()), to, me, limits)
}

fn switch_as(
    core: &Core,
    program: &Path,
    is_there: impl FnOnce() -> Result<(), String>,
    to: Interface,
    me: &impl Leaving,
    limits: Limits,
) -> Result<(), SwitchError> {
    let switching = core.running().add_alone(RunningKind::Switch).map_err(|busy| {
        refusal(&busy).unwrap_or(Refused::Switch) // there is something
    })?;
    is_there().map_err(Refused::NotInstalled)?;
    // Whatever others ask to open waits for the one that is there in the end.
    core.interface_left();
    me.hold();
    let done = hand_over(core, program, to, me, limits);
    match &done {
        Ok(()) => {
            if let Err(e) = interface::choose(to) {
                problems::note(&format!("the next start opens the other interface again: {e}"));
            }
            let targets = core.take_pending_open();
            if !targets.is_empty() && !pass_on(&targets) {
                problems::note("the new interface did not take what others asked to open");
            }
            // It would not end well if anything began now.
            std::mem::forget(switching);
        }
        Err(error) => {
            if let (Interface::Native, SwitchError::Failed(failed)) = (to, error) {
                interface::native_failed(Stage::Starting, &failed.to_string(), core.version());
            }
            me.go_on();
            core.open(core.take_pending_open());
        }
    }
    done
}

/// From a held window to the new one that is ready, or back.
fn hand_over(
    core: &Core,
    program: &Path,
    to: Interface,
    me: &impl Leaving,
    limits: Limits,
) -> Result<(), SwitchError> {
    // Before anything is started: most of what can go wrong here does so now.
    core.save_all().map_err(|_| Refused::UnsavedText)?;
    let mut new = Started::start(program, core.version(), false)?;
    new.able(limits.able)?;
    // What GitGud does by itself may have begun meanwhile. From here on nothing
    // begins: nobody would wait for its end.
    let refused = match core.running().close() {
        Err(others) => refusal(&others),
        Ok(()) => core.let_go().is_err().then_some(Refused::UnsavedText),
    };
    if let Some(refused) = refused {
        core.running().open();
        drop(new);
        if to == Interface::Native {
            interface::native_was_refused(); // it was ended, and did not crash
        }
        return Err(refused.into());
    }
    me.leave();
    let ready = new.release(limits.ready);
    if ready.is_err() {
        drop(new); // it must be gone before this one writes again
        core.take_back();
        core.running().open();
    }
    Ok(ready?)
}

/// Why GitGud cannot end now, for the other interface or for an update. The
/// interfaces know the words [`SwitchError`] makes of it, and have a text for
/// them in each language.
pub(crate) fn refusal(busy: &[Running]) -> Option<Refused> {
    let of = |kind| match kind {
        RunningKind::SignIn => Refused::SignIn,
        RunningKind::Request => Refused::Request,
        RunningKind::Switch => Refused::Switch,
        _ => Refused::Git,
    };
    // Git first: that takes longest.
    let mut all = busy.iter().map(|running| of(running.kind));
    all.clone().find(|refused| *refused == Refused::Git).or_else(|| all.next())
}

/// Opens the native interface at a start of `gitgud.exe`, which then has to end.
/// After an error, which counts from now on, the web interface has to open;
/// `instance` still has everything that was to be opened.
///
/// On the thread of `instance`, whose messages are handled meanwhile.
pub fn open_native(instance: &Instance, folder: &Path, version: &str, reopened: bool) -> Result<(), Failed> {
    let opened = open_as(instance, &folder.join(NATIVE), version, reopened, LIMITS);
    if let Err(failed) = &opened {
        problems::note(&format!("the native interface does not open: {failed}"));
        interface::native_failed(Stage::Starting, &failed.to_string(), version);
    }
    opened
}

/// The same with any program and other limits, and nothing is noted.
#[cfg(feature = "probe")]
pub fn open_with(instance: &Instance, program: &Path, version: &str, limits: Limits) -> Result<(), Failed> {
    open_as(instance, program, version, false, limits)
}

fn open_as(
    instance: &Instance,
    program: &Path,
    version: &str,
    reopened: bool,
    limits: Limits,
) -> Result<(), Failed> {
    let mut new = Started::start(program, version, reopened)?;
    new.able(limits.able)?;
    instance.leave();
    if let Err(failed) = new.release(limits.ready) {
        drop(new);
        instance.come_back();
        return Err(failed);
    }
    let targets = instance.targets();
    if !targets.is_empty() && !pass_on(&targets) {
        problems::note("the native interface did not take what it was to open");
    }
    Ok(())
}

/// A program that was started and has not taken over yet. Dropping it ends it.
struct Started {
    signals: Signals,
    program: Child,
    is_ready: bool,
}

impl Started {
    fn start(program: &Path, version: &str, reopened: bool) -> Result<Self, Failed> {
        let not_started = |e: std::io::Error| Failed::NotStarted(e.to_string());
        let number = number();
        let signals = Signals::new(&number, Signal::create).map_err(not_started)?;
        let mut command = Command::new(program);
        command.env(VARIABLE, format!("{number};{};{version}", std::process::id()));
        if reopened {
            command.env(REOPEN, ""); // no process to wait for
        }
        // Not where this one was started: nobody could remove that folder.
        if let Some(folder) = program.parent() {
            command.current_dir(folder);
        }
        if !cfg!(debug_assertions) {
            command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        }
        let program = command.spawn().map_err(not_started)?;
        // Only who has the focus may give it away, so before anything changes.
        system::allow_to_come_to_the_front(program.id());
        Ok(Self { signals, program, is_ready: false })
    }

    fn able(&mut self, limit: Duration) -> Result<(), Failed> {
        self.wait(|signals| &signals.able, limit)
    }

    /// Tells it that everything is its own now, and waits until it is ready.
    fn release(&mut self, limit: Duration) -> Result<(), Failed> {
        system::allow_to_come_to_the_front(self.program.id());
        self.signals.released.set();
        self.wait(|signals| &signals.ready, limit)?;
        self.is_ready = true;
        system::bring_to_the_front(self.program.id());
        Ok(())
    }

    fn wait(&mut self, event: impl Fn(&Signals) -> &Signal, limit: Duration) -> Result<(), Failed> {
        if event(&self.signals)
            .wait_or_end_of(&Process::of(&self.program), limit)
            .map_err(|()| Failed::TooLate)?
        {
            return Ok(());
        }
        let code = self.program.wait().ok().and_then(|status| status.code());
        Err(match code {
            Some(exit::OTHER_VERSION) => Failed::WrongVersion,
            _ => Failed::Ended { code, reason: interface::last_words() },
        })
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        if !self.is_ready {
            let _ = self.program.kill(); // it may have ended
            let _ = self.program.wait();
        }
    }
}

struct Signals {
    able: Signal,
    released: Signal,
    ready: Signal,
}

impl Signals {
    fn new(number: &str, event: impl Fn(&str) -> std::io::Result<Signal>) -> std::io::Result<Self> {
        let event = |name| event(&format!("dev.gitgud.desktop-{name}-{number}"));
        Ok(Self { able: event("able")?, released: event("released")?, ready: event("ready")? })
    }
}

/// One that nobody has: with the seeds Windows gives to each hash map.
fn number() -> String {
    use std::hash::{BuildHasher, RandomState};
    let part = || RandomState::new().hash_one(std::process::id());
    format!("{:016x}{:016x}", part(), part())
}

/// The part of the new program.
pub struct Incoming {
    signals: Signals,
    old: Process,
    heir: Heir,
}

/// Who started this program is of another version: an update is half done.
#[derive(Debug)]
pub struct OtherVersion;

/// Who started this program neither released anything nor ended.
#[derive(Debug)]
pub struct NotReleased;

impl Incoming {
    /// `None` when this is a start like any other. Before there is a second
    /// thread, and before anything is started: the variable is gone afterwards.
    pub fn take(version: &str) -> Result<Option<Self>, OtherVersion> {
        let Some(given) = take_variable(VARIABLE) else { return Ok(None) };
        let given = given.to_string_lossy().into_owned();
        let mut parts = given.splitn(3, ';');
        let (number, process, other) = (parts.next(), parts.next(), parts.next());
        if other.is_some_and(|other| other != version) {
            return Err(OtherVersion);
        }
        let open = || {
            let old = Process::open(process?.parse().ok()?)?;
            let signals = Signals::new(number?, Signal::open).ok()?;
            Some(Self { signals, old, heir: Heir::new() })
        };
        // Who started it is gone, or it is somebody else's variable.
        Ok(open())
    }

    /// This program can show a window.
    pub fn able(&self) {
        self.signals.able.set();
    }

    /// Waits until everything belongs to this program. That is so as well when
    /// the old one is gone.
    pub fn released(&self) -> Result<(), NotReleased> {
        self.signals.released.wait_or_end_of(&self.old, RELEASE).map(drop).map_err(|()| NotReleased)
    }

    /// Once it was [`released`](Self::released), on the thread that will look
    /// after the windows. Tell the old one with the second value; further starts
    /// come here from then on.
    pub fn take_over(self) -> (Instance, Ready) {
        (self.heir.take_over(), Ready(self.signals.ready))
    }
}

/// To be called when the new program can be seen.
pub struct Ready(Signal);

impl Ready {
    pub fn tell(self, instance: &Instance) {
        instance.come_back();
        self.0.set();
    }
}

fn take_variable(name: &str) -> Option<OsString> {
    let value = std::env::var_os(name);
    std::env::remove_var(name);
    value
}

/// Starts GitGud again after this process, which is about to end because the
/// graphics card is gone.
pub fn reopen(folder: &Path) -> std::io::Result<()> {
    let mut command = Command::new(folder.join(MAIN));
    command.current_dir(folder).env(REOPEN, std::process::id().to_string());
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(drop)
}

/// Whether GitGud opens again after [`reopen`]. Waits until the one before is
/// gone, because it answers nobody. As early as [`Incoming::take`].
pub fn is_reopened() -> bool {
    let Some(process) = take_variable(REOPEN) else { return false };
    if let Some(process) = process.to_str().and_then(|id| Process::open(id.parse().ok()?)) {
        process.wait(Duration::from_secs(10));
    }
    true
}

/// Opens GitGud the usual way, for a program that must not be started alone.
/// `args` are those it got, without the program.
pub fn start_main(folder: &Path, args: &[OsString]) -> std::io::Result<()> {
    let program = Command::new(folder.join(MAIN)).args(args).spawn()?;
    system::allow_to_come_to_the_front(program.id());
    Ok(())
}

#[cfg(windows)]
mod system {
    use std::io::{Error, Result};
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use std::ptr::{null, null_mut};
    use std::time::{Duration, Instant};

    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{
        GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, WAIT_FAILED, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, OpenEventW, OpenProcess, SetEvent, EVENT_MODIFY_STATE, PROCESS_SYNCHRONIZE,
        SYNCHRONIZATION_SYNCHRONIZE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, DispatchMessageW, EnumWindows, GetForegroundWindow,
        GetWindowThreadProcessId, IsWindowVisible, MsgWaitForMultipleObjects, PeekMessageW,
        SetForegroundWindow, PM_REMOVE, QS_ALLINPUT,
    };

    use crate::lifecycle::instance::Handle;
    use crate::lifecycle::wide;

    /// Stays set once it is.
    pub struct Signal(Handle);

    impl Signal {
        pub fn create(name: &str) -> Result<Self> {
            let name = wide(name);
            // SAFETY: the name ends with a zero and lives as long as the call.
            let (event, error) = unsafe { (CreateEventW(null(), 1, 0, name.as_ptr()), GetLastError()) };
            let event = Self::of(event)?;
            match error {
                ERROR_ALREADY_EXISTS => Err(Error::from_raw_os_error(error as i32)),
                _ => Ok(event),
            }
        }

        pub fn open(name: &str) -> Result<Self> {
            let name = wide(name);
            let rights = EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE;
            // SAFETY: as above.
            Self::of(unsafe { OpenEventW(rights, 0, name.as_ptr()) })
        }

        fn of(handle: HANDLE) -> Result<Self> {
            match handle.is_null() {
                true => Err(Error::last_os_error()),
                false => Ok(Self(Handle(handle))),
            }
        }

        pub fn set(&self) {
            // SAFETY: the handle is open.
            unsafe { SetEvent(self.0 .0) };
        }

        /// Whether it was set before the process ended. An error after `limit`.
        pub fn wait_or_end_of(&self, process: &Process, limit: Duration) -> std::result::Result<bool, ()> {
            wait(&[self.0 .0, process.handle()], limit).map(|first| first == 0)
        }
    }

    pub enum Process {
        Own(Handle),
        /// It belongs to a `Child`.
        Child(HANDLE),
    }

    // SAFETY: Windows allows the use of a handle from any thread.
    unsafe impl Send for Process {}
    unsafe impl Sync for Process {}

    impl Process {
        pub fn open(id: u32) -> Option<Self> {
            // SAFETY: no pointers. The handle is ours.
            let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, id) };
            (!process.is_null()).then_some(Self::Own(Handle(process)))
        }

        /// Only as long as `child` is there.
        pub fn of(child: &Child) -> Self {
            Self::Child(child.as_raw_handle())
        }

        fn handle(&self) -> HANDLE {
            match self {
                Self::Own(handle) => handle.0,
                Self::Child(handle) => *handle,
            }
        }

        pub fn wait(&self, limit: Duration) {
            let _ = wait(&[self.handle()], limit);
        }
    }

    /// The first of them that is done. Handles the messages of this thread
    /// meanwhile, which a further start may wait for.
    fn wait(handles: &[HANDLE], limit: Duration) -> std::result::Result<usize, ()> {
        let start = Instant::now();
        loop {
            let left = limit.saturating_sub(start.elapsed()).as_millis() as u32;
            let count = handles.len() as u32;
            // SAFETY: `handles` has that many, all open.
            match unsafe { MsgWaitForMultipleObjects(count, handles.as_ptr(), 0, left, QS_ALLINPUT) } {
                WAIT_TIMEOUT | WAIT_FAILED => return Err(()),
                done if done < count => return Ok(done as usize),
                _ => handle_messages(),
            }
            if start.elapsed() >= limit {
                return Err(());
            }
        }
    }

    fn handle_messages() {
        let mut message = Default::default();
        // SAFETY: `message` lives as long as the calls.
        unsafe {
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&message);
            }
        }
    }

    pub fn allow_to_come_to_the_front(process: u32) {
        // SAFETY: no pointers. Without the right to do so it does nothing.
        unsafe { AllowSetForegroundWindow(process) };
    }

    /// Gives the window of a process the place in front, if this one has it.
    /// The right to come by itself is gone with the next key the user presses,
    /// and once this program ends, Windows would show whatever is behind it.
    pub fn bring_to_the_front(process: u32) {
        // SAFETY: `found` lives as long as the calls, and the rest has no
        // pointers. A window that is gone is an error and nothing worse.
        unsafe {
            let mut front = 0;
            GetWindowThreadProcessId(GetForegroundWindow(), &mut front);
            if front != std::process::id() {
                return;
            }
            let mut found = Found { process, window: null_mut() };
            EnumWindows(Some(find), (&raw mut found) as LPARAM);
            if !found.window.is_null() {
                SetForegroundWindow(found.window);
            }
        }
    }

    struct Found {
        process: u32,
        window: HWND,
    }

    unsafe extern "system" fn find(window: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `bring_to_the_front` waits, and nobody else has it.
        let found = unsafe { &mut *(found as *mut Found) };
        let mut process = 0;
        // SAFETY: an out-parameter that lives as long as the call.
        unsafe { GetWindowThreadProcessId(window, &mut process) };
        // SAFETY: no pointers but the handle.
        if process == found.process && unsafe { IsWindowVisible(window) } != 0 {
            found.window = window;
            return 0;
        }
        1
    }
}

/// GitGud only runs on Windows; this lets its core be compiled elsewhere.
#[cfg(not(windows))]
mod system {
    use std::io::{Error, ErrorKind, Result};
    use std::process::Child;
    use std::time::Duration;

    pub struct Signal;

    impl Signal {
        pub fn create(_: &str) -> Result<Self> {
            Err(Error::from(ErrorKind::Unsupported))
        }

        pub fn open(name: &str) -> Result<Self> {
            Self::create(name)
        }

        pub fn set(&self) {}

        pub fn wait_or_end_of(&self, _: &Process, _: Duration) -> std::result::Result<bool, ()> {
            Err(())
        }
    }

    pub struct Process;

    impl Process {
        pub fn open(_: u32) -> Option<Self> {
            None
        }

        pub fn of(_: &Child) -> Self {
            Self
        }

        pub fn wait(&self, _: Duration) {}
    }

    pub fn allow_to_come_to_the_front(_: u32) {}
    pub fn bring_to_the_front(_: u32) {}
}
