//! What a run of the native program leaves behind. While it runs it holds a
//! file; a normal end empties it. So the next start can tell what became of the
//! last run:
//!
//! - The file is locked: it still runs.
//! - It is empty: all is well.
//! - It names a reason: it could not go on, and said why.
//! - It is from this sign-in to Windows: the program crashed, or was ended from
//!   outside.
//! - It is from an earlier one: the user signed out, or the computer was shut
//!   down or lost its power. Nobody knows of a fault of GitGud then.
//!
//! Only who has the lock reads or changes the file, and nobody removes it: a
//! program that waits for the lock would get that of a file without a name.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Result, Seek, Write};
use std::path::Path;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::interface::Stage;

const FILE: &str = "native-alive.json";
/// What there is to say about a run that said nothing itself.
const CRASHED: &str = "it ended unexpectedly";
/// How long a run waits for the one before it, which may have started it and is
/// about to end.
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
pub struct Alive(Arc<Mutex<Own>>);

struct Own {
    mark: Mark,
    /// Locked. None while another run has it, and for good when it cannot be
    /// written: nobody will know then how this run ended.
    file: Option<File>,
    has_ended: bool,
}

impl Alive {
    /// `note` is as for [`left_behind`]. It may be called later, from another
    /// thread, if the last run is not gone yet. A run that ends before it has
    /// the file leaves nothing; whoever started it knows its exit code.
    pub(super) fn begin(
        folder: &Path,
        version: &str,
        signed_in: String,
        note: impl FnOnce(Stage, &str) -> Result<()> + Send + 'static,
    ) -> Self {
        Self::begin_within(PATIENCE, folder, version, signed_in, note)
    }

    fn begin_within(
        patience: Duration,
        folder: &Path,
        version: &str,
        signed_in: String,
        note: impl FnOnce(Stage, &str) -> Result<()> + Send + 'static,
    ) -> Self {
        let mark = Mark { version: version.into(), stage: Stage::Starting, signed_in, failed: None };
        let alive = Self(Arc::new(Mutex::new(Own { mark, file: None, has_ended: false })));
        if let Err(e) = alive.hold(patience, folder, note) {
            eprintln!("GitGud: a crash of this run would go unnoticed: {e}");
        }
        alive
    }

    fn hold(
        &self,
        patience: Duration,
        folder: &Path,
        note: impl FnOnce(Stage, &str) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        std::fs::create_dir_all(folder)?;
        let mut open = OpenOptions::new();
        let file = open.read(true).write(true).create(true).truncate(false).open(folder.join(FILE))?;
        match file.try_lock() {
            Ok(()) => self.own().take(file, note),
            Err(TryLockError::Error(e)) => return Err(e),
            Err(TryLockError::WouldBlock) => {
                let own = self.0.clone();
                let (done, is_done) = channel::<()>();
                std::thread::Builder::new().name("last run".into()).spawn(move || {
                    // However long that takes: until then the file tells of the
                    // other one.
                    match file.lock() {
                        Ok(()) => lock(&own).take(file, note),
                        Err(e) => eprintln!("GitGud: a crash of this run would go unnoticed: {e}"),
                    }
                    drop((own, done)); // in this order
                })?;
                let _ = is_done.recv_timeout(patience);
            }
        }
        Ok(())
    }

    fn own(&self) -> MutexGuard<'_, Own> {
        lock(&self.0)
    }

    pub(super) fn set_stage(&self, stage: Stage) {
        let mut own = self.own();
        own.mark.stage = stage;
        own.write();
    }

    /// This run cannot go on, and is about to end. The first reason counts. Also
    /// for a hook that hears of panics.
    pub fn failed(&self, reason: &str) {
        let Some(mut own) = lock_soon(&self.0) else { return };
        if own.mark.failed.is_none() {
            own.mark.failed = Some(reason.into());
            own.write();
        }
    }

    /// A normal end, unless something [`failed`](Self::failed) before.
    pub fn end(self) {
        let mut own = self.own();
        own.has_ended = true;
        let file = own.file.take();
        if let Some(Err(e)) = file.filter(|_| own.mark.failed.is_none()).map(|file| file.set_len(0)) {
            eprintln!("GitGud: {FILE} cannot be written: {e}");
        }
    }
}

