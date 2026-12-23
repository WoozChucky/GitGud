//! `git clone` with progress and cancellation.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use crate::executor::{GitError, GitExecutor};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CloneProgress {
    /// Git's own wording, e.g. `Receiving objects:  45% (450/1000)`.
    pub line: String,
    /// Progress of the current step; git reports no overall figure.
    pub percent: Option<u8>,
}

fn parse_progress(line: &str) -> CloneProgress {
    let percent = line
        .split_once('%')
        .and_then(|(before, _)| before.rsplit(|c: char| !c.is_ascii_digit()).next())
        .and_then(|digits| digits.parse().ok())
        .filter(|percent| *percent <= 100);
    CloneProgress { line: line.trim_start_matches("remote: ").trim().to_string(), percent }
}

/// Folder names come from the interface: one plain component, nothing that
/// could leave the chosen parent folder.
fn target(parent: &Path, name: &str) -> Result<PathBuf, GitError> {
    let name = name.trim();
    let plain = !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '\0']);
    if !plain {
        return Err(GitError::InvalidArg(format!("not a valid folder name: {name}")));
    }
    if !parent.is_dir() {
        return Err(GitError::InvalidArg(format!("folder not found: {}", parent.display())));
    }
    let dest = parent.join(name);
    if dest.exists() && !is_empty_dir(&dest) {
        return Err(GitError::InvalidArg(format!("{} already exists and is not empty", dest.display())));
    }
    Ok(dest)
}

fn is_empty_dir(path: &Path) -> bool {
    std::fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none())
}

/// Clones `url` into `parent/name` and returns that folder. When `cancel`
/// completes first the clone stops, what it wrote is removed, and the result
/// is `None`.
pub async fn clone(
    exec: &GitExecutor,
    url: &str,
    parent: &Path,
    name: &str,
    mut on_progress: impl FnMut(CloneProgress),
    cancel: impl Future<Output = ()>,
) -> Result<Option<PathBuf>, GitError> {
    let url = url.trim();
    if url.is_empty() {
        return Err(GitError::InvalidArg("no repository URL".into()));
    }
    let dest = target(parent, name)?;
    let existed = dest.exists();
    let dest_arg = dest.to_string_lossy().into_owned();
    let mut last: Option<CloneProgress> = None;
    let mut messages: Vec<String> = Vec::new();
    // `--` keeps a URL that starts with a dash from being read as an option.
    let args = ["clone", "--progress", "--", url, &dest_arg];
    let run = exec
        .run_streaming(
            parent,
            &args,
            |line| {
                let progress = parse_progress(line);
                if progress.percent.is_none() {
                    messages.push(line.trim().to_string());
                }
                // Git repeats a step many times per percent.
                let step =
                    |p: &CloneProgress| (p.percent, p.line.split(':').next().unwrap_or("").to_string());
                if last.as_ref().map(step) != Some(step(&progress)) {
                    on_progress(progress.clone());
                    last = Some(progress);
                }
            },
            cancel,
        )
        .await?;
    match run {
        None => {
            remove_partial(&dest, existed).await;
            Ok(None)
        }
        Some(Some(0)) => Ok(Some(dest)),
        Some(code) => {
            messages.retain(|line| !line.starts_with("Cloning into"));
            Err(GitError::Failed { code, stderr: messages.join("\n") })
        }
    }
}

/// Helper processes may hold files for a moment after git was stopped.
async fn remove_partial(dest: &Path, keep_folder: bool) {
    for _ in 0..20 {
        let gone = !dest.exists() || std::fs::remove_dir_all(dest).is_ok();
        if gone {
            if keep_folder {
                let _ = std::fs::create_dir(dest);
            }
            return;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_percentages() {
        let p = parse_progress("Receiving objects:  45% (450/1000), 1.2 MiB | 3 MiB/s");
        assert_eq!(p.percent, Some(45));
        assert_eq!(
            parse_progress("remote: Counting objects: 100% (7/7), done.").line,
            "Counting objects: 100% (7/7), done."
        );
        assert_eq!(parse_progress("Cloning into 'x'...").percent, None);
        assert_eq!(parse_progress("fatal: 999% wrong").percent, None);
    }

    #[test]
    fn folder_names_stay_inside_the_parent() {
        let parent = std::env::temp_dir();
        for name in ["", " ", ".", "..", "a/b", "a\\b", "C:evil"] {
            assert!(target(&parent, name).is_err(), "{name:?}");
        }
        assert!(target(&parent.join("gud-no-such-folder"), "x").is_err());
        assert!(target(&parent, "gud-clone-target-that-does-not-exist").is_ok());
    }
}
