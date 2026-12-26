//! Starts a downloaded installer and clears away the ones before it.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::UpdateError;

/// A verified installer that waits for the user's go.
pub struct Ready {
    version: String,
    bytes: Vec<u8>,
}

impl std::fmt::Debug for Ready {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Ready({}, {} bytes)", self.version, self.bytes.len())
    }
}

impl Ready {
    /// For bytes that passed `verify` as this version.
    pub(crate) fn new(version: &str, bytes: Vec<u8>) -> Self {
        Self { version: version.into(), bytes }
    }

    /// Stands in for a download in tests.
    #[cfg(feature = "test-feed")]
    pub fn unverified(version: &str, bytes: Vec<u8>) -> Self {
        Self::new(version, bytes)
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    /// Starts the installer. It closes GitGud, replaces it and opens the new
    /// version with what of `open`, the arguments GitGud was started with, is a
    /// folder or a `gitgud://` link.
    ///
    /// Returns as soon as the installer runs; the caller then ends GitGud. After
    /// an error nothing has changed, and it can be tried again.
    pub fn start(&self, open: &[OsString]) -> Result<(), UpdateError> {
        let folder = tempfile::Builder::new().prefix(&format!("GitGud-{}-updater-", self.version)).tempdir();
        let folder = folder.map_err(UpdateError::NotSaved)?;
        let file = folder.path().join(file_name(&self.version));
        save(&file, &self.bytes).map_err(UpdateError::NotSaved)?;
        // Windows leaves a place for the name of the program in some texts.
        run(&file, &arguments(open))
            .map_err(|e| UpdateError::NotStarted(e.to_string().replace("%1", "GitGud")))?;
        let _ = folder.keep(); // the installer runs from it
        Ok(())
    }
}

fn file_name(version: &str) -> String {
    format!("GitGud-{version}-installer.exe")
}

/// Closes the file too: Windows does not start one that is open for writing.
fn save(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = std::fs::File::create_new(file)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// What every released installer understands: only show progress, this is an
/// update, open GitGud afterwards, and with which arguments.
///
/// `--updated` has to be there: the installer takes the outer quotes off what
/// follows `/ARGS`, which would break a folder with a blank in its name in two.
fn arguments(open: &[OsString]) -> OsString {
    let mut all = OsString::from("/P /UPDATE /R /ARGS --updated");
    for target in open.iter().filter_map(|arg| target(arg)) {
        all.push(" \"");
        all.push(&target);
        // In front of a quote, only two of them stand for one.
        let text = target.to_string_lossy();
        all.push(&text[text.trim_end_matches('\\').len()..]);
        all.push("\"");
    }
    all
}

/// Something to open, and no argument that was meant for one start only. The
/// new version starts in another folder, so a relative path becomes a full one.
fn target(arg: &OsStr) -> Option<OsString> {
    let text = arg.to_string_lossy();
    // No folder has a quote in its name. A link may, but could then add
    // arguments for the installer.
    if text.contains('"') || text.starts_with('-') {
        return None;
    }
    let path = Path::new(arg);
    let link = text.get(..7).is_some_and(|scheme| scheme.eq_ignore_ascii_case("gitgud:"));
    if link || path.is_absolute() {
        return Some(arg.into());
    }
    path.is_dir().then(|| std::path::absolute(path).ok()).flatten().map(Into::into)
}

#[cfg(windows)]
fn run(file: &Path, arguments: &OsStr) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null;

    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide = |text: &OsStr| text.encode_wide().chain([0]).collect::<Vec<u16>>();
    let (file, arguments) = (wide(file.as_os_str()), wide(arguments));
    // Windows may ask extensions first, which need a thread set up for COM.
    let started = std::thread::spawn(move || {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            // GitGud says itself why it failed. And it is finished when it
            // returns, because GitGud ends right after.
            fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
            lpFile: file.as_ptr(),
            lpParameters: arguments.as_ptr(),
            lpDirectory: null(),
            nShow: SW_SHOWNORMAL,
            ..Default::default()
        };
        // SAFETY: `info` has its size set, and the texts it points to end with
        // a zero and live longer than the call.
        unsafe {
            let com = CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32);
            // Before anything else can change what the last error was.
            let result =
                if ShellExecuteExW(&mut info) != 0 { Ok(()) } else { Err(io::Error::last_os_error()) };
            if com >= 0 {
                CoUninitialize();
            }
            result
        }
    });
    started.join().unwrap_or_else(|_| Err(io::Error::other("Windows did not answer")))
}

