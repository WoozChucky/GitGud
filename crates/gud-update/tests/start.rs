//! Starts a stand-in for an installer: a copy of this program, which only
//! writes down how it was started.

use std::ffi::OsString;
use std::path::Path;
use std::time::{Duration, Instant};

use gud_update::{Ready, UpdateError};

const NOTE: &str = "started-with.txt";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Before anything else, so that the copy never starts another one.
    if args.iter().any(|arg| arg == "/UPDATE") {
        let exe = std::env::current_exe().unwrap();
        let unfinished = exe.with_extension("part");
        std::fs::write(&unfinished, args.join("\n")).unwrap();
        std::fs::rename(unfinished, exe.with_file_name(NOTE)).unwrap();
        return;
    }
    if cfg!(windows) {
        // For `start`, which puts the installer there. No other thread runs yet.
        let temp = tempfile::tempdir().unwrap();
        for name in ["TMP", "TEMP"] {
            std::env::set_var(name, temp.path());
        }
        says_why_it_could_not_start(temp.path());
        starts_the_file_with_the_folder_that_was_open(temp.path());
        #[cfg(windows)]
        clears_away_what_is_older_than_a_day(temp.path());
        println!("start: ok");
    }
}

fn says_why_it_could_not_start(temp: &Path) {
    let broken = Ready::unverified("2.0.0", b"MZ, and nothing Windows could run".to_vec());
    for _ in 0..2 {
        let error = broken.start(&[]).unwrap_err();
        assert!(matches!(error, UpdateError::NotStarted(_)), "{error}");
        let text = error.to_string();
        let reason = text.strip_prefix("The installer could not be started: ").unwrap();
        assert!(reason.len() > 10 && !reason.contains('%'), "{text}");
        assert_eq!(std::fs::read_dir(temp).unwrap().count(), 0, "it left the file behind");
    }
}

fn starts_the_file_with_the_folder_that_was_open(temp: &Path) {
    let this = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let open = [r"C:\a folder", "--interface", "web", r"C:\ends so\\", r"C:\b"].map(OsString::from);
    Ready::unverified("2.0.0", this).start(&open).unwrap();

    let folder = std::fs::read_dir(temp).unwrap().next().expect("no folder").unwrap();
    let name = folder.file_name().into_string().unwrap();
    assert!(name.starts_with("GitGud-2.0.0-updater-"), "{name}");
    assert!(folder.path().join("GitGud-2.0.0-installer.exe").is_file());
    let start = Instant::now();
    let args = loop {
        match std::fs::read_to_string(folder.path().join(NOTE)) {
            Ok(args) => break args,
            Err(e) => assert!(start.elapsed() < Duration::from_secs(20), "it did not start: {e}"),
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(args, "/P\n/UPDATE\n/R\n/ARGS\n--updated\nC:\\a folder\nC:\\ends so\\\\\nC:\\b");
    // It is about to end; until then Windows does not let go of the file.
    while std::fs::remove_dir_all(folder.path()).is_err() {
        assert!(start.elapsed() < Duration::from_secs(20), "it did not end");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(windows)]
fn clears_away_what_is_older_than_a_day(temp: &Path) {
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::SystemTime;

    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000; // opens folders too
    let [today, yesterday] = [23, 25].map(|hours| {
        let folder = temp.join(format!("GitGud-1.0.0-updater-{hours}"));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("GitGud-1.0.0-installer.exe"), "MZ").unwrap();
        let mut open = std::fs::OpenOptions::new();
        let open = open.write(true).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(&folder).unwrap();
        open.set_modified(SystemTime::now() - Duration::from_secs(hours * 60 * 60)).unwrap();
        folder
    });
    gud_update::remove_leftovers();
    assert!(today.join("GitGud-1.0.0-installer.exe").is_file(), "it may still be running");
    assert!(!yesterday.exists());
}
