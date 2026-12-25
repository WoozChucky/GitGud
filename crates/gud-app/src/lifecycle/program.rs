//! Whether the other program is there, whole and of this version. The
//! installer writes one file after the other, and a virus scanner may take one
//! away: a program that does not fit counts as not installed.

use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// What shortcuts, links and the installer start. It shows the web interface.
pub const MAIN: &str = "gitgud.exe";
pub const NATIVE: &str = "gitgud-native.exe";

/// Why the native program cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotInstalled {
    Missing,
    /// Its end is missing, or it is no program at all.
    Damaged,
    OtherVersion(String),
}

impl NotInstalled {
    pub fn about(&self, program: &str) -> String {
        match self {
            Self::Missing => format!("{program} is missing"),
            Self::Damaged => format!("{program} is damaged"),
            Self::OtherVersion(version) => format!("{program} is of another version ({version})"),
        }
    }
}

impl fmt::Display for NotInstalled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.about(NATIVE))
    }
}

/// `folder` is the one of the program that asks, and `version` is its own.
pub fn native_in(folder: &Path, version: &str) -> Result<(), NotInstalled> {
    program_in(folder, NATIVE, version)
}

pub fn program_in(folder: &Path, program: &str, version: &str) -> Result<(), NotInstalled> {
    let file = folder.join(program);
    // A relative folder would mean wherever GitGud was started.
    if !folder.is_absolute() || !file.is_file() {
        return Err(NotInstalled::Missing);
    }
    if !is_whole(&file).unwrap_or(false) {
        return Err(NotInstalled::Damaged);
    }
    match version_of(&file) {
        Some(other) if other != version => Err(NotInstalled::OtherVersion(other)),
        Some(_) => Ok(()),
        None => Err(NotInstalled::Damaged),
    }
}

/// Whether the file is as long as its own headers say.
fn is_whole(file: &Path) -> std::io::Result<bool> {
    let file = File::open(file)?;
    let length = file.metadata()?.len();
    let mut head = Vec::new();
    file.take(64 * 1024).read_to_end(&mut head)?;
    Ok(end_of_program(&head).is_some_and(|end| end <= length))
}

/// Where the last part of a program for Windows ends, by the headers at its
/// start. `None` when that is not what they are.
fn end_of_program(head: &[u8]) -> Option<u64> {
    let u16_at = |at: usize| Some(u16::from_le_bytes(head.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_le_bytes(head.get(at..at + 4)?.try_into().ok()?));
    // First in the file, and then in a table of the optional header.
    let ends_at = |start: usize, size: usize| Some(u64::from(u32_at(start)?) + u64::from(u32_at(size)?));
    if !head.starts_with(b"MZ") {
        return None;
    }
    let pe = u32_at(0x3c)? as usize;
    if head.get(pe..pe.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let optional = pe + 24;
    let sections = optional + usize::from(u16_at(pe + 20)?);
    // A signature is not in a section, but behind them. Only where 64 bit
    // programs have it; GitGud is one.
    let signature = match u16_at(optional)? {
        0x20b => ends_at(optional + 144, optional + 148)?,
        _ => return None,
    };
    (0..usize::from(u16_at(pe + 6)?))
        .map(|n| sections + n * 40)
        .try_fold(signature, |end, section| Some(end.max(ends_at(section + 20, section + 16)?)))
}

/// The version Windows shows for a program.
#[cfg(windows)]
fn version_of(file: &Path) -> Option<String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;

    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };

    let file: Vec<u16> = file.as_os_str().encode_wide().chain(Some(0)).collect();
    let (mut found, mut length) = (null_mut::<c_void>(), 0u32);
    // SAFETY: `file` and the names end with a zero, and `info` has the size
    // Windows asked for. What is found is a part of `info`: `length` bytes of
    // numbers, or as many characters of text.
    unsafe {
        let size = GetFileVersionInfoSizeW(file.as_ptr(), null_mut());
        let mut info = vec![0u32; (size as usize).div_ceil(4)]; // aligned as Windows wants it
        let all = info.as_mut_ptr().cast::<c_void>();
        if size == 0 || GetFileVersionInfoW(file.as_ptr(), 0, size, all) == 0 {
            return None;
        }
        let mut find = |name: &str| {
            let is_there = VerQueryValueW(all, super::wide(name).as_ptr(), &mut found, &mut length) != 0;
            (is_there && !found.is_null()).then_some((found, length as usize))
        };
        // The texts are filed under a language, which is not the same for both programs.
        let (language, bytes) = find(r"\VarFileInfo\Translation")?;
        if bytes < 4 {
            return None;
        }
        let [language, charset] = language.cast::<[u16; 2]>().read_unaligned();
        let (text, length) = find(&format!(r"\StringFileInfo\{language:04x}{charset:04x}\ProductVersion"))?;
        let text = std::slice::from_raw_parts(text.cast::<u16>(), length);
        Some(String::from_utf16_lossy(text).trim_end_matches('\0').trim().to_string())
    }
}

