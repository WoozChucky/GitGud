//! Starts a program, finds out what belongs to it, and gives it mouse and
//! keyboard without touching those of the user.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use windows::core::{BOOL, HSTRING, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, FILETIME, HANDLE, HWND, LPARAM, POINT, RECT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::WindowsProgramming::QueryProcessCycleTime;
use windows::Win32::UI::Input::KeyboardAndMouse::{MapVirtualKeyW, MAPVK_VK_TO_VSC};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::load;
use crate::screen::now;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Web,
    Native,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Web => "web",
            Kind::Native => "native",
        }
    }
}

/// A program that was started, with everything it has started itself. All of it
/// is in a job, which Windows ends when this tool ends, however that happens.
pub struct Program {
    pub kind: Kind,
    pub id: u32,
    pub started: i64,
    pub window: HWND,
    /// The window that gets mouse and keyboard; WebView2 has one of its own.
    pub inner: HWND,
    process: HANDLE,
    job: HANDLE,
}

impl Program {
    pub fn start(kind: Kind, exe: &Path, folder: &Path, vars: &[(&str, String)]) -> Result<Self, String> {
        Self::start_with(kind, exe, "", folder, vars)
    }

    pub fn start_with(
        kind: Kind,
        exe: &Path,
        arguments: &str,
        folder: &Path,
        vars: &[(&str, String)],
    ) -> Result<Self, String> {
        let mut all: BTreeMap<String, String> =
            std::env::vars().filter(|(name, _)| !name.starts_with("GUD_")).collect();
        for (name, value) in vars {
            all.insert((*name).into(), value.clone());
        }
        let mut block: Vec<u16> = Vec::new();
        for (name, value) in &all {
            block.extend(format!("{name}={value}").encode_utf16().chain([0]));
        }
        block.push(0);
        let mut line: Vec<u16> =
            format!("\"{}\" {arguments}", exe.display()).encode_utf16().chain([0]).collect();
        let startup = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut info = PROCESS_INFORMATION::default();
        unsafe {
            let job = CreateJobObjectW(None, None).map_err(|e| e.to_string())?;
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                std::mem::size_of_val(&limits) as u32,
            )
            .map_err(|e| e.to_string())?;
            let started = now();
            // Suspended until it is in the job, which takes some hundredths of a
            // millisecond.
            CreateProcessW(
                &HSTRING::from(exe),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED,
                Some(block.as_ptr().cast::<c_void>()),
                &HSTRING::from(folder),
                &startup,
                &mut info,
            )
            .map_err(|e| format!("{} does not start: {e}", exe.display()))?;
            let assigned = AssignProcessToJobObject(job, info.hProcess);
            if let Err(problem) = assigned {
                let _ = TerminateProcess(info.hProcess, 1);
                return Err(format!("no job for the program: {problem}"));
            }
            let _ = AllowSetForegroundWindow(info.dwProcessId);
            ResumeThread(info.hThread);
            let _ = CloseHandle(info.hThread);
            Ok(Self {
                kind,
                id: info.dwProcessId,
                started,
                window: HWND::default(),
                inner: HWND::default(),
                process: info.hProcess,
                job,
            })
        }
    }

    pub fn is_running(&self) -> bool {
        unsafe { WaitForSingleObject(self.process, 0) != WAIT_OBJECT_0 }
    }

    /// Waits for its window and the one inside that takes the input.
    pub fn find_window(&mut self) -> Result<(), String> {
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            if !self.is_running() {
                return Err(format!("{} ended by itself", self.kind.name()));
            }
            if self.window.is_invalid() {
                self.window = windows_of(self.id).into_iter().next().unwrap_or_default();
            }
            if !self.window.is_invalid() {
                self.inner = match self.kind {
                    Kind::Native => self.window,
                    Kind::Web => page_window(self.window).unwrap_or_default(),
                };
                if !self.inner.is_invalid() {
                    return Ok(());
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Err(format!("the window of {} does not come", self.kind.name()))
    }

    /// Every process of the job.
    pub fn processes(&self) -> Vec<u32> {
        let mut room = vec![0usize; 1024];
        unsafe {
            let done = QueryInformationJobObject(
                Some(self.job),
                JobObjectBasicProcessIdList,
                room.as_mut_ptr().cast(),
                (room.len() * 8) as u32,
                None,
            );
            if done.is_err() {
                return Vec::new();
            }
            let list = &*room.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>();
            let ids = std::slice::from_raw_parts(
                list.ProcessIdList.as_ptr(),
                list.NumberOfProcessIdsInList as usize,
            );
            ids.iter().map(|id| *id as u32).collect()
        }
    }

    /// Processor time of everything in the job so far in milliseconds, also of
    /// what has ended, and how many processes there have been.
    pub fn processor(&self) -> (f64, u32) {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        unsafe {
            let _ = QueryInformationJobObject(
                Some(self.job),
                JobObjectBasicAccountingInformation,
                (&raw mut info).cast(),
                std::mem::size_of_val(&info) as u32,
                None,
            );
        }
        ((info.TotalUserTime + info.TotalKernelTime) as f64 / 1e4, info.TotalProcesses)
    }

    /// The processor time of each process that runs now: as Windows counts it
    /// in ticks of the clock, 64 a second, and by the processor's own cycles.
    /// Whoever wakes for some microseconds, in step with the screen, is met by
    /// a tick far too often or never. Cycles are exact.
    pub fn processor_each(&self) -> BTreeMap<u32, [f64; 2]> {
        let one = |id: u32| unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
            let mut times = [FILETIME::default(); 4];
            let [created, ended, kernel, user] = &mut times;
            let mut cycles = 0;
            let done = GetProcessTimes(process, created, ended, kernel, user)
                .and_then(|()| QueryProcessCycleTime(process, &mut cycles));
            let _ = CloseHandle(process);
            done.ok()?;
            let number = |time: &FILETIME| {
                ((u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)) as f64 / 1e4
            };
            Some((id, [number(&times[2]) + number(&times[3]), cycles as f64 / load::cycles_per_ms()]))
        };
        self.processes().into_iter().filter_map(one).collect()
    }

    pub fn processor_ms(&self) -> f64 {
        self.processor().0
    }

    /// The memory of every process, in groups: the program itself, WebView2,
    /// Git and helpers, the console host, and the shell of a terminal.
    pub fn memory(&self) -> Value {
        let (known, mut each, mut sums) = (snapshot(), Vec::new(), BTreeMap::<&str, [f64; 2]>::new());
        let mut left_out = Vec::new();
        for id in self.processes() {
            let Some(process) = known.get(&id) else { continue };
            let group = match process.name.to_lowercase().as_str() {
                "gitgud.exe" | "gitgud-native.exe" => "program",
                "msedgewebview2.exe" => "webview2",
                "conhost.exe" | "openconsole.exe" => "console",
                "gate.exe" | "cmd.exe" | "pwsh.exe" | "powershell.exe" | "bash.exe" => "shell",
                _ => "helpers",
            };
            let Some((private, working)) = memory_of(id) else {
                left_out.push(id);
                continue;
            };
            let sum = sums.entry(group).or_default();
            (sum[0], sum[1]) = (sum[0] + private, sum[1] + working);
            each.push(json!({ "id": id, "parent": process.parent, "name": process.name, "group": group,
                "private_mb": round(private), "private_ws_mb": round(working) }));
        }
        // The shell is what the user runs, not a part of GitGud.
        let total = |at: usize| {
            sums.iter().filter(|(group, _)| **group != "shell").map(|(_, sum)| sum[at]).sum::<f64>()
        };
        json!({
            "private_mb": round(total(0)),
            "private_ws_mb": round(total(1)),
            "groups": sums.iter().map(|(group, sum)| (group.to_string(), json!([round(sum[0]), round(sum[1])]))).collect::<serde_json::Map<_, _>>(),
            "outside_of_the_job": self.strangers(&known),
            "left_out": left_out,
            "processes": each,
        })
    }

    /// What the chain of parents finds and the job does not. Should be empty.
    fn strangers(&self, known: &BTreeMap<u32, Process>) -> Vec<u32> {
        let mut family = vec![self.id];
        let mut at = 0;
        while at < family.len() {
            let parent = family[at];
            let more =
                known.iter().filter(|(id, p)| p.parent == parent && !family.contains(id)).map(|(id, _)| *id);
            let more: Vec<u32> = more.collect();
            family.extend(more);
            at += 1;
        }
        let ours = self.processes();
        family.into_iter().filter(|id| !ours.contains(id)).collect()
    }

    pub fn client(&self) -> RECT {
        let (mut size, mut corner) = (RECT::default(), POINT::default());
        unsafe {
            let _ = GetClientRect(self.window, &mut size);
            let _ = ClientToScreen(self.window, &mut corner);
        }
        RECT { left: corner.x, top: corner.y, right: corner.x + size.right, bottom: corner.y + size.bottom }
    }

    fn post(&self, message: u32, first: usize, second: isize) {
        // A full queue is told by the check of what has arrived.
        unsafe {
            let _ = PostMessageW(Some(self.inner), message, WPARAM(first), LPARAM(second));
        }
    }

    /// The place inside of the window as the message wants it.
    fn place(&self, x: i32, y: i32) -> isize {
        ((y << 16) | (x & 0xffff)) as isize
    }

    pub fn mouse_to(&self, x: i32, y: i32) {
        self.post(WM_MOUSEMOVE, 0, self.place(x, y));
    }

    /// Presses and lets go. Returns when the button went down.
    pub fn click(&self, x: i32, y: i32) -> i64 {
        self.mouse_to(x, y);
        std::thread::sleep(Duration::from_millis(30));
        let at = now();
        self.post(WM_LBUTTONDOWN, 1, self.place(x, y));
        self.post(WM_LBUTTONUP, 0, self.place(x, y));
        at
    }

    /// The same with the other button, for a menu.
    pub fn right_click(&self, x: i32, y: i32) {
        self.mouse_to(x, y);
        std::thread::sleep(Duration::from_millis(30));
        self.post(WM_RBUTTONDOWN, 2, self.place(x, y));
        self.post(WM_RBUTTONUP, 0, self.place(x, y));
    }

    /// Turns the wheel; 120 is one notch, and less than 0 is down.
    pub fn wheel(&self, x: i32, y: i32, by: i32) {
        let client = self.client();
        // The innermost window of WebView2 handles a posted wheel message and
        // Windows gives it to the window around it as well: the page would get
        // each turn twice. That window alone gives it once.
        let to = match self.kind {
            Kind::Web => unsafe { GetParent(self.inner) }.unwrap_or(self.inner),
            Kind::Native => self.inner,
        };
        let turn = WPARAM((by as i16 as u16 as usize) << 16);
        unsafe {
            let _ = PostMessageW(
                Some(to),
                WM_MOUSEWHEEL,
                turn,
                LPARAM(self.place(client.left + x, client.top + y)),
            );
        }
    }

    /// A key as the keyboard gives it: the program makes the letter of it.
    pub fn key(&self, code: u16) -> i64 {
        let scan = unsafe { MapVirtualKeyW(u32::from(code), MAPVK_VK_TO_VSC) } as isize;
        let at = now();
        self.post(WM_KEYDOWN, code as usize, 1 | scan << 16);
        self.post(WM_KEYUP, code as usize, (0xC000_0001_u32 as i32 as isize) | scan << 16);
        at
    }

    pub fn is_in_front(&self) -> bool {
        unsafe { GetForegroundWindow() == self.window }
    }

    /// Above the windows of others, also of those that come later.
    pub fn keep_on_top(&self) {
        unsafe {
            let _ = SetWindowPos(
                self.window,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    /// Whether nothing of anybody else lies on this part of the screen.
    pub fn is_uncovered(&self, area: RECT) -> bool {
        let ours = self.processes();
        (0..=4).all(|x| {
            (0..=4).all(|y| {
                let at = POINT {
                    x: area.left + (area.right - area.left - 1) * x / 4,
                    y: area.top + (area.bottom - area.top - 1) * y / 4,
                };
                let mut owner = 0;
                unsafe { GetWindowThreadProcessId(WindowFromPoint(at), Some(&mut owner)) };
                ours.contains(&owner)
            })
        })
    }

    /// Closes it as a user does and waits until everything is gone.
    /// Returns what had to be ended by force.
    pub fn close(self) -> Result<usize, String> {
        unsafe {
            let _ = PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        let end = Instant::now() + Duration::from_secs(8);
        while Instant::now() < end && !self.processes().is_empty() {
            std::thread::sleep(Duration::from_millis(20));
        }
        let left = self.processes().len();
        let mut code = 0;
        unsafe {
            let _ = TerminateJobObject(self.job, 1);
            let _ = GetExitCodeProcess(self.process, &mut code);
        }
        if left == 0 && code != 0 {
            return Err(format!("{} ended with {code:#x}", self.kind.name()));
        }
        Ok(left)
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        unsafe {
            let _ = TerminateJobObject(self.job, 1);
            let _ = CloseHandle(self.job);
            let _ = CloseHandle(self.process);
        }
    }
}

pub fn round(value: f64) -> f64 {
    (value * 100.).round() / 100.
}

fn memory_of(id: u32) -> Option<(f64, f64)> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let mut counters = PROCESS_MEMORY_COUNTERS_EX2::default();
        let size = std::mem::size_of_val(&counters) as u32;
        counters.cb = size;
        let done = GetProcessMemoryInfo(process, (&raw mut counters).cast(), size);
        let _ = CloseHandle(process);
        done.ok()?;
        let mb = |bytes: usize| bytes as f64 / 1048576.;
        Some((mb(counters.PrivateUsage), mb(counters.PrivateWorkingSetSize)))
    }
}

pub struct Process {
    pub parent: u32,
    pub name: String,
}

pub fn snapshot() -> BTreeMap<u32, Process> {
    let mut all = BTreeMap::new();
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return all };
        let mut entry =
            PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut entry).is_ok();
        while more {
            let end = entry.szExeFile.iter().position(|letter| *letter == 0).unwrap_or(260);
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            all.insert(entry.th32ProcessID, Process { parent: entry.th32ParentProcessID, name });
            more = Process32NextW(list, &mut entry).is_ok();
        }
        let _ = CloseHandle(list);
    }
    all
}

