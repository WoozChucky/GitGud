//! The program itself, in a window of its own: what only its start and its end
//! do. The window is on the screen for some seconds.
#![cfg(windows)]

use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::ptr::{null, null_mut};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant, SystemTime};

use tempfile::TempDir;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};

const LIMIT: Duration = Duration::from_secs(60);

/// Ends with the test, whatever that comes to.
struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Program {
    fn window(&self) -> Option<HWND> {
        let title: Vec<u16> = OsString::from("GitGud").encode_wide().chain([0]).collect();
        let mut window = null_mut();
        loop {
            let mut process = 0;
            // SAFETY: `title` ends with a zero, and both live as long as the calls.
            unsafe {
                window = FindWindowExW(null_mut(), window, null(), title.as_ptr());
                if window.is_null() {
                    return None;
                }
                GetWindowThreadProcessId(window, &mut process);
                if process == self.0.id() && IsWindowVisible(window) != 0 {
                    return Some(window);
                }
            }
        }
    }
}

fn wait_for<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(start.elapsed() < LIMIT, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// An installer of last week.
fn leave_installer(temp: &Path) -> PathBuf {
    let folder = temp.join("GitGud-0.0.1-updater-x");
    std::fs::create_dir_all(&folder).unwrap();
    let mut open = std::fs::OpenOptions::new();
    open.access_mode(FILE_WRITE_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    let old = SystemTime::now() - Duration::from_secs(7 * 24 * 60 * 60);
    open.open(&folder).unwrap().set_modified(old).unwrap();
    folder
}

/// For the settings and for what is temporary.
fn folders(place: &TempDir) -> [PathBuf; 2] {
    let folders = ["config", "temp"].map(|name| place.path().join(name));
    folders.iter().for_each(|folder| std::fs::create_dir(folder).unwrap());
    // Not even the pictures of authors may be asked for.
    std::fs::write(folders[0].join("settings.toml"), "[ui.display]\ngraph_avatars = false\n").unwrap();
    folders
}

/// Whatever it wants from the network goes to `proxy`.
fn start(config: &Path, temp: &Path, proxy: &str) -> Command {
    let mut program = Command::new(env!("CARGO_BIN_EXE_gitgud-native"));
    for name in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"] {
        program.env(name, proxy);
    }
    for name in ["TMP", "TEMP"] {
        program.env(name, temp);
    }
    program
        .env_remove("NO_PROXY")
        .env("GUD_INTERFACE", "native") // or it would start gitgud.exe
        .env("GUD_CONFIG_DIR", config)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    program
}

#[test]
fn it_looks_for_updates_and_its_end_is_no_crash() {
    let place = tempfile::tempdir().unwrap();
    let [config, temp] = folders(&place);
    let installer = leave_installer(&temp);
    // Whatever it wants from the network arrives here, and gets no answer.
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", proxy.local_addr().unwrap());
    let (asks, asked) = channel();
    std::thread::spawn(move || {
        for connection in proxy.incoming().flatten() {
            let line = BufReader::new(connection).lines().next();
            let _ = asks.send(line.and_then(Result::ok).unwrap_or_default());
        }
    });

    let mut program = Program(start(&config, &temp, &address).spawn().unwrap());

    let window = wait_for("there is no window", || {
        assert_eq!(program.0.try_wait().unwrap(), None, "it ended, see `problems::exit`");
        program.window()
    });
    assert_eq!(asked.recv_timeout(LIMIT).as_deref(), Ok("CONNECT github.com:443 HTTP/1.1"));
    wait_for("the old installer stays", || (!installer.exists()).then_some(()));
    let mark = config.join("native-alive.json");
    assert!(mark.metadata().unwrap().len() > 0, "its crash would go unnoticed");

    // SAFETY: no pointers but the handle; a window that is gone gets nothing.
    assert_ne!(unsafe { PostMessageW(window, WM_CLOSE, 0, 0) }, 0);
    let end = wait_for("it does not end", || program.0.try_wait().unwrap());
    assert_eq!(end.code(), Some(0));
    assert_eq!(mark.metadata().unwrap().len(), 0, "it would count as a crash");
    assert!(!config.join("native-run.json").exists());
    let known = std::fs::read(config.join("ui-state.json")).unwrap();
    let known: serde_json::Value = serde_json::from_slice(&known).unwrap();
    assert_eq!(known["values"]["gg.native-offer"], "tried");
}

/// Shipped programs do not fail on purpose, so this is only for debug builds.
#[cfg(debug_assertions)]
#[test]
fn a_window_that_is_stuck_ends_and_leaves_the_reason() {
    let place = tempfile::tempdir().unwrap();
    let [config, temp] = folders(&place);
    // What is guarded belongs to a repository.
    let repository = place.path().join("repository");
    let made = Command::new("git").args(["init", "--quiet"]).arg(&repository).status().unwrap();
    assert!(made.success());
    let mut program = start(&config, &temp, "http://127.0.0.1:9");
    program.arg(&repository);
    let mut program = Program(program.env("GITGUD_NATIVE_FAIL", "stuck").spawn().unwrap());
    let end = wait_for("it does not end", || program.0.try_wait().unwrap());
    assert_eq!(end.code(), Some(gitgud_native::problems::exit::STUCK));
    let mark = std::fs::read(config.join("native-alive.json")).unwrap();
    let mark: serde_json::Value = serde_json::from_slice(&mark).unwrap();
    assert_eq!(mark["failed"], "the window cannot go on after a panic");
}
