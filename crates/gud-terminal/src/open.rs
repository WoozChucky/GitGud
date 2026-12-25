//! Hands web pages and folders to the desktop: the default browser, the file
//! manager.
//!
//! On Windows this asks the shell directly. Going through `cmd /C start` does
//! not work for web addresses: `cmd` splits them at `&` and runs the rest as a
//! command, and quotes that would prevent it arrive as `\"` because that is
//! how arguments are escaped for every other program.

use std::ffi::OsStr;
use std::io;
use std::path::Path;

/// Open an http(s) address in the default browser. Other schemes are refused:
/// this must never become a way to start programs.
pub fn open_url(url: &str) -> io::Result<()> {
    web_address(url).and_then(|url| desktop_open(OsStr::new(url)))
}

/// Refuses whatever [`open_url`] does not open.
pub fn web_address(url: &str) -> io::Result<&str> {
    let url = url.trim();
    let web = ["https://", "http://"].iter().any(|scheme| {
        url.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme))
            && url.len() > scheme.len()
    });
    if !web || url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '"') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("not a web address: {url}")));
    }
    Ok(url)
}

/// Show a folder in the file manager.
pub fn open_folder(path: &Path) -> io::Result<()> {
    if !path.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound, format!("folder not found: {}", path.display())));
    }
    desktop_open(path.as_os_str())
}

#[cfg(windows)]
fn desktop_open(target: &OsStr) -> io::Result<()> {
    shell_execute(target, "", None)
}

/// Open `target` the way a double click does, or start it with `parameters`.
#[cfg(windows)]
pub(crate) fn shell_execute(target: &OsStr, parameters: &str, directory: Option<&Path>) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide = |text: &OsStr| -> io::Result<Vec<u16>> {
        let mut text: Vec<u16> = text.encode_wide().collect();
        if text.contains(&0) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "a name contains a NUL character"));
        }
        text.push(0);
        Ok(text)
    };
    let file = wide(target)?;
    let parameters = wide(OsStr::new(parameters))?;
    let directory = directory.map(|directory| wide(directory.as_os_str())).transpose()?;
    // Browsers may register through COM, which needs a thread set up for it.
    let opened = std::thread::spawn(move || unsafe {
        let com =
            CoInitializeEx(std::ptr::null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32);
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        // Report failures to the caller instead of in a message box, and
        // finish before this thread ends.
        info.fMask = SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
        info.lpFile = file.as_ptr();
        info.lpParameters = parameters.as_ptr();
        info.lpDirectory = directory.as_ref().map_or(std::ptr::null(), |directory| directory.as_ptr());
        info.nShow = SW_SHOWNORMAL;
        let result = if ShellExecuteExW(&mut info) != 0 { Ok(()) } else { Err(io::Error::last_os_error()) };
        if com >= 0 {
            CoUninitialize();
        }
        result
    });
    opened.join().unwrap_or_else(|_| Err(io::Error::other("the shell did not answer")))
}

#[cfg(not(windows))]
fn desktop_open(target: &OsStr) -> io::Result<()> {
    let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    std::process::Command::new(program).arg(target).spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_addresses_are_opened() {
        for refused in [
            "",
            "https://",
            "file:///c:/windows",
            "calc.exe",
            r"C:\Windows\System32\calc.exe",
            "javascript:alert(1)",
            "https://a.example/\" & calc",
            "https://a.example/\ncalc",
            "https://a.example/ calc",
            "\u{e9}\u{e9}\u{e9}\u{e9}",
        ] {
            assert_eq!(open_url(refused).unwrap_err().kind(), io::ErrorKind::InvalidInput, "{refused}");
        }
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        assert_eq!(open_folder(Path::new("/no/such/folder")).unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    /// Opens a real browser, so it only runs when asked for:
    /// `cargo test -p gud-terminal opens_the_browser -- --ignored`
    #[test]
    #[ignore]
    fn opens_the_browser_with_the_whole_address() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        // A filled-in bug report is about this long.
        let query = format!(
            "/callback?response_type=code&client_id=a433&redirect_uri=http%3A%2F%2Flocalhost%3A1&state=x.-y&long={}",
            "%C3%A9".repeat(1200)
        );
        open_url(&format!("http://{}{query}", server.local_addr().unwrap())).unwrap();
        let (mut socket, _) = server.accept().unwrap();
        let mut request = [0u8; 16384];
        let mut read = 0;
        while read < query.len() + 5 {
            read += socket.read(&mut request[read..]).unwrap();
        }
        let page = "<h2>GitGud can open your browser.</h2>You can close this tab.";
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len()).unwrap();
        let request = String::from_utf8_lossy(&request[..read]).into_owned();
        assert!(request.starts_with(&format!("GET {query} ")), "{request}");
    }
}
