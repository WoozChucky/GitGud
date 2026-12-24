//! Starts real programs in temporary folders. Some show a console window for
//! a moment.
#![cfg(windows)]

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use gud_terminal::{launch, open_in_editor, open_terminal};

/// A script that notes its arguments and the folder it runs in.
fn write_script(path: &Path) {
    let text = "@echo off\r\n>\"%~dp0args.txt\" echo %*\r\n>\"%~dp0folder.txt\" cd\r\nexit\r\n";
    std::fs::write(path, text).unwrap();
}

/// What a started program wrote, once the whole line is there.
fn read_line(path: &Path) -> String {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Some(line) = text.strip_suffix('\n') {
                return line.trim_end().to_string();
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("nothing was written to {}", path.display());
}

/// Names the file for `note_arguments`.
const NOTE_IN: &str = "GITGUD_TEST_NOTE_ARGUMENTS_IN";

/// Not a test of its own: a copy of this file is started as a program, with
/// this name as its first argument, and notes the arguments it got.
#[test]
fn note_arguments() {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("note_arguments") {
        if let Some(target) = std::env::var_os(NOTE_IN) {
            let noted = args.collect::<Vec<_>>().join("|");
            std::fs::write(target, format!("{noted}\n")).unwrap();
        }
    }
}

/// Run `start`, which starts a copy of this program, and return what that
/// noted. Tests run at the same time, but share their environment.
fn arguments_of(out: &Path, start: impl FnOnce()) -> String {
    static ENVIRONMENT: Mutex<()> = Mutex::new(());
    {
        let _alone = ENVIRONMENT.lock().unwrap_or_else(PoisonError::into_inner);
        std::env::set_var(NOTE_IN, out);
        start();
        std::env::remove_var(NOTE_IN);
    }
    read_line(out)
}

fn copy_of_this_program(to: &Path) {
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::copy(std::env::current_exe().unwrap(), to).unwrap();
}

#[test]
fn a_file_name_is_never_a_command() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("editor.cmd");
    write_script(&script);
    // Without a space in it, nothing else would put a name in quotes.
    let names = ["a&echo x>pwned.txt", "a&ver>pwned.txt"];
    launch(script.to_str().unwrap(), &names, Some(dir.path())).unwrap();
    assert_eq!(read_line(&dir.path().join("args.txt")), format!("\"{}\" \"{}\"", names[0], names[1]));
    read_line(&dir.path().join("folder.txt"));
    std::thread::sleep(Duration::from_millis(500));
    assert!(!dir.path().join("pwned.txt").exists());
    assert!(!Path::new("pwned.txt").exists());
}

#[test]
fn a_script_gets_percent_signs_as_they_are() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("editor.cmd");
    write_script(&script);
    let name = r"C:\r\100% %PATH% %CMDCMDLINE%&calc.txt";
    launch(script.to_str().unwrap(), &[name], None).unwrap();
    assert_eq!(read_line(&dir.path().join("args.txt")), format!("\"{name}\""));
}

#[test]
fn a_program_with_spaces_in_its_path_starts() {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("my editor").join("editor.exe");
    copy_of_this_program(&program);
    let out = dir.path().join("out.txt");
    let args = ["note_arguments", r"C:\r\a&b %PATH%.txt", r"C:\my dir\", "say \"hi\""];
    let noted = arguments_of(&out, || launch(program.to_str().unwrap(), &args, None).unwrap());
    assert_eq!(noted, r#"C:\r\a&b %PATH%.txt|C:\my dir\|say "hi""#);
}

#[test]
fn an_editor_may_have_arguments_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("my editor").join("editor.exe");
    copy_of_this_program(&program);
    for (number, quote) in ["", "\""].into_iter().enumerate() {
        let out = dir.path().join(format!("out {number}.txt"));
        let command = format!("{quote}{}{quote} note_arguments --nocapture \"a b\"", program.display());
        let noted = arguments_of(&out, || open_in_editor(&command, Path::new(r"C:\r\a&b.txt")).unwrap());
        assert_eq!(noted, r"--nocapture|a b|C:\r\a&b.txt", "{command}");
    }
}

/// Like `code`, which is `code.cmd` next to a file `code` for other systems.
#[test]
fn a_script_on_the_path_is_found_by_its_bare_name() {
    let dir = tempfile::tempdir().unwrap();
    write_script(&dir.path().join("gitgud-test-editor.cmd"));
    std::fs::write(dir.path().join("gitgud-test-editor"), "#!/bin/sh\n").unwrap();
    let mut path: Vec<PathBuf> = std::env::split_paths(&std::env::var_os("PATH").unwrap()).collect();
    path.push(dir.path().to_path_buf());
    std::env::set_var("PATH", std::env::join_paths(path).unwrap());
    open_in_editor("gitgud-test-editor", Path::new(r"C:\r\a&b.txt")).unwrap();
    assert_eq!(read_line(&dir.path().join("args.txt")), r#""C:\r\a&b.txt""#);
}

#[test]
fn a_program_lying_in_the_opened_folder_is_not_started() {
    let dir = tempfile::tempdir().unwrap();
    copy_of_this_program(&dir.path().join("gitgud-test-shell.exe"));
    for name in ["gitgud-test-shell", "gitgud-test-shell.exe", r".\gitgud-test-shell.exe"] {
        let error = launch(name, &[], Some(dir.path())).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::NotFound, "{name}");
    }
}

#[test]
fn a_terminal_opens_in_a_folder_whatever_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("my shell.cmd");
    write_script(&script);
    let folder = dir.path().join("a&ver");
    std::fs::create_dir(&folder).unwrap();
    open_terminal(script.to_str().unwrap(), &folder).unwrap();
    assert_eq!(Path::new(&read_line(&dir.path().join("folder.txt"))), folder);
}
