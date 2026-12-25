//! What a run of the native program leaves behind. While it runs it holds a
//! file; a normal end removes it. So the next start can tell what became of the
//! last run:
//!
//! - The file is locked: it still runs.
//! - It names a reason: it could not go on, and said why.
//! - It is from this sign-in to Windows: the program crashed, or was ended from
//!   outside.
//! - It is from an earlier one: the user signed out, or the computer was shut
//!   down or lost its power. Nobody knows of a fault of GitGud then.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Result, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::interface::Stage;

const FILE: &str = "native-alive.json";
/// What there is to say about a run that said nothing itself.
const CRASHED: &str = "it ended unexpectedly";
/// How long Windows may take to let go of the file of a run that just ended.
const PATIENCE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Mark {
    version: String,
    stage: Stage,
    /// The sign-in to Windows it ran in, see [`sign_in`].
    signed_in: String,
    failed: Option<String>,
}

impl Mark {
    /// Why the run ended badly, if it did and that says something about
    /// `version`.
    fn failure(self, version: &str, signed_in: &str) -> Option<(Stage, String)> {
        let crashed = !signed_in.is_empty() && self.signed_in == signed_in;
        let reason = self.failed.or_else(|| crashed.then(|| CRASHED.to_string()));
        reason.filter(|_| self.version == version).map(|reason| (self.stage, reason))
    }
}

/// The mark of a run that goes on. Dropping it without [`end`](Self::end) is
/// what a crash does.
pub struct Alive {
    path: PathBuf,
    /// Without a file nobody will know how this run ended.
    own: Mutex<(Mark, Option<File>)>,
}

impl Alive {
    pub(super) fn begin(folder: &Path, version: &str, signed_in: String) -> Self {
        let path = folder.join(FILE);
        let mark = Mark { version: version.into(), stage: Stage::Starting, signed_in, failed: None };
        let file = hold(&path);
        if let Err(e) = &file {
            eprintln!("GitGud: a crash of this run would go unnoticed: {e}");
        }
        let alive = Self { path, own: Mutex::new((mark, file.ok())) };
        alive.write(&mut alive.own());
        alive
    }

    fn own(&self) -> MutexGuard<'_, (Mark, Option<File>)> {
        self.own.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self, own: &mut (Mark, Option<File>)) {
        let (mark, Some(file)) = own else { return };
        let mut write = || -> Result<()> {
            let text = serde_json::to_vec(mark)?;
            file.rewind()?;
            file.write_all(&text)?;
            file.set_len(text.len() as u64)
        };
        if let Err(e) = write() {
            eprintln!("GitGud: {} cannot be written: {e}", self.path.display());
        }
    }

    pub(super) fn set_stage(&self, stage: Stage) {
        let mut own = self.own();
        own.0.stage = stage;
        self.write(&mut own);
    }

    /// This run cannot go on, and is about to end. The first reason counts. Also
    /// for a hook that hears of panics: it never waits.
    pub fn failed(&self, reason: &str) {
        let Ok(mut own) = self.own.try_lock() else { return };
        if own.0.failed.is_none() {
            own.0.failed = Some(reason.into());
            self.write(&mut own);
        }
    }

    /// A normal end, unless something [`failed`](Self::failed) before.
    pub fn end(self) {
        let own = self.own();
        if let (Mark { failed: None, .. }, Some(file)) = &*own {
            // An empty one says nothing either, should somebody else have it
            // open, such as a virus scanner.
            if let Err(e) = file.set_len(0).and(std::fs::remove_file(&self.path)) {
                eprintln!("GitGud: {} cannot be removed: {e}", self.path.display());
            }
        }
    }
}

/// Opens the file, locks it and empties it.
fn hold(path: &Path) -> Result<File> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut open = OpenOptions::new();
    let file = open.read(true).write(true).create(true).truncate(false).open(path)?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(TryLockError::Error(e)) => return Err(e),
            Err(TryLockError::WouldBlock) if start.elapsed() < PATIENCE => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(TryLockError::WouldBlock) => return Err(std::io::Error::other("another one runs")),
        }
    }
    file.set_len(0)?;
    Ok(file)
}

/// Looks after a run that left its mark and hands `note` how it ended, if that
/// was badly. The mark is gone afterwards, unless `note` could not remember it.
pub(super) fn left_behind(
    folder: &Path,
    version: &str,
    signed_in: impl FnOnce() -> String,
    note: impl FnOnce(Stage, &str) -> Result<()>,
) {
    let path = folder.join(FILE);
    let Ok(mut file) = OpenOptions::new().read(true).write(true).open(&path) else { return };
    if file.try_lock().is_err() {
        return; // it still runs
    }
    let mut text = Vec::new();
    // Damaged by the end of the computer: a program does not stop in the middle
    // of writing so little.
    let mark: Option<Mark> =
        file.read_to_end(&mut text).ok().and_then(|_| serde_json::from_slice(&text).ok());
    let failure = mark.and_then(|mark| mark.failure(version, &signed_in()));
    if failure.is_none_or(|(stage, reason)| note(stage, &reason).is_ok()) {
        let _ = std::fs::remove_file(&path);
    }
}

/// Whatever a run left behind is known already, or does not count any more.
pub(super) fn forget(folder: &Path) {
    left_behind(folder, "", String::new, |_, _| Ok(()));
}

