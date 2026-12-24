//! Which program asks. One that asks the same again was given something wrong,
//! while another one can use the same answer.

use std::collections::HashMap;

/// A process: its parent and its name.
type Process = (u32, String);

/// The id of the program that asks, or 0 when that is unknown.
pub fn id() -> u32 {
    let processes = running();
    first(&processes, std::process::id()).unwrap_or(0)
}

/// The `ssh` that comes with Git starts its helper from a copy of itself, a new
/// one each time. So parents with one name are one program, and the first of
/// them is there until it ends.
fn first(processes: &HashMap<u32, Process>, own: u32) -> Option<u32> {
    let parent = |id: u32| processes.get(&id).map(|(parent, _)| *parent);
    let name = |id: u32| processes.get(&id).map(|(_, name)| name.to_lowercase());
    let mut asker = parent(own)?;
    let program = name(asker)?;
    // Ids are used again, so parents may lead in a circle.
    for _ in 0..processes.len() {
        match parent(asker) {
            Some(before) if before != asker && name(before).as_ref() == Some(&program) => asker = before,
            _ => break,
        }
    }
    Some(asker)
}

#[cfg(windows)]
fn running() -> HashMap<u32, Process> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };

    let mut processes = HashMap::new();
    // SAFETY: `entry` has its size set and lives as long as the calls, and the
    // list is closed once, after them.
    unsafe {
        let list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if list == INVALID_HANDLE_VALUE {
            return processes;
        }
        let mut entry =
            PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut entry);
        while more != 0 {
            let name = entry.szExeFile.split(|unit| *unit == 0).next().unwrap_or_default();
            processes
                .insert(entry.th32ProcessID, (entry.th32ParentProcessID, String::from_utf16_lossy(name)));
            more = Process32NextW(list, &mut entry);
        }
        CloseHandle(list);
    }
    processes
}

#[cfg(not(windows))]
fn running() -> HashMap<u32, Process> {
    HashMap::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_of_a_program_are_one() {
        let processes = |list: &[(u32, u32, &str)]| -> HashMap<u32, Process> {
            list.iter().map(|(id, parent, name)| (*id, (*parent, name.to_string()))).collect()
        };
        let running = processes(&[
            (1, 0, "git.exe"),
            (2, 1, "ssh.exe"),
            (3, 2, "SSH.EXE"),
            (4, 3, "gud-askpass.exe"),
            (5, 1, "git-remote-http.exe"),
            (6, 5, "gud-askpass.exe"),
            (7, 99, "gud-askpass.exe"),
            // The parent of the first has ended, and its id belongs to the last.
            (10, 12, "ssh.exe"),
            (11, 10, "ssh.exe"),
            (12, 11, "ssh.exe"),
            (13, 11, "gud-askpass.exe"),
        ]);
        assert_eq!(first(&running, 4), Some(2));
        assert_eq!(first(&running, 6), Some(5));
        assert_eq!(first(&running, 7), None);
        assert_eq!(first(&running, 8), None);
        assert!(first(&running, 13).is_some());
    }

    #[cfg(windows)]
    #[test]
    fn whoever_runs_this_is_found() {
        assert_ne!(id(), 0);
    }
}