#[cfg(not(windows))]
fn version_of(_: &Path) -> Option<String> {
    None
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// A program of Windows stands in. The real one is looked at in
    /// `app/native/tests/start.rs`.
    #[test]
    fn a_program_of_another_version_is_not_installed() {
        let folder = tempfile::tempdir().unwrap();
        let (file, folder) = (folder.path().join(NATIVE), folder.path());
        assert_eq!(native_in(folder, "1.2.3"), Err(NotInstalled::Missing));
        assert_eq!(native_in(Path::new(""), "1.2.3"), Err(NotInstalled::Missing));

        let windows = std::env::var_os("SystemRoot").unwrap();
        let whole = std::fs::read(Path::new(&windows).join(r"System32\where.exe")).unwrap();
        std::fs::write(&file, &whole).unwrap();
        let Err(NotInstalled::OtherVersion(version)) = native_in(folder, "1.2.3") else {
            panic!("{:?}", native_in(folder, "1.2.3"));
        };
        assert!(version.starts_with("10."), "{version}");
        assert_eq!(native_in(folder, &version), Ok(()));

        // Cut short by an installer that was ended, or a scanner.
        for length in [0, 1, 0x3c, 200, 1000, whole.len() / 2, whole.len() - 1] {
            std::fs::write(&file, &whole[..length]).unwrap();
            assert_eq!(native_in(folder, &version), Err(NotInstalled::Damaged), "{length} bytes");
        }
        // With a signature, which is behind all else. No program of Windows can
        // be counted on to carry one.
        let mut signed = whole.clone();
        let optional = u32::from_le_bytes(whole[0x3c..0x40].try_into().unwrap()) as usize + 24;
        let place = [whole.len() as u32, 100].map(u32::to_le_bytes).concat();
        signed[optional + 144..optional + 152].copy_from_slice(&place);
        signed.resize(whole.len() + 100, 1);
        std::fs::write(&file, &signed).unwrap();
        assert_eq!(native_in(folder, &version), Ok(()));
        for length in [whole.len(), signed.len() - 1] {
            std::fs::write(&file, &signed[..length]).unwrap();
            assert_eq!(native_in(folder, &version), Err(NotInstalled::Damaged), "signature cut at {length}");
        }
        // As long as it should be, but never written.
        for from in [0, 4096] {
            let mut empty = whole.clone();
            empty[from..].fill(0);
            std::fs::write(&file, &empty).unwrap();
            assert_eq!(native_in(folder, &version), Err(NotInstalled::Damaged), "empty from {from}");
        }
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert_eq!(native_in(folder, &version), Err(NotInstalled::Missing));
    }

    #[test]
    fn headers_that_make_no_sense_are_no_program() {
        let mut head = vec![0; 0x40];
        head[..2].copy_from_slice(b"MZ");
        for pe in [0u32, 0x3e, 0x40, 0x1000, u32::MAX - 3, u32::MAX] {
            head[0x3c..0x40].copy_from_slice(&pe.to_le_bytes());
            assert_eq!(end_of_program(&head), None, "{pe:#x}");
        }
        assert_eq!(end_of_program(b""), None);
    }
}
