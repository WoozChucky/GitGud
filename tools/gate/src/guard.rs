//! Puts back who opens `gitgud://` links when the script that wanted to do so
//! was killed. The web program writes that key at every start.

use std::path::Path;
use std::process::Command;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE};

const KEY: &str = r"HKCU\Software\Classes\gitgud";

/// Waits until a process has ended, whichever way.
pub fn wait_for(process: u32) {
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, process) {
            WaitForSingleObject(handle, INFINITE);
            let _ = CloseHandle(handle);
        }
    }
}

/// `guard PROCESS FILE`: the file is what the key was before, empty when there
/// was none. The script deletes it once the key is right again.
pub fn guard(args: &[String]) -> Result<(), String> {
    let [process, file] = args else { return Err("too few arguments".into()) };
    wait_for(process.parse().map_err(|_| "that is no process")?);
    let Ok(before) = std::fs::metadata(file) else { return Ok(()) };
    let reg = |what: &[&str]| {
        Command::new("reg.exe").args(what).output().is_ok_and(|output| output.status.success())
    };
    // An import alone would leave what has been added.
    let _ = reg(&["delete", KEY, "/f"]);
    let done = if before.len() == 0 { true } else { reg(&["import", file]) };
    if done {
        std::fs::remove_file(Path::new(file)).map_err(|e| e.to_string())?;
    }
    Ok(())
}
