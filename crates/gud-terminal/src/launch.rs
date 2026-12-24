//! Starts the programs the user chose: editors and terminals.
//!
//! What they open comes from other people's repositories, so a name must never
//! be read as a command. `cmd /C start` does that with `a&program`: it is not
//! used here.

use std::io;
use std::path::Path;

/// Start `program` with a window of its own and do not wait for it.
///
/// `program` is a path or a name, with or without its extension. Names are
/// looked up like Windows does, except in the current folder and in
/// `directory`: those can be somebody else's repository.
pub fn launch(program: &str, arguments: &[&str], directory: Option<&Path>) -> io::Result<()> {
    system::launch(program, arguments, directory)
}

/// Open a file or folder in the editor the user set: a program, which may be
/// followed by arguments of its own. Quotes around the program are optional.
pub fn open_in_editor(command: &str, path: &Path) -> io::Result<()> {
    let (program, own) = split_command(command, |name| system::find_program(name).is_some());
    let path = path.to_str().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, format!("unusual characters in {}", path.display()))
    })?;
    let arguments: Vec<&str> = own.iter().map(String::as_str).chain([path]).collect();
    launch(program, &arguments, None)
}

/// Open a terminal in a folder. A script, such as one that prepares a console
/// for some tool, keeps its window open afterwards.
pub fn open_terminal(shell: &str, directory: &Path) -> io::Result<()> {
    system::open_terminal(shell, directory)
}

/// Separate a program from the arguments after it. A path may contain spaces
/// without being in quotes, so the longest beginning that is a program wins.
fn split_command(command: &str, is_program: impl Fn(&str) -> bool) -> (&str, Vec<String>) {
    let command = command.trim();
    if let Some((program, rest)) = command.strip_prefix('"').and_then(|rest| rest.split_once('"')) {
        return (program, words(rest));
    }
    let mut program = command;
    while !is_program(program) {
        match program.rfind(char::is_whitespace) {
            Some(end) => program = program[..end].trim_end(),
            None => return (command, Vec::new()),
        }
    }
    (program, words(&command[program.len()..]))
}

/// Split at spaces, except between quotes.
fn words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quoted = false;
    for c in text.chars() {
        if c == '"' {
            quoted = !quoted;
            word.get_or_insert_default();
        } else if c.is_whitespace() && !quoted {
            words.extend(word.take());
        } else {
            word.get_or_insert_default().push(c);
        }
    }
    words.extend(word);
    words
}

