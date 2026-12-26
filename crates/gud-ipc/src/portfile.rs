//! Announce the socket service port so helper processes (the `gud` CLI) can
//! find it. Git's children get the port via env; external helpers need a
//! well-known location — a port file in the config dir.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortInfo {
    pub port: u16,
    pub pid: u32,
}

pub fn port_file_path() -> PathBuf {
    gud_store::Settings::dir().join("ipc.json")
}

pub fn write(port: u16) -> std::io::Result<PathBuf> {
    let path = port_file_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let info = PortInfo { port, pid: std::process::id() };
    let text = serde_json::to_string_pretty(&info)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    std::fs::write(&path, text)?;
    Ok(path)
}

/// Read the announced port, if any. Stale files (app crashed) simply fail
/// to connect; callers fall back.
pub fn read() -> Option<u16> {
    let text = std::fs::read_to_string(port_file_path()).ok()?;
    let info: PortInfo = serde_json::from_str(&text).ok()?;
    if info.port == 0 {
        None
    } else {
        Some(info.port)
    }
}

/// Remove the file on exit, unless a GitGud started since has replaced it:
/// Git's helpers find that one only through the file.
pub fn clear() {
    clear_at(&port_file_path());
}

fn clear_at(path: &Path) {
    let Ok(content) = std::fs::read(path) else { return };
    let owner = serde_json::from_slice::<PortInfo>(&content).map(|info| info.pid);
    if owner.is_ok_and(|pid| pid != std::process::id()) {
        return;
    }
    let _ = std::fs::remove_file(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_keeps_the_file_of_another_process() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("ipc.json");
        let info = |pid| serde_json::to_string(&PortInfo { port: 1234, pid }).unwrap();
        let own = std::process::id();
        for (content, stays) in [(info(own + 1), true), (info(own), false), ("{\"port\":".into(), false)] {
            std::fs::write(&path, &content).unwrap();
            clear_at(&path);
            assert_eq!(path.exists(), stays, "{content}");
        }
        clear_at(&path);
    }
}
