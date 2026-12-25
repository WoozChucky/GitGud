//! What else the computer does during a run: processor time of all programs that
//! do not belong to the measurement, keys and mouse of the user, and power.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::{json, Value};
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Threading::{GetActiveProcessorCount, ALL_PROCESSOR_GROUPS};
use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

use crate::program::round;
use crate::screen::{ms, now};

/// Others may use this much of the whole computer, on average and in one second.
pub const LIMIT_AVERAGE: f64 = 5.;
pub const LIMIT_SECOND: f64 = 15.;

/// These work because something is drawn or read, so also for what is measured.
const SYSTEM: [&str; 4] = ["dwm.exe", "System", "csrss.exe", "Interrupts"];

struct One {
    parent: u32,
    name: String,
    /// Processor time in milliseconds.
    used: f64,
}

/// What Windows knows of all processes. This needs no rights, unlike asking each
/// process.
fn table() -> Option<Vec<u64>> {
    let mut room = vec![0u64; 1 << 17];
    let mut needed = 0;
    unsafe {
        loop {
            let size = (room.len() * 8) as u32;
            let status = NtQuerySystemInformation(
                SystemProcessInformation,
                room.as_mut_ptr().cast(),
                size,
                &mut needed,
            );
            if status.is_ok() {
                return Some(room);
            }
            if room.len() > 1 << 24 {
                return None;
            }
            room.resize(room.len() * 2, 0);
        }
    }
}

/// A thread of a process: its processor time in milliseconds, and how often it
/// was given a processor, which is how often something woke it.
#[derive(Clone, Copy)]
pub struct Thread {
    pub used: f64,
    pub woken: u32,
}

/// How fast the counter runs in which Windows counts the cycles of a program. It
/// does not depend on how fast the processor is at the moment.
pub fn cycles_per_ms() -> f64 {
    static RATE: OnceLock<f64> = OnceLock::new();
    *RATE.get_or_init(|| {
        let read = || (unsafe { std::arch::x86_64::_rdtsc() }, now());
        let from = read();
        std::thread::sleep(Duration::from_millis(300));
        let to = read();
        (to.0 - from.0) as f64 / ms(from.1, to.1)
    })
}

pub fn threads(process: u32) -> BTreeMap<u32, Thread> {
    let Some(room) = table() else { return BTreeMap::new() };
    let mut at = room.as_ptr().cast::<u8>();
    unsafe {
        while at.add(80).cast::<u64>().read() as u32 != process {
            match at.cast::<u32>().read() {
                0 => return BTreeMap::new(),
                next => at = at.add(next as usize),
            }
        }
        let count = at.add(4).cast::<u32>().read() as usize;
        let one = |index: usize| {
            let at = at.add(256 + index * 80);
            let id = at.add(48).cast::<u64>().read() as u32;
            (id, Thread { used: thread_ms(id), woken: at.add(64).cast::<u32>().read() })
        };
        (0..count).map(one).collect()
    }
}

/// By cycles, as in [`crate::program::Program::processor_each`].
fn thread_ms(id: u32) -> f64 {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenThread, THREAD_QUERY_LIMITED_INFORMATION};
    let mut cycles = 0;
    unsafe {
        let Ok(thread) = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, id) else { return 0. };
        let _ = QueryThreadCycleTime(thread, &mut cycles);
        let _ = CloseHandle(thread);
    }
    cycles as f64 / cycles_per_ms()
}

/// The name a program has given to one of its threads.
pub fn thread_name(id: u32) -> String {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        GetThreadDescription, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let Ok(thread) = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, id) else {
            return String::new();
        };
        let name = GetThreadDescription(thread).ok().and_then(|name| name.to_string().ok());
        let _ = CloseHandle(thread);
        name.unwrap_or_default()
    }
}

/// Every process with its processor time.
fn everything() -> BTreeMap<u32, One> {
    let Some(room) = table() else { return BTreeMap::new() };
    unsafe {
        let mut all = BTreeMap::new();
        let mut at = room.as_ptr().cast::<u8>();
        loop {
            let number = |offset: usize| at.add(offset).cast::<i64>().read_unaligned();
            let (user, kernel, id, parent) = (number(40), number(48), number(80) as u32, number(88) as u32);
            let (length, text) = (at.add(56).cast::<u16>().read(), number(64) as *const u16);
            let name = match (id, text.is_null()) {
                (0, _) => "Idle".into(),
                (_, true) => "Interrupts".into(),
                _ => String::from_utf16_lossy(std::slice::from_raw_parts(text, length as usize / 2)),
            };
            all.insert(id, One { parent, name, used: (user + kernel) as f64 / 1e4 });
            match at.cast::<u32>().read() {
                0 => return all,
                next => at = at.add(next as usize),
            }
        }
    }
}

