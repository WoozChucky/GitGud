//! One GitGud at a time, whichever program shows it. A further start hands
//! what it was asked to open to the one that runs, and ends.
//!
//! The first one holds a mutex and owns a hidden window; a further one finds
//! the mutex and sends its arguments to that window. Names and message are
//! those of tauri-plugin-single-instance, which versions up to 0.1.4 use, so
//! that an old and a new GitGud still find each other around an update.
//!
//! The mutex only has to exist. Nobody relies on owning it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[cfg(windows)]
pub(super) use system::{pass_on, Handle, Heir};
#[cfg(windows)]
#[cfg(windows)]
pub use system::{Instance, Owner};

/// What came of a start.
pub enum Acquired {
    /// No other GitGud runs. This is the one until the value is dropped.
    First(Instance),
    /// The GitGud that runs has taken over what this start was to open.
    Forwarded,
    /// One runs as administrator, which takes nothing from other programs. It
    /// must stay so: Git would run what a repository's configuration names,
    /// with an administrator's rights.
    Elevated,
    /// One runs, but did not answer for ten seconds. With its process, if that
    /// is known and could be ended.
    Silent(Option<Owner>),
}

impl Instance {
    /// Finds out whether GitGud runs already. `args` are all of this process,
    /// the program first; folders among them are looked up from `cwd`.
    ///
    /// Call it before anything reads or writes what belongs to the user, on
    /// the thread that will look after the windows: further starts are answered
    /// while that thread handles its messages.
    pub fn acquire(args: Vec<OsString>, cwd: PathBuf) -> Acquired {
        acquire_as(&own_names(), args, cwd)
    }

    /// The same, but always under the names of the user's own GitGud. To try
    /// older versions with, which know no others.
    #[cfg(feature = "probe")]
    pub fn acquire_plain(args: Vec<OsString>, cwd: PathBuf) -> Acquired {
        acquire_as(&names(None), args, cwd)
    }

    /// Only the part of `acquire` that gives another GitGud its message, or
    /// `None` without one: for a start that could not open the mutex either.
    #[cfg(all(feature = "probe", windows))]
    pub fn hand_over(args: Vec<OsString>, cwd: PathBuf) -> Option<Acquired> {
        system::hand_over(&own_names(), &encode(&args, &cwd), &system::send)
    }
}

#[derive(Clone)]
struct Names {
    mutex: String,
    class: String,
    window: String,
}

/// Those of this GitGud.
fn own_names() -> Names {
    names(gud_store::Settings::own_dir().as_deref().map(Path::new))
}

/// `own` is the folder in `GUD_CONFIG_DIR`, if one is set. A copy with settings
/// of its own is another GitGud, and must not end up in the user's.
fn names(own: Option<&Path>) -> Names {
    use sha2::{Digest, Sha256};
    let copy = own.map_or(String::new(), |folder| {
        // Only a folder that is there has one spelling. GitGud makes it anyway.
        let _ = std::fs::create_dir_all(folder);
        let folder = folder.canonicalize().or_else(|_| std::path::absolute(folder));
        let folder = folder.unwrap_or_default().to_string_lossy().into_owned();
        let digest = Sha256::digest(folder.as_bytes());
        digest.iter().take(4).fold("-".into(), |text, byte| format!("{text}{byte:02x}"))
    });
    let name = |kind| format!("dev.gitgud.desktop-{kind}{copy}");
    Names { mutex: name("sim"), class: name("sic"), window: name("siw") }
}

/// Folder, program and arguments, with a NUL between two.
const SEPARATED_BY_NUL: usize = 1543;
/// The same with `|`, and a NUL at the end. Only read, for older versions.
const SEPARATED_BY_BAR: usize = 1542;

fn encode(args: &[OsString], cwd: &Path) -> Vec<u8> {
    let mut text = cwd.to_string_lossy().into_owned();
    for arg in args {
        text.push('\0');
        text.push_str(&arg.to_string_lossy());
    }
    text.into_bytes()
}

