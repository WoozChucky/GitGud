//! Submodule operations (Phase 3 part 9).
//!
//! Probe-verified semantics (git 2.56.1):
//! - `git submodule status` lines: `<prefix><40-hex-oid> <path>[
//!   (<describe>)]` with prefix ' ' (in sync), '-' (not initialized),
//!   '+' (checked-out commit differs from the recorded gitlink), 'U'
//!   (merge conflict).
//! - File-protocol guard: `submodule update --init` against local-path
//!   submodule URLs fails by default ("transport 'file' not allowed");
//!   env `GIT_ALLOW_PROTOCOL=file` unblocks it. This op does NOT inject
//!   the flag (CLI parity) — hermetic tests set it via `with_env`.
//! - `update --remote` moves to the submodule's REMOTE branch tip,
//!   which may differ from the recorded gitlink.

use std::path::Path;

use serde::Serialize;

use crate::executor::{GitError, GitExecutor, GitRun};

/// State from the `submodule status` prefix character. The names are part of
/// the contract with the frontend (`Submodule` in `app/ui/app/types.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SubmoduleState {
    /// Checked-out commit matches the parent's recorded gitlink.
    InSync,
    /// Not initialized (fresh clone; directory absent).
    Uninitialized,
    /// Checked-out commit differs from the recorded gitlink.
    Modified,
    /// Merge conflict in the gitlink.
    Conflicted,
}

/// One submodule from `git submodule status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SubmoduleInfo {
    /// Path inside the superproject.
    pub path: String,
    /// Recorded/checked-out commit (40-hex).
    pub oid: String,
    pub state: SubmoduleState,
    /// `git describe`-style text without the parens, when present.
    pub describe: Option<String>,
}

/// Parse `git submodule status` output (one submodule per line).
///
/// Parsing is end-anchored for the describe part because submodule paths
/// may contain spaces (git does not quote them); the oid is always the
/// first 40 characters after the one-char prefix.
fn parse_status(text: &str) -> Vec<SubmoduleInfo> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.len() < 42 {
            continue; // malformed / empty — skip
        }
        let (prefix, rest) = line.split_at(1);
        let state = match prefix {
            " " => SubmoduleState::InSync,
            "-" => SubmoduleState::Uninitialized,
            "+" => SubmoduleState::Modified,
            "U" => SubmoduleState::Conflicted,
            _ => continue, // git emits only the four; be defensive
        };
        let oid = &rest[..40];
        let rest = &rest[41..]; // oid + separating space
                                // Describe is the trailing " (...)" group, if any.
        let (path, describe) = match rest.rfind(" (") {
            Some(pos) if rest.ends_with(')') => {
                (&rest[..pos], Some(rest[pos + 2..rest.len() - 1].to_string()))
            }
            _ => (rest, None),
        };
        if path.is_empty() {
            continue;
        }
        out.push(SubmoduleInfo { path: path.to_string(), oid: oid.to_string(), state, describe });
    }
    out
}

/// All direct submodules (`git submodule status`; v1 is non-recursive).
/// Empty repo without submodules → empty vec (exit 0, probe-verified).
pub async fn submodules(exec: &GitExecutor, repo: &Path) -> Result<Vec<SubmoduleInfo>, GitError> {
    // `git submodule` starts a shell, by far the slowest read there is, and
    // most repositories have none.
    if !repo.join(".gitmodules").exists() {
        return Ok(Vec::new());
    }
    let run = exec.run_ok(repo, &["submodule", "status"]).await?;
    Ok(parse_status(&run.stdout))
}

/// `git submodule update [--init] [--remote] [--force] [<path>]`.
///
/// `path` None → all submodules. `init` registers/clones missing ones;
/// `remote` moves to the remote branch tip (may differ from the recorded
/// gitlink); `force` discards local submodule changes.
pub async fn submodule_update(
    exec: &GitExecutor,
    repo: &Path,
    path: Option<&str>,
    init: bool,
    remote: bool,
    force: bool,
) -> Result<GitRun, GitError> {
    let mut args: Vec<&str> = vec!["submodule", "update"];
    if init {
        args.push("--init");
    }
    if remote {
        args.push("--remote");
    }
    if force {
        args.push("--force");
    }
    if let Some(p) = path.map(str::trim).filter(|p| !p.is_empty()) {
        args.push(p);
    }
    exec.run_ok(repo, &args).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_serialize_as_the_frontend_expects() {
        use SubmoduleState::{Conflicted, InSync, Modified, Uninitialized};
        let names = serde_json::to_string(&[InSync, Uninitialized, Modified, Conflicted]).unwrap();
        assert_eq!(names, r#"["in-sync","uninitialized","modified","conflicted"]"#);
    }

    #[test]
    fn parses_all_states() {
        let text = " ef249765e7d4535bc7282cae07ea6340880c33dc libs/child (v1)\n\
-aa249765e7d4535bc7282cae07ea6340880c399 libs/twin\n\
+c67dcba8247b37628895115d81ada7a1ab6c204c libs/child (v1-1-gc67dcba)\n\
Ubb249765e7d4535bc7282cae07ea6340880c355 libs/conflicted\n";
        let sms = parse_status(text);
        assert_eq!(sms.len(), 4);
        assert_eq!(sms[0].state, SubmoduleState::InSync);
        assert_eq!(sms[0].describe.as_deref(), Some("v1"));
        assert_eq!(sms[1].state, SubmoduleState::Uninitialized);
        assert_eq!(sms[1].describe, None);
        assert_eq!(sms[2].state, SubmoduleState::Modified);
        assert_eq!(sms[2].describe.as_deref(), Some("v1-1-gc67dcba"));
        assert_eq!(sms[3].state, SubmoduleState::Conflicted);
    }

    #[test]
    fn paths_with_spaces_parse() {
        // End-anchored describe split survives a space in the path.
        let text = " ef249765e7d4535bc7282cae07ea6340880c33dc libs/my child (v1)\n";
        let sms = parse_status(text);
        assert_eq!(sms.len(), 1);
        assert_eq!(sms[0].path, "libs/my child");
        assert_eq!(sms[0].describe.as_deref(), Some("v1"));
    }

    #[test]
    fn empty_and_malformed_skipped() {
        assert!(parse_status("").is_empty());
        assert!(parse_status("short\n").is_empty());
        assert!(parse_status("X ef249765e7d4535bc7282cae07ea6340880c33dc libs/x\n").is_empty());
    }
}