struct Search {
    process: u32,
    found: Vec<HWND>,
}

/// The windows of a process that can be seen, big ones only.
fn windows_of(process: u32) -> Vec<HWND> {
    unsafe extern "system" fn each(window: HWND, data: LPARAM) -> BOOL {
        let search = &mut *(data.0 as *mut Search);
        let (mut owner, mut cloaked, mut place) = (0, 0u32, RECT::default());
        GetWindowThreadProcessId(window, Some(&mut owner));
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        let _ = GetWindowRect(window, &mut place);
        if owner == search.process
            && IsWindowVisible(window).as_bool()
            && cloaked == 0
            && place.right - place.left > 400
        {
            search.found.push(window);
        }
        true.into()
    }
    let mut search = Search { process, found: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM((&raw mut search) as isize));
    }
    search.found
}

/// The window of Chromium inside of ours that gets mouse and keyboard.
fn page_window(window: HWND) -> Option<HWND> {
    unsafe extern "system" fn each(window: HWND, data: LPARAM) -> BOOL {
        let found = &mut *(data.0 as *mut Vec<(String, HWND)>);
        let mut name = [0; 64];
        let length = GetClassNameW(window, &mut name) as usize;
        found.push((String::from_utf16_lossy(&name[..length]), window));
        true.into()
    }
    let mut found: Vec<(String, HWND)> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(Some(window), Some(each), LPARAM((&raw mut found) as isize));
    }
    let by_name = |wanted: &str| found.iter().find(|(name, _)| name == wanted).map(|(_, window)| *window);
    by_name("Chrome_RenderWidgetHostHWND").or_else(|| by_name("Chrome_WidgetWin_1"))
}