#[cfg(not(windows))]
fn run(_: &Path, _: &OsStr) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Removes what earlier updates left in the folder for temporary files, about
/// 60 MB each. One of the last day may still be running.
pub fn remove_leftovers() {
    if let Some(yesterday) = SystemTime::now().checked_sub(Duration::from_secs(24 * 60 * 60)) {
        remove_older(&std::env::temp_dir(), yesterday);
    }
}

fn remove_older(temp: &Path, than: SystemTime) {
    for entry in std::fs::read_dir(temp).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let version = name.to_str().and_then(|name| name.strip_prefix("GitGud-")?.split_once("-updater-"));
        let Some((version, _)) = version else { continue };
        let old = |data: std::fs::Metadata| data.is_dir() && data.modified().is_ok_and(|time| time < than);
        if entry.metadata().is_ok_and(old) {
            // Only what an update puts there. A folder with more in it stays,
            // and so does a file in use.
            let _ = std::fs::remove_file(entry.path().join(file_name(version)));
            let _ = std::fs::remove_dir(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn arguments_for(open: &[&str]) -> String {
        arguments(&open.iter().map(OsString::from).collect::<Vec<_>>()).into_string().unwrap()
    }

    #[test]
    fn installer_arguments() {
        assert_eq!(arguments_for(&[]), "/P /UPDATE /R /ARGS --updated");
        assert_eq!(arguments_for(&[r"C:\a folder"]), r#"/P /UPDATE /R /ARGS --updated "C:\a folder""#);
        assert_eq!(
            arguments_for(&["gitgud://repo/C:/a%20b", r"C:\", r"\\server\share\x"]),
            r#"/P /UPDATE /R /ARGS --updated "gitgud://repo/C:/a%20b" "C:\\" "\\server\share\x""#
        );
        assert_eq!(
            arguments_for(&[r"C:\a\\", r"gitgud://repo/x\\\"]),
            r#"/P /UPDATE /R /ARGS --updated "C:\a\\\\" "gitgud://repo/x\\\\\\""#
        );
    }

    #[test]
    fn only_folders_and_links_are_passed_on() {
        let control = ["--updated", "--interface", "native", "--interface=web", "-x", "/S", "", "nonsense"];
        assert_eq!(arguments_for(&control), "/P /UPDATE /R /ARGS --updated");
        // Anybody can write a link. It must not end the quotes and give the
        // installer another folder.
        let evil = r#"gitgud://repo/x" /D=C:\Windows"#;
        assert_eq!(arguments_for(&[evil]), "/P /UPDATE /R /ARGS --updated");
    }

    #[test]
    fn a_relative_folder_is_passed_on_in_full() {
        // The new version starts in another folder. Tests start in the crate's.
        let full = std::env::current_dir().unwrap().join("src");
        assert_eq!(arguments_for(&["src"]), format!("/P /UPDATE /R /ARGS --updated \"{}\"", full.display()));
    }

    #[test]
    fn leftovers_of_earlier_updates_are_removed_after_a_while() {
        let temp = tempfile::tempdir().unwrap();
        let place = |folder: &str, file: &str| {
            let folder = temp.path().join(folder);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(file), "MZ").unwrap();
            folder
        };
        let left = place("GitGud-0.1.4-updater-a1B2c3", "GitGud-0.1.4-installer.exe");
        let kept = [
            place("GitGud-notes", "GitGud-0.1.4-installer.exe"),
            place("Other-0.1.4-updater-a1B2c3", "Other-0.1.4-installer.exe"),
            place("GitGud-0.1.5-updater-mine", "letter.txt"), // not from us
        ];

        let (now, day) = (SystemTime::now(), Duration::from_secs(24 * 60 * 60));
        remove_older(temp.path(), now - day);
        assert!(left.join("GitGud-0.1.4-installer.exe").is_file(), "it may still be running");

        remove_older(temp.path(), now + day);
        assert!(!left.exists());
        for folder in kept {
            assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1, "{}", folder.display());
        }
    }
}