/// The folder and the arguments of a start, without its program.
fn decode(format: usize, bytes: &[u8]) -> Option<(PathBuf, Vec<String>)> {
    let (separator, bytes) = match format {
        // A NUL at the end belongs to an empty last argument.
        SEPARATED_BY_NUL => ('\0', bytes),
        SEPARATED_BY_BAR => ('|', bytes.split(|byte| *byte == 0).next().unwrap_or_default()),
        _ => return None,
    };
    let text = String::from_utf8_lossy(bytes);
    let mut parts = text.split(separator);
    let cwd = PathBuf::from(parts.next().unwrap_or_default());
    Some((cwd, parts.skip(1).map(String::from).collect()))
}

#[cfg(windows)]
use system::acquire_as;

#[cfg(windows)]
mod system {
    use std::cell::{Cell, RefCell};
    use std::ffi::{c_void, OsString};
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};
    use std::rc::Rc;
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT,
        WAIT_OBJECT_0, WPARAM,
    };
    use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::{
        CreateMutexW, OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW,
        GetWindowLongPtrW, GetWindowThreadProcessId, IsWindow, RegisterClassExW, SendMessageTimeoutW,
        SetWindowLongPtrW, GWLP_USERDATA, SMTO_NORMAL, WM_COPYDATA, WM_NCDESTROY, WNDCLASSEXW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
    };

    use super::{decode, encode, own_names, Acquired, Names, SEPARATED_BY_NUL};
    use crate::lifecycle::wide;
    use crate::{links, problems};

    /// How long another GitGud may take to appear, and then to answer.
    const LIMIT: Duration = Duration::from_secs(10);
    const PAUSE: Duration = Duration::from_millis(25);

    type OnStart = Rc<dyn Fn(Vec<String>)>;

    /// What starts ask to open, until somebody takes it. Nothing in here is
    /// borrowed while other code runs: that may handle the next message.
    #[derive(Default)]
    struct Inbox {
        targets: RefCell<Vec<String>>,
        on_start: RefCell<Option<OnStart>>,
    }

    impl Inbox {
        fn add(&self, args: Vec<String>, cwd: &Path) {
            let targets = links::open_targets(args, cwd);
            self.targets.borrow_mut().extend(targets);
        }

        fn take(&self) -> Vec<String> {
            self.targets.take()
        }

        fn tell(&self) {
            let on_start = self.on_start.borrow().clone();
            if let Some(on_start) = on_start {
                on_start(self.take());
            }
        }
    }

    /// The GitGud all further starts talk to. It stays on its thread, which its
    /// window belongs to.
    pub struct Instance {
        inbox: Rc<Inbox>,
        window: Cell<HWND>,
        names: Names,
        /// Closed last, so that the next GitGud starts when nothing is left of
        /// this one.
        _mutex: Handle,
    }

    impl Instance {
        fn new(mutex: Handle, names: Names) -> Self {
            let window = Cell::new(null_mut());
            let instance = Self { inbox: Rc::default(), window, names, _mutex: mutex };
            instance.come_back();
            instance
        }

        /// The repositories starts asked for since the last call, this one's
        /// own first. Each comes once.
        pub fn targets(&self) -> Vec<String> {
            self.inbox.take()
        }

        /// `call` gets the targets that wait, now and with every further start.
        /// It is called for a start that wants nothing opened too, because the
        /// user wants to see GitGud.
        pub fn on_start(&self, call: impl Fn(Vec<String>) + 'static) {
            *self.inbox.on_start.borrow_mut() = Some(Rc::new(call));
            self.inbox.tell();
        }

        /// For a GitGud that is about to end: a start from now on waits until
        /// it has, and then is the first. Or until this one
        /// [`come_back`](Self::come_back)s.
        pub fn leave(&self) {
            let window = self.window.replace(null_mut());
            if !window.is_null() {
                // SAFETY: our window, on the thread that made it.
                unsafe { DestroyWindow(window) };
            }
        }

        /// After [`leave`](Self::leave): further starts come here again.
        pub fn come_back(&self) {
            if !self.window.get().is_null() {
                return;
            }
            let window = open_window(&self.names, self.inbox.clone());
            if window.is_null() {
                let error = std::io::Error::last_os_error();
                problems::note(&format!("further starts of GitGud will not be heard: {error}"));
            }
            self.window.set(window);
        }
    }

    /// For a GitGud that is going to take over from the one that runs. With this
    /// the name stays taken when that one ends, so no other start can come in
    /// between.
    pub(in crate::lifecycle) struct Heir(Handle);

    impl Heir {
        pub fn new() -> Self {
            let name = wide(&own_names().mutex);
            // SAFETY: the name ends with a zero and lives as long as the call.
            Self(Handle(unsafe { CreateMutexW(null(), 0, name.as_ptr()) }))
        }

        /// Once the other one has left. Stays on this thread, see [`Instance`].
        /// Further starts wait until it [`come_back`](Instance::come_back)s:
        /// whatever they want opened would be lost if this one died before it
        /// can be seen, and so it is for the other one.
        pub fn take_over(self) -> Instance {
            Instance {
                inbox: Rc::default(),
                window: Cell::new(null_mut()),
                names: own_names(),
                _mutex: self.0,
            }
        }
    }

    /// Gives the GitGud that runs what another one was asked to open.
    pub(in crate::lifecycle) fn pass_on(targets: &[String]) -> bool {
        let start = Instant::now();
        let targets = targets.iter().map(|target| links::uri(target).into());
        let args: Vec<OsString> = std::iter::once("gitgud".into()).chain(targets).collect();
        let (names, message) = (own_names(), encode(&args, Path::new("")));
        while start.elapsed() < LIMIT {
            match hand_over(&names, &message, &send) {
                Some(done) => return matches!(done, Acquired::Forwarded),
                None => sleep(PAUSE),
            }
        }
        false
    }

    impl Drop for Instance {
        fn drop(&mut self) {
            self.leave();
        }
    }

    pub struct Handle(pub HANDLE);

    // SAFETY: Windows allows the use of a handle from any thread.
    unsafe impl Send for Handle {}
    unsafe impl Sync for Handle {}

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: a handle of ours that nothing else closes.
            unsafe { CloseHandle(self.0) };
        }
    }

    pub(super) fn acquire_as(names: &Names, args: Vec<OsString>, cwd: PathBuf) -> Acquired {
        acquire_by(names, args, cwd, send)
    }

    /// `send` gives a window a message; see there.
    pub(super) fn acquire_by(
        names: &Names,
        args: Vec<OsString>,
        cwd: PathBuf,
        send: impl Fn(HWND, &[u8]) -> Answer,
    ) -> Acquired {
        let start = Instant::now();
        let name = wide(&names.mutex);
        loop {
            // SAFETY: the name ends with a zero and lives as long as the call.
            let (mutex, error) = unsafe {
                let mutex = CreateMutexW(null(), 0, name.as_ptr());
                (mutex, GetLastError())
            };
            if mutex.is_null() && error == ERROR_ACCESS_DENIED {
                return Acquired::Elevated;
            }
            if mutex.is_null() || error != ERROR_ALREADY_EXISTS {
                if mutex.is_null() {
                    // Better two of them than none.
                    let error = std::io::Error::from_raw_os_error(error as i32);
                    problems::note(&format!("GitGud cannot tell whether it runs already: {error}"));
                }
                let instance = Instance::new(Handle(mutex), names.clone());
                let args = args.iter().skip(1).map(|arg| arg.to_string_lossy().into_owned());
                instance.inbox.add(args.collect(), &cwd);
                return Acquired::First(instance);
            }
            // While anybody has it open, the name stays taken.
            drop(Handle(mutex));

            if let Some(done) = hand_over(names, &encode(&args, &cwd), &send) {
                return done;
            }
            // It is just starting or just ending.
            if start.elapsed() > LIMIT {
                return silent(None);
            }
            sleep(PAUSE);
        }
    }

    /// `None` while there is no window to give the message to.
    pub(super) fn hand_over(
        names: &Names,
        message: &[u8],
        send: &impl Fn(HWND, &[u8]) -> Answer,
    ) -> Option<Acquired> {
        let window = find_window(names)?;
        match send(window, message) {
            Answer::Taken => Some(Acquired::Forwarded),
            Answer::Refused => Some(Acquired::Elevated),
            Answer::Gone => None,
            Answer::None => Some(silent(Some(window))),
        }
    }

    fn silent(window: Option<HWND>) -> Acquired {
        problems::note("GitGud runs already, but does not answer a second start");
        Acquired::Silent(window.and_then(Owner::of))
    }

    pub(super) fn find_window(names: &Names) -> Option<HWND> {
        let (class, title) = (wide(&names.class), wide(&names.window));
        // SAFETY: both end with a zero and live as long as the call.
        let window = unsafe { FindWindowExW(null_mut(), null_mut(), class.as_ptr(), title.as_ptr()) };
        (!window.is_null()).then_some(window)
    }

    pub(super) enum Answer {
        Taken,
        Refused,
        /// The window went away meanwhile.
        Gone,
        None,
    }

    pub(super) fn send(window: HWND, bytes: &[u8]) -> Answer {
        let message = COPYDATASTRUCT {
            dwData: SEPARATED_BY_NUL,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut c_void,
        };
        // SAFETY: `message` and what it points to live until the call returns,
        // which is as long as the other process may read them. A window that is
        // gone is an error and nothing worse.
        unsafe {
            // Only the program the user has just started may come to the front.
            // It passes that on.
            AllowSetForegroundWindow(process_of(window));
            let (data, limit) = (&message as *const COPYDATASTRUCT as LPARAM, LIMIT.as_millis() as u32);
            let mut answer = 0;
            if SendMessageTimeoutW(window, WM_COPYDATA, 0, data, SMTO_NORMAL, limit, &mut answer) != 0 {
                // A window that goes away before it has looked at the message
                // counts as an answer too, but nobody has said yes. Every
                // version says 1.
                return if answer == 1 { Answer::Taken } else { Answer::Gone };
            }
            match GetLastError() {
                ERROR_ACCESS_DENIED => Answer::Refused,
                _ if IsWindow(window) == 0 => Answer::Gone,
                _ => Answer::None,
            }
        }
    }

    fn process_of(window: HWND) -> u32 {
        let mut process = 0;
        // SAFETY: an out-parameter that lives as long as the call.
        unsafe { GetWindowThreadProcessId(window, &mut process) };
        process
    }

    /// The process of a GitGud that does not answer.
    pub struct Owner(Handle);

    impl Owner {
        /// Only for a process that is a GitGud by its name: this is about to be
        /// ended, and any program can make a window like ours.
        fn of(window: HWND) -> Option<Self> {
            let owner = Self::open(process_of(window))?;
            let (mut path, mut length) = ([0u16; 1024], 1024);
            // SAFETY: `path` has room for `length` characters.
            if unsafe { QueryFullProcessImageNameW(owner.0 .0, 0, path.as_mut_ptr(), &mut length) } == 0 {
                return None;
            }
            let path = PathBuf::from(String::from_utf16_lossy(&path[..length as usize]));
            let name = path.file_name()?.to_string_lossy().to_lowercase();
            ["gitgud.exe", "gitgud-native.exe"].contains(&&*name).then_some(owner)
        }

        pub(in crate::lifecycle) fn open(process: u32) -> Option<Self> {
            let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
            // SAFETY: no pointers. The handle is ours.
            let process = unsafe { OpenProcess(rights, 0, process) };
            (!process.is_null()).then_some(Self(Handle(process)))
        }

        /// Ends it, and tells whether it is gone.
        pub fn close(self) -> bool {
            // SAFETY: the handle is open and has the rights for both.
            unsafe {
                TerminateProcess(self.0 .0, 1);
                WaitForSingleObject(self.0 .0, 5000) == WAIT_OBJECT_0
            }
        }
    }

    /// The window that further starts look for. It is never shown.
    fn open_window(names: &Names, inbox: Rc<Inbox>) -> HWND {
        let (class, title) = (wide(&names.class), wide(&names.window));
        // SAFETY: the texts end with a zero and live as long as the calls. The
        // window owns one count of `inbox`, which it gives back when it goes.
        unsafe {
            let module = GetModuleHandleW(null());
            RegisterClassExW(&WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(window_proc),
                hInstance: module,
                lpszClassName: class.as_ptr(),
                ..Default::default()
            });
            // Not a message-only window: older versions would not find that.
            let window = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                module,
                null(),
            );
            if !window.is_null() {
                SetWindowLongPtrW(window, GWLP_USERDATA, Rc::into_raw(inbox) as isize);
            }
            window
        }
    }

    unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        // SAFETY: null, or the count of `open_window` that is given back below.
        let inbox = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *const Inbox;
        match message {
            WM_COPYDATA if !inbox.is_null() => {
                // SAFETY: a count of our own, because the window may be closed
                // while `tell` runs. Windows has copied the data into this
                // process for the time of the message.
                let (inbox, start) = unsafe {
                    Rc::increment_strong_count(inbox);
                    let data = &*(l as *const COPYDATASTRUCT);
                    let bytes = match data.lpData.is_null() {
                        true => &[],
                        false => std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize),
                    };
                    (Rc::from_raw(inbox), decode(data.dwData, bytes))
                };
                if let Some((cwd, args)) = start {
                    // A crash must not leave this function; it has been noted.
                    let _ = catch_unwind(AssertUnwindSafe(|| {
                        inbox.add(args, &cwd);
                        inbox.tell();
                    }));
                }
                1
            }
            WM_NCDESTROY if !inbox.is_null() => {
                // SAFETY: the last message; nobody uses the pointer again.
                unsafe {
                    SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                    drop(Rc::from_raw(inbox));
                    DefWindowProcW(window, message, w, l)
                }
            }
            // SAFETY: passed on as it came.
            _ => unsafe { DefWindowProcW(window, message, w, l) },
        }
    }
}