pub fn child_windows(window: HWND) -> Vec<String> {
    unsafe extern "system" fn each(window: HWND, data: LPARAM) -> BOOL {
        let found = &mut *(data.0 as *mut Vec<String>);
        let (mut name, mut place) = ([0; 64], RECT::default());
        let length = GetClassNameW(window, &mut name) as usize;
        let _ = GetWindowRect(window, &mut place);
        found.push(format!("{} {:?} {place:?}", String::from_utf16_lossy(&name[..length]), window.0));
        true.into()
    }
    let mut found: Vec<String> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(Some(window), Some(each), LPARAM((&raw mut found) as isize));
    }
    found
}

/// Brings a window to the front although this tool is not there itself.
pub fn to_front(window: HWND) -> bool {
    unsafe {
        for _ in 0..20 {
            if GetForegroundWindow() == window {
                return true;
            }
            let other = GetWindowThreadProcessId(GetForegroundWindow(), None);
            let own = GetCurrentThreadId();
            let joined = other != 0 && other != own && AttachThreadInput(own, other, true).as_bool();
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            let _ = BringWindowToTop(window);
            let _ = SetForegroundWindow(window);
            if joined {
                let _ = AttachThreadInput(own, other, false);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        GetForegroundWindow() == window
    }
}

pub fn own_exe() -> PathBuf {
    std::env::current_exe().expect("this program has a path")
}
