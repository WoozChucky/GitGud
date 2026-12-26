//! What a thread of a program does whenever it does something: its stack, looked
//! at a thousand times a second. For the search for a cause, not for the gate.

use std::collections::BTreeMap;
use std::ffi::CStr;
use std::time::{Duration, Instant};

use windows::core::PCSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::System::SystemInformation::IMAGE_FILE_MACHINE_AMD64;
use windows::Win32::System::Threading::*;

#[repr(align(16))]
struct Context(CONTEXT);

/// Prints which functions were on the stack in how many of the samples in which
/// the thread was not waiting.
pub fn take(process: u32, thread: u32, seconds: u64) {
    unsafe {
        let access = PROCESS_QUERY_INFORMATION | PROCESS_VM_READ;
        let (Ok(process), Ok(thread)) = (
            OpenProcess(access, false, process),
            OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, false, thread),
        ) else {
            return println!("samples: no access");
        };
        SymSetOptions(SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS);
        // The names of our own functions are in a file beside the program.
        let beside = crate::program::own_exe()
            .parent()
            .map(|folder| format!("{}\0", folder.display()))
            .unwrap_or_default();
        let _ = SymInitialize(process, PCSTR(beside.as_ptr()), true);
        let (mut all, mut busy) = (0u32, 0u32);
        let mut found = BTreeMap::<String, u32>::new();
        let end = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
            all += 1;
            let names = stack(process, thread);
            // Any call into the system waits or works; those that wait are known.
            let waits = ["MsgWaitForMultipleObjects", "NtUserGetMessage", "NtWaitFor", "NtUserMsgWait"];
            let Some(top) = names.first() else { continue };
            if waits.iter().any(|wait| top.contains(wait)) {
                continue;
            }
            busy += 1;
            let mut seen: Vec<&String> = names.iter().collect();
            seen.sort();
            seen.dedup();
            for name in seen {
                *found.entry(name.clone()).or_default() += 1;
            }
        }
        println!("samples: {all}, not waiting in {busy}");
        let mut found: Vec<_> = found.into_iter().collect();
        found.sort_by_key(|one| std::cmp::Reverse(one.1));
        for (name, count) in found.into_iter().take(45) {
            println!("  {count:>5}  {name}");
        }
        let _ = SymCleanup(process);
        let _ = CloseHandle(thread);
        let _ = CloseHandle(process);
    }
}

unsafe extern "system" fn table(process: HANDLE, at: u64) -> *mut std::ffi::c_void {
    SymFunctionTableAccess64(process, at)
}

unsafe extern "system" fn module(process: HANDLE, at: u64) -> u64 {
    SymGetModuleBase64(process, at)
}

unsafe fn stack(process: HANDLE, thread: HANDLE) -> Vec<String> {
    let mut context = Context(CONTEXT { ContextFlags: CONTEXT_FULL_AMD64, ..Default::default() });
    let mut places = Vec::new();
    if SuspendThread(thread) == u32::MAX {
        return Vec::new();
    }
    if GetThreadContext(thread, &mut context.0).is_ok() {
        let address = |offset: u64| ADDRESS64 { Offset: offset, Mode: AddrModeFlat, ..Default::default() };
        let mut frame = STACKFRAME64 {
            AddrPC: address(context.0.Rip),
            AddrFrame: address(context.0.Rbp),
            AddrStack: address(context.0.Rsp),
            ..Default::default()
        };
        while places.len() < 60
            && StackWalk64(
                u32::from(IMAGE_FILE_MACHINE_AMD64.0),
                process,
                thread,
                &mut frame,
                (&raw mut context.0).cast(),
                None,
                Some(table),
                Some(module),
                None,
            )
            .as_bool()
            && frame.AddrPC.Offset != 0
        {
            places.push(frame.AddrPC.Offset);
        }
    }
    ResumeThread(thread);
    places.into_iter().map(|place| name_of(process, place)).collect()
}

unsafe fn name_of(process: HANDLE, place: u64) -> String {
    #[repr(C)]
    struct Room(SYMBOL_INFO, [u8; 512]);
    let mut room = Room(
        SYMBOL_INFO { SizeOfStruct: size_of::<SYMBOL_INFO>() as u32, MaxNameLen: 500, ..Default::default() },
        [0; 512],
    );
    match SymFromAddr(process, place, None, &mut room.0) {
        Ok(()) => CStr::from_ptr(room.0.Name.as_ptr()).to_string_lossy().into_owned(),
        Err(_) => format!("{place:#x}"),
    }
}
