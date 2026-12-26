//! Whether anything runs in a shell.

/// What Windows tells about a process.
struct Process {
    id: u32,
    parent: u32,
    name: String,
}

/// Whether one of these shells has started a program that still runs. Yes as
/// well when Windows does not tell.
#[cfg(windows)]
pub fn have_programs(shells: &[u32]) -> bool {
    !shells.is_empty() && all().is_none_or(|all| shells.iter().any(|shell| has_program(*shell, &all)))
}

/// Unknown elsewhere, and GitGud only runs on Windows.
#[cfg(not(windows))]
pub fn have_programs(shells: &[u32]) -> bool {
    !shells.is_empty()
}

/// A shell within the shell is none: `bash.exe` of Git for Windows starts the
/// real one, and whoever typed `cmd` twice has lost nothing yet.
fn has_program(shell: u32, all: &[Process]) -> bool {
    let Some(name) = all.iter().find(|process| process.id == shell).map(|process| &process.name) else {
        return false; // it has ended
    };
    let (mut shells, mut next) = (vec![shell], 0);
    while let Some(parent) = shells.get(next).copied() {
        next += 1;
        for child in all.iter().filter(|process| process.parent == parent) {
            if !child.name.eq_ignore_ascii_case(name) {
                return true;
            }
            // Numbers are used again, so they may go round in a circle.
            if !shells.contains(&child.id) {
                shells.push(child.id);
            }
        }
    }
    false
}

#[cfg(windows)]
fn all() -> Option<Vec<Process>> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };

    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut all = Vec::new();
    // SAFETY: `entry` says how large it is and lives as long as the calls; the
    // handle is ours and closed once.
    unsafe {
        let list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if list == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut is_there = Process32FirstW(list, &mut entry) != 0;
        while is_there {
            let end = entry.szExeFile.iter().position(|unit| *unit == 0).unwrap_or(entry.szExeFile.len());
            all.push(Process {
                id: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                name: String::from_utf16_lossy(&entry.szExeFile[..end]),
            });
            is_there = Process32NextW(list, &mut entry) != 0;
        }
        CloseHandle(list);
    }
    (!all.is_empty()).then_some(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_in_a_shell_is_no_program() {
        let all = |all: &[(u32, u32, &str)]| -> Vec<Process> {
            all.iter().map(|&(id, parent, name)| Process { id, parent, name: name.into() }).collect()
        };
        let idle = all(&[(1, 9, "bash.exe"), (2, 1, "Bash.exe"), (3, 9, "vim.exe"), (9, 2, "bash.exe")]);
        assert!(!has_program(1, &idle[..3]));
        assert!(has_program(1, &idle), "it is found through a circle");
        assert!(has_program(1, &all(&[(1, 9, "bash.exe"), (2, 1, "bash.exe"), (3, 2, "vim.exe")])));
        assert!(!has_program(7, &idle));
    }
}
