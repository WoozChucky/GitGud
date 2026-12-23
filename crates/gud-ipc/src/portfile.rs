//! Announce the socket service port so helper processes (the `gud` CLI) can
//! find it. Git's children get the port via env; external helpers need a
//! well-known location — a port file in the config dir.

use std::path::PathBuf;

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

pub fn clear() {
    let _ = std::fs::remove_file(port_file_path());
}
