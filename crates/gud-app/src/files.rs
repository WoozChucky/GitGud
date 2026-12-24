//! Small files GitGud keeps next to its settings.

use std::path::Path;

/// Writes through a temporary file, so that a crash, or another GitGud that
/// reads at the same moment, never meets half a file.
pub fn replace(path: &Path, content: &[u8]) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let written = std::fs::write(&temporary, content).and_then(|()| std::fs::rename(&temporary, path));
    written.inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_replaced_as_a_whole_or_not_at_all() {
        let folder = tempfile::tempdir().unwrap();
        let names = || -> Vec<_> {
            std::fs::read_dir(folder.path().join("new"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect()
        };
        let file = folder.path().join("new/state.json");
        replace(&file, b"a long first text").unwrap();
        replace(&file, b"second").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"second");
        assert_eq!(names(), ["state.json"]);

        // A folder in its place cannot be replaced.
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir_all(file.join("x")).unwrap();
        assert!(replace(&file, b"third").is_err());
        assert_eq!(names(), ["state.json"], "nothing is left behind");
    }
}