/// GitGud only runs on Windows; this lets its core be compiled elsewhere.
#[cfg(not(windows))]
mod elsewhere {
    pub struct Owner;

    impl Owner {
        pub fn close(self) -> bool {
            false
        }
    }

    pub struct Instance(pub(super) std::cell::RefCell<Vec<String>>);

    impl Instance {
        pub fn targets(&self) -> Vec<String> {
            self.0.take()
        }

        pub fn on_start(&self, call: impl Fn(Vec<String>) + 'static) {
            call(self.targets());
        }

        pub fn leave(&self) {}

        pub fn come_back(&self) {}
    }

    pub struct Heir;

    impl Heir {
        pub fn new() -> Self {
            Self
        }

        pub fn take_over(self) -> Instance {
            Instance(Default::default())
        }
    }

    pub fn pass_on(_: &[String]) -> bool {
        false
    }
}
#[cfg(not(windows))]
pub(super) use elsewhere::{pass_on, Heir};
#[cfg(not(windows))]
pub use elsewhere::{Instance, Owner};

#[cfg(not(windows))]
fn acquire_as(_: &Names, args: Vec<OsString>, cwd: PathBuf) -> Acquired {
    let args = args.iter().skip(1).map(|arg| arg.to_string_lossy().into_owned());
    Acquired::First(Instance(crate::links::open_targets(args, &cwd).into()))
}

#[cfg(test)]
#[path = "instance_tests.rs"]
mod tests;