fn last_input() -> u32 {
    let mut info = LASTINPUTINFO { cbSize: 8, dwTime: 0 };
    unsafe {
        let _ = GetLastInputInfo(&mut info);
    }
    info.dwTime
}

pub fn on_mains() -> bool {
    let mut power = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut power).is_ok() && power.ACLineStatus != 0 }
}

/// Notes every second what others do, until `end`.
pub struct Load {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Value>,
}

impl Load {
    pub fn start() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        Self { stop, thread: std::thread::spawn(move || note(&stopped)) }
    }

    pub fn end(self) -> Value {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.join().unwrap_or(Value::Null)
    }
}

/// The same for a moment in which nothing is measured.
pub fn look(milliseconds: u64) -> Value {
    let load = Load::start();
    std::thread::sleep(Duration::from_millis(milliseconds));
    load.end()
}

fn note(stop: &AtomicBool) -> Value {
    let cores = f64::from(unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) });
    let (mut before, mut at, mut input) = (everything(), now(), last_input());
    let first = at;
    let mut used = BTreeMap::<String, f64>::new();
    let (mut seconds, mut system, mut touched) = (Vec::new(), 0., 0);
    let mut last = false;
    while !last {
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(20));
            last = stop.load(Ordering::Relaxed);
            if last {
                break;
            }
        }
        let (all, time, touch) = (everything(), now(), last_input());
        let passed = ms(at, time);
        if passed < 200. && !seconds.is_empty() {
            break;
        }
        // This tool, and all it has started.
        let mut ours = BTreeSet::from([std::process::id()]);
        loop {
            let more: Vec<u32> = all
                .iter()
                .filter(|(id, one)| !ours.contains(id) && ours.contains(&one.parent))
                .map(|(id, _)| *id)
                .collect();
            if more.is_empty() {
                break;
            }
            ours.extend(more);
        }
        let mut others = 0.;
        for (id, one) in all.iter().filter(|(id, _)| **id != 0 && !ours.contains(id)) {
            let old = before.get(id).filter(|old| old.name == one.name).map_or(0., |old| old.used);
            let new = one.used - old;
            // Of one that has just been seen first, nobody knows when it was used.
            if new <= 0. || (old == 0. && new > passed * cores) {
                continue;
            }
            *used.entry(one.name.clone()).or_default() += new;
            if SYSTEM.contains(&one.name.as_str()) {
                system += new;
            } else {
                others += new;
            }
        }
        seconds.push(round(others / passed / cores * 100.));
        touched += u32::from(touch != input);
        (before, at, input) = (all, time, touch);
    }
    let passed = ms(first, at).max(1.);
    let average = round(seconds.iter().sum::<f64>() / seconds.len().max(1) as f64);
    let most = seconds.iter().copied().fold(0., f64::max);
    let mut top: Vec<(String, f64)> =
        used.into_iter().map(|(name, used)| (name, round(used / passed * 100.))).collect();
    top.sort_by(|a, b| b.1.total_cmp(&a.1));
    top.truncate(6);
    let mut why = Vec::new();
    if average > LIMIT_AVERAGE {
        why.push(format!("others used {average} % of the computer"));
    }
    if most > LIMIT_SECOND {
        why.push(format!("others used {most} % of the computer for a second"));
    }
    if touched > 0 {
        why.push(format!("mouse or keyboard were used in {touched} seconds"));
    }
    if !on_mains() {
        why.push("on battery".into());
    }
    json!({
        "others_percent": average,
        "others_percent_worst_second": most,
        "screen_and_system_percent_of_a_core": round(system / passed * 100.),
        "busiest_percent_of_a_core": top.iter().map(|(name, used)| (name.clone(), json!(used))).collect::<serde_json::Map<_, _>>(),
        "seconds_with_input_of_the_user": touched,
        "disturbed": why,
    })
}