/// Stands for the time from signing in to Windows to signing out. Another one
/// after every start of the computer, also after a quick one, for which Windows
/// only sleeps and goes on counting how long it runs. Empty when unknown.
#[cfg(windows)]
pub(super) fn sign_in() -> String {
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::Authentication::Identity::{
        LsaFreeReturnBuffer, LsaGetLogonSessionData, SECURITY_LOGON_SESSION_DATA,
    };
    use windows_sys::Win32::Security::{GetTokenInformation, TokenStatistics, TOKEN_QUERY, TOKEN_STATISTICS};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut statistics = TOKEN_STATISTICS::default();
    let (mut token, mut length): (HANDLE, u32) = (null_mut(), 0);
    let size = std::mem::size_of_val(&statistics) as u32;
    // SAFETY: `statistics` has the size that is named, everything lives as long
    // as the calls, and what Windows gives is given back.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return String::new();
        }
        let into = (&raw mut statistics).cast();
        let known = GetTokenInformation(token, TokenStatistics, into, size, &mut length) != 0;
        CloseHandle(token);
        let mut session: *mut SECURITY_LOGON_SESSION_DATA = null_mut();
        let id = statistics.AuthenticationId;
        if !known || LsaGetLogonSessionData(&id, &mut session) != 0 || session.is_null() {
            return String::new();
        }
        let time = (*session).LogonTime;
        LsaFreeReturnBuffer(session.cast());
        format!("{:x}-{:x}-{time:x}", id.HighPart, id.LowPart)
    }
}

#[cfg(not(windows))]
pub(super) fn sign_in() -> String {
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "today";

    fn begin(folder: &Path) -> Alive {
        Alive::begin(folder, "0.2.0", NOW.into())
    }

    /// What the next start of `version` finds, in the sign-in `signed_in`.
    fn found(folder: &Path, version: &str, signed_in: &str) -> Option<(Stage, String)> {
        let mut found = None;
        left_behind(
            folder,
            version,
            || signed_in.into(),
            |stage, reason| {
                found = Some((stage, reason.to_string()));
                Ok(())
            },
        );
        found
    }

    fn is_there(folder: &Path) -> bool {
        folder.join(FILE).exists()
    }

    #[test]
    fn a_normal_end_leaves_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let alive = begin(folder);
        alive.set_stage(Stage::Ready);
        assert!(is_there(folder));
        assert_eq!(found(folder, "0.2.0", NOW), None, "it still runs");
        assert!(is_there(folder));
        alive.end();
        assert!(!is_there(folder));
        assert_eq!(found(folder, "0.2.0", NOW), None);
    }

    /// Many programs do not let others delete what they read.
    #[cfg(windows)]
    #[test]
    fn a_normal_end_is_one_while_somebody_reads_the_file() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ_WRITE: u32 = 3;
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let alive = begin(folder);
        let mut open = OpenOptions::new();
        let reader = open.read(true).share_mode(FILE_SHARE_READ_WRITE).open(folder.join(FILE)).unwrap();
        alive.end();
        assert!(is_there(folder));
        drop(reader);
        assert_eq!(found(folder, "0.2.0", NOW), None);
        assert!(!is_there(folder));
    }

    #[test]
    fn a_crash_is_told_once_and_how_far_it_came() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        for stage in [Stage::Starting, Stage::Ready, Stage::Stable] {
            let alive = begin(folder);
            alive.set_stage(stage);
            drop(alive);
            assert_eq!(found(folder, "0.2.0", NOW), Some((stage, CRASHED.into())));
            assert_eq!(found(folder, "0.2.0", NOW), None, "told twice");
        }
    }

    #[test]
    fn a_computer_that_was_shut_down_is_no_crash() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        for signed_in in ["yesterday", ""] {
            drop(begin(folder));
            assert_eq!(found(folder, "0.2.0", signed_in), None, "{signed_in:?}");
            assert!(!is_there(folder), "it would be asked about for ever");
        }
        // Unless it said before that it could not go on.
        let alive = begin(folder);
        alive.failed("nothing can be drawn");
        alive.failed("and what came of it");
        alive.end();
        let reason = "nothing can be drawn".to_string();
        assert_eq!(found(folder, "0.2.0", "yesterday"), Some((Stage::Starting, reason)));
    }

    #[test]
    fn another_version_and_a_damaged_mark_say_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        drop(begin(folder));
        assert_eq!(found(folder, "0.2.1", NOW), None);
        for text in ["", "{", "\0\0\0", "{}", "[]"] {
            std::fs::write(folder.join(FILE), text).unwrap();
            assert_eq!(found(folder, "0.2.0", NOW), None, "{text:?}");
            assert!(!is_there(folder));
        }
    }

    #[test]
    fn a_crash_that_could_not_be_noted_is_told_again() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        drop(begin(folder));
        left_behind(folder, "0.2.0", || NOW.into(), |_, _| Err(std::io::Error::other("disk full")));
        assert!(found(folder, "0.2.0", NOW).is_some());
    }

    #[test]
    fn a_second_run_leaves_the_mark_of_the_first_alone() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let first = begin(folder);
        first.set_stage(Stage::Ready);
        let second = begin(folder);
        second.set_stage(Stage::Stable);
        second.end();
        assert!(is_there(folder));
        drop(first);
        assert_eq!(found(folder, "0.2.0", NOW).unwrap().0, Stage::Ready);
    }

    #[cfg(windows)]
    #[test]
    fn a_sign_in_has_a_name_that_stays() {
        let name = sign_in();
        assert!(name.split('-').count() == 3 && !name.ends_with("-0"), "{name}");
        assert_eq!(name, sign_in());
    }
}