/// The lock within a second, for whoever must not wait for ever: a hook that
/// hears of panics, where the thread that panics may have it itself, and the end
/// of GitGud. Who is only writing just now is done by then.
pub fn lock_soon<T>(mutex: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    for _ in 0..200 {
        match mutex.try_lock() {
            Ok(guard) => return Some(guard),
            Err(std::sync::TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    None
}

fn lock(own: &Mutex<Own>) -> MutexGuard<'_, Own> {
    own.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Own {
    /// `file` is locked now. What it says of the last run is noted, and then
    /// this one takes its place.
    fn take(&mut self, file: File, note: impl FnOnce(Stage, &str) -> Result<()>) {
        if self.has_ended {
            drop(file); // the next start finds it
            return;
        }
        if let Some((stage, reason)) =
            read(&file).and_then(|mark| mark.failure(&self.mark.version, &self.mark.signed_in))
        {
            if let Err(e) = note(stage, &reason) {
                eprintln!("GitGud: it is lost that the last run ended badly ({reason}): {e}");
            }
        }
        self.file = Some(file);
        self.write();
    }

    fn write(&mut self) {
        let Some(file) = &mut self.file else { return };
        let mut write = || -> Result<()> {
            let text = serde_json::to_vec(&self.mark)?;
            file.rewind()?;
            file.write_all(&text)?;
            file.set_len(text.len() as u64)
        };
        if let Err(e) = write() {
            eprintln!("GitGud: {FILE} cannot be written: {e}");
        }
    }
}

/// None when it is empty, or was damaged by the end of the computer: a program
/// does not stop in the middle of writing so little.
fn read(mut file: &File) -> Option<Mark> {
    let mut text = Vec::new();
    file.read_to_end(&mut text).ok()?;
    serde_json::from_slice(&text).ok()
}

/// Looks after a run that left its mark and hands `note` how it ended, if that
/// was badly. The mark is gone afterwards, unless `note` could not remember it.
pub(super) fn left_behind(
    folder: &Path,
    version: &str,
    signed_in: impl FnOnce() -> String,
    note: impl FnOnce(Stage, &str) -> Result<()>,
) {
    let Ok(file) = OpenOptions::new().read(true).write(true).open(folder.join(FILE)) else { return };
    if file.try_lock().is_err() {
        return; // it still runs
    }
    let failure = read(&file).and_then(|mark| mark.failure(version, &signed_in()));
    if failure.is_none_or(|(stage, reason)| note(stage, &reason).is_ok()) {
        let _ = file.set_len(0);
    }
}

/// Why the run that has ended could not go on, if it said so.
pub(super) fn last_words(folder: &Path) -> Option<String> {
    read(&File::open(folder.join(FILE)).ok()?)?.failed
}

/// Whatever a run left behind is known already, or does not count any more.
pub(super) fn forget(folder: &Path) {
    left_behind(folder, "", String::new, |_, _| Ok(()));
}

/// Stands for the time from signing in to Windows to signing out. Another one
/// after every start of the computer, also after a quick one, for which Windows
/// only sleeps and goes on counting how long it runs. Empty when unknown.
///
/// It is the time of signing in. Windows has a number for each as well, but it
/// begins again with the computer, and programs that run as administrator have
/// another one.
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
        format!("{time:x}")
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
        Alive::begin(folder, "0.2.0", NOW.into(), |stage, reason| panic!("{stage:?}: {reason}"))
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
        folder.join(FILE).metadata().is_ok_and(|file| file.len() > 0)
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
        // It does not tell of the first one either, if it has ended by the time
        // that one lets go.
        let (told, tells) = channel();
        let second = Alive::begin(folder, "0.2.0", NOW.into(), move |_, _| {
            let _ = told.send(());
            Ok(())
        });
        second.set_stage(Stage::Stable);
        second.end();
        assert!(is_there(folder));
        drop(first);
        assert!(tells.recv().is_err(), "until its thread is over");
        assert_eq!(found(folder, "0.2.0", NOW).unwrap().0, Stage::Ready);
    }

    #[test]
    fn a_reason_is_not_lost_while_something_else_is_written() {
        let folder = tempfile::tempdir().unwrap();
        let run = begin(folder.path());
        std::thread::scope(|scope| {
            let writing = run.own();
            let failing = scope.spawn(|| run.failed("the graphics card is gone"));
            std::thread::sleep(Duration::from_millis(50));
            drop(writing);
            failing.join().unwrap();
        });
        // The thread that has the lock itself is not stuck for ever.
        let writing = run.own();
        run.failed("another one");
        drop(writing);
        drop(run);
        assert_eq!(found(folder.path(), "0.2.0", NOW).unwrap().1, "the graphics card is gone");
    }

    /// As after a lost graphics card: the old run starts the next one itself.
    /// Both crash, and the second one while it starts.
    #[test]
    fn a_run_waits_a_moment_for_the_last_one() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let old = begin(folder);
        old.set_stage(Stage::Ready);
        let end = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(50)); // or longer
            drop(old);
        });
        let noted = Arc::new(Mutex::new(None));
        let note = noted.clone();
        let long = Duration::from_secs(60);
        drop(Alive::begin_within(long, folder, "0.2.0", NOW.into(), move |stage, reason| {
            *note.lock().unwrap() = Some((stage, reason.to_string()));
            Ok(())
        }));
        assert!(PATIENCE > Duration::from_millis(100), "it only looks");
        assert_eq!(noted.lock().unwrap().take(), Some((Stage::Ready, CRASHED.into())));
        assert_eq!(found(folder, "0.2.0", NOW), Some((Stage::Starting, CRASHED.into())));
        end.join().unwrap();
    }

    /// In the 100 nanoseconds since 1601 in which Windows counts.
    #[cfg(windows)]
    #[test]
    fn a_sign_in_is_named_after_its_time() {
        let name = sign_in();
        assert_eq!(name, sign_in());
        let since_1601 = Duration::from_nanos_u128(u128::from_str_radix(&name, 16).unwrap() * 100);
        let since_1970 = since_1601 - Duration::from_secs(11_644_473_600);
        let age = std::time::UNIX_EPOCH.elapsed().unwrap() - since_1970;
        // SAFETY: only asks.
        let on = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
        assert!(
            age < Duration::from_millis(on) + Duration::from_secs(60),
            "before the computer was on: {age:?}"
        );
    }
}
