//! Git binary resolution (Phase 6 part 6n): system-git-first
//! with a bundled fallback, closing the Phase 0 "bundled-git detection"
//! placeholder.
//!
//! Chain: `GUD_GIT_BIN` override (if set and an existing file) → PATH
//! walk → Windows common locations → the git bundled beside the
//! executable by the installer's optional bundled-git step (`<exe dir>\
//! git\cmd\git.exe`, Windows only) → `None`.
//!
//! Callers decide the `None` fallback: [`GitExecutor::system`] keeps
//! today's behavior (a bare `git`, resolved at spawn time, with the
//! usual error surface) so nothing regresses on machines without git.

use std::env;
use std::path::{Path, PathBuf};

/// Environment override for the git binary. The user seam until a
/// settings field exists (settings UI deferred).
pub const GIT_BIN_ENV: &str = "GUD_GIT_BIN";

/// Every git binary candidate, in resolution order:
///
/// 1. PATH walk - `git.exe` then `git` per entry, entries in order;
/// 2. Windows common locations (Program Files, Program Files (x86),
///    `%LOCALAPPDATA%\Programs`, chocolatey, scoop shims);
/// 3. the bundled git beside the executable (Windows only - the
///    installer option; macOS/Linux use system/brew git).
///
/// Candidates may or may not exist; [`resolve_git_bin_with`] picks the
/// first that does. Order is observable for tests (PATH first, bundled
/// last).
pub fn git_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();

    // 1. PATH walk.
    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            #[cfg(windows)]
            out.push(dir.join("git.exe"));
            out.push(dir.join("git"));
        }
    }

    // 2. Windows common locations.
    #[cfg(windows)]
    for dir in common_git_dirs() {
        out.push(dir.join("git.exe"));
    }

    // 3. Bundled git beside the executable (installer option).
    #[cfg(windows)]
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            out.push(dir.join("git").join("cmd").join("git.exe"));
        }
    }

    out
}

/// Well-known Git-for-Windows install locations (Windows only).
#[cfg(windows)]
fn common_git_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let specs: [(&str, &[&str]); 5] = [
        ("ProgramFiles", &["Git", "cmd"]),
        ("ProgramFiles(x86)", &["Git", "cmd"]),
        ("LOCALAPPDATA", &["Programs", "Git", "cmd"]),
        ("PROGRAMDATA", &["chocolatey", "bin"]),
        ("USERPROFILE", &["scoop", "shims"]),
    ];
    for (var, sub) in specs {
        if let Ok(base) = env::var(var) {
            let mut p = PathBuf::from(base);
            for part in sub {
                p.push(part);
            }
            dirs.push(p);
        }
    }
    dirs
}

/// Resolve the git binary: `override_bin` (when set and an existing
/// file) wins; otherwise the first existing candidate from
/// [`git_candidates`]. A set-but-missing override falls through to the
/// chain (the caller logs; it is not fatal). `None` means "nothing
/// found" - callers fall back (see module docs).
pub fn resolve_git_bin_with(override_bin: Option<&Path>) -> Option<PathBuf> {
    if let Some(bin) = override_bin {
        if bin.is_file() {
            return Some(bin.to_path_buf());
        }
    }
    git_candidates().into_iter().find(|p| p.is_file())
}

/// [`resolve_git_bin_with`] with the [`GIT_BIN_ENV`] override read from
/// the environment.
pub fn resolve_git_bin() -> Option<PathBuf> {
    let override_bin = env::var_os(GIT_BIN_ENV).filter(|v| !v.is_empty()).map(PathBuf::from);
    resolve_git_bin_with(override_bin.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn override_wins_when_it_is_an_existing_file() {
        let dir = tempfile::TempDir::new().unwrap();
        let fake = dir.path().join("my-git.exe");
        std::fs::write(&fake, b"").unwrap();
        assert_eq!(resolve_git_bin_with(Some(&fake)), Some(fake));
    }

    #[test]
    fn missing_override_falls_through_to_the_chain() {
        let dir = tempfile::TempDir::new().unwrap();
        let missing = dir.path().join("nope.git");
        assert_eq!(resolve_git_bin_with(Some(&missing)), resolve_git_bin_with(None),);
    }

    #[test]
    fn chain_finds_a_real_git() {
        // The whole test suite requires a real git; resolution must
        // find it (PATH or common locations) on any dev machine.
        let bin = resolve_git_bin_with(None).expect("git resolvable");
        assert!(bin.is_file());
        let name = bin.file_name().unwrap().to_string_lossy().to_string();
        assert!(name == "git" || name == "git.exe", "{name}");
    }

    #[test]
    fn candidates_end_with_the_bundled_git() {
        let candidates = git_candidates();
        assert!(!candidates.is_empty());
        #[cfg(windows)]
        {
            // Order is observable: PATH/common first, bundled last
            // (hermetic - derived from current_exe, not machine state).
            let exe = env::current_exe().unwrap();
            let expected = exe.parent().unwrap().join("git").join("cmd").join("git.exe");
            assert_eq!(candidates.last().unwrap(), &expected);
        }
    }
}