#[cfg(windows)]
mod system {
    use std::ffi::{OsStr, OsString};
    use std::io;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
    };

    use crate::open::shell_execute;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    pub fn launch(program: &str, arguments: &[&str], directory: Option<&Path>) -> io::Result<()> {
        let file = program_file(program)?;
        if !is_script(&file) {
            return shell_execute(file.as_os_str(), &parameters(arguments), directory);
        }
        // cmd fills in %NAME% even between quotes, and what it fills in can
        // end them. The standard library knows how to prevent that. Scripts
        // such as `code.cmd` only start the editor, so they get no window.
        let mut command = Command::new(file);
        command.args(arguments).creation_flags(CREATE_NO_WINDOW);
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if let Some(directory) = directory {
            command.current_dir(directory);
        }
        command.spawn().map(|_| ())
    }

    pub fn open_terminal(shell: &str, directory: &Path) -> io::Result<()> {
        let file = program_file(shell)?;
        if !is_script(&file) {
            return shell_execute(file.as_os_str(), "", Some(directory));
        }
        let cmd = program_file("cmd.exe")?;
        // cmd removes the outer pair of quotes.
        shell_execute(cmd.as_os_str(), &format!("/K \"\"{}\"\"", file.display()), Some(directory))
    }

    /// The arguments as one command line, all in quotes, written so that
    /// programs read them back unchanged.
    pub fn parameters(arguments: &[&str]) -> String {
        let mut line = String::new();
        for argument in arguments {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push('"');
            let mut backslashes = 0;
            for c in argument.chars() {
                // Backslashes only count as an escape in front of a quote.
                if c == '"' {
                    line.extend(std::iter::repeat_n('\\', backslashes + 1));
                }
                backslashes = if c == '\\' { backslashes + 1 } else { 0 };
                line.push(c);
            }
            line.extend(std::iter::repeat_n('\\', backslashes));
            line.push('"');
        }
        line
    }

    fn program_file(program: &str) -> io::Result<PathBuf> {
        if let Some(file) = find_program(program) {
            return Ok(file);
        }
        // A full path gets Windows' own error, and Store apps have addresses
        // like `shell:AppsFolder\...`.
        if program.contains(':') || program.starts_with(r"\\") {
            return Ok(expand_variables(program).into());
        }
        Err(io::Error::new(io::ErrorKind::NotFound, "program not found"))
    }

    /// The file behind a path or a name: from PATH, or from the programs that
    /// registered themselves with Windows ("App Paths").
    pub fn find_program(program: &str) -> Option<PathBuf> {
        let program = expand_variables(program.trim());
        if program.is_empty() {
            return None;
        }
        if program.contains(['\\', '/', ':']) {
            return with_extension(&std::path::absolute(&program).ok()?);
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path)
            .filter(|folder| folder.is_absolute())
            .find_map(|folder| with_extension(&folder.join(&program)))
            .or_else(|| registered_program(&program))
    }

    /// `file` itself, or with one of the extensions of programs. Without an
    /// extension it is not a program, even when it exists: next to `code.cmd`
    /// there is a `code` for other systems.
    fn with_extension(file: &Path) -> Option<PathBuf> {
        if file.extension().is_some() && file.is_file() {
            return Some(file.to_path_buf());
        }
        let extensions = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string());
        extensions.split(';').filter(|extension| extension.starts_with('.')).find_map(|extension| {
            let mut name = file.as_os_str().to_os_string();
            name.push(extension.to_ascii_lowercase());
            Some(PathBuf::from(name)).filter(|candidate| candidate.is_file())
        })
    }

    fn registered_program(name: &str) -> Option<PathBuf> {
        let extension = if Path::new(name).extension().is_some() { "" } else { ".exe" };
        let key = wide(format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{name}{extension}"));
        [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|root| {
            let mut value = vec![0u16; 4096];
            let mut size = (value.len() * 2) as u32;
            let status = unsafe {
                RegGetValueW(
                    root,
                    key.as_ptr(),
                    std::ptr::null(),
                    RRF_RT_REG_SZ,
                    std::ptr::null_mut(),
                    value.as_mut_ptr().cast(),
                    &mut size,
                )
            };
            if status != 0 {
                return None;
            }
            let file = PathBuf::from(from_wide(&value).to_string_lossy().trim_matches('"'));
            (file.is_absolute() && file.is_file()).then_some(file)
        })
    }

    /// Settings may say `%LOCALAPPDATA%\...`.
    fn expand_variables(text: &str) -> String {
        if !text.contains('%') {
            return text.to_string();
        }
        let source = wide(text);
        let mut expanded = vec![0u16; 32768];
        let length = unsafe {
            ExpandEnvironmentStringsW(source.as_ptr(), expanded.as_mut_ptr(), expanded.len() as u32)
        };
        if length == 0 || length as usize > expanded.len() {
            return text.to_string();
        }
        from_wide(&expanded).to_string_lossy().into_owned()
    }

    fn is_script(file: &Path) -> bool {
        file.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
    }

    fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
        text.as_ref().encode_wide().chain(Some(0)).collect()
    }

    fn from_wide(text: &[u16]) -> OsString {
        let end = text.iter().position(|&unit| unit == 0).unwrap_or(text.len());
        OsString::from_wide(&text[..end])
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn every_argument_is_quoted() {
            assert_eq!(parameters(&[]), "");
            assert_eq!(parameters(&[r"C:\r\a&calc.txt"]), r#""C:\r\a&calc.txt""#);
            assert_eq!(parameters(&[r"C:\dir\"]), r#""C:\dir\\""#);
            assert_eq!(parameters(&["-n", "", r#"a\"b"#]), r#""-n" "" "a\\\"b""#);
        }

        #[test]
        fn variables_in_a_program_are_filled_in() {
            let cmd = find_program(r"%SystemRoot%\System32\cmd").expect("cmd.exe");
            assert!(cmd.is_absolute() && cmd.is_file());
        }

        #[test]
        fn programs_registered_with_windows_are_found() {
            // Not on PATH. Some editions of Windows come without it.
            if Path::new(r"C:\Program Files\Internet Explorer\iexplore.exe").is_file() {
                assert!(find_program("iexplore").is_some());
                assert!(find_program("iexplore.exe").is_some());
            }
        }
    }
}

#[cfg(not(windows))]
mod system {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    pub fn launch(program: &str, arguments: &[&str], directory: Option<&Path>) -> io::Result<()> {
        let mut command = Command::new(program);
        command.args(arguments);
        if let Some(directory) = directory {
            command.current_dir(directory);
        }
        command.spawn().map(|_| ())
    }

    pub fn open_terminal(shell: &str, directory: &Path) -> io::Result<()> {
        launch(shell, &[], Some(directory))
    }

    pub fn find_program(program: &str) -> Option<PathBuf> {
        crate::on_path(program).then(|| program.into())
    }
}

#[cfg(test)]
mod tests {
    use super::split_command;

    #[test]
    fn a_program_is_separated_from_its_arguments() {
        let known = [r"C:\Program Files\Ed\ed.exe", r"C:\Program", "code"];
        let split = |command| {
            let (program, arguments) = split_command(command, |name| known.contains(&name));
            format!("{program}|{}", arguments.join("|"))
        };
        assert_eq!(split("code"), "code|");
        assert_eq!(split(" code  -n --wait "), "code|-n|--wait");
        assert_eq!(split(r"C:\Program Files\Ed\ed.exe"), r"C:\Program Files\Ed\ed.exe|");
        assert_eq!(split(r"C:\Program Files\Ed\ed.exe -n"), r"C:\Program Files\Ed\ed.exe|-n");
        assert_eq!(split(r#""C:\Program Files\Ed\ed.exe" -n"#), r"C:\Program Files\Ed\ed.exe|-n");
        assert_eq!(split(r#"code --profile "My work" """#), "code|--profile|My work|");
        // Nothing found: the message names all of it.
        assert_eq!(split("no such editor"), "no such editor|");
    }
}
