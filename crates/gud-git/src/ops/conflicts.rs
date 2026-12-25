//! Conflict listing + resolution (Phase 3 part 3).
//!
//! Conflict resolution is app-side: unlike the editor helpers (parts 1-2)
//! no subprocess launches git here — the app reads the unmerged index
//! state, applies the user's resolution to the worktree and stages it.
//! The resolver is operation-agnostic: rebase, merge and cherry-pick
//! conflicts all present as unmerged index entries.
//!
//! Stage semantics (ground truth): 1 = base (common ancestor, absent for
//! add/add), 2 = ours, 3 = theirs. **Rebase inversion:** during a rebase
//! stage 2 is the *onto/upstream* side and stage 3 the *replayed commit*
//! — the opposite of merge intuition (probe-verified).

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;

use crate::executor::{GitError, GitExecutor, GitRun};
use crate::ops::status::{status, StatusEntry};

/// One conflicted file: which stages exist, plus the current worktree
/// content (conflict markers intact) for the manual-edit prefill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConflictFile {
    pub path: String,
    /// Porcelain v2 unmerged flags: DD AA UU AU UA DU UD.
    pub xy: String,
    pub has_base: bool,
    pub has_ours: bool,
    pub has_theirs: bool,
    /// Worktree content is not valid UTF-8 (binary) — the UI disables
    /// manual editing; Ours/Theirs stay byte-exact (git writes the blob).
    pub binary: bool,
    /// Current worktree content, `None` when binary or the file is absent
    /// (deleted-by-them shapes).
    pub worktree: Option<String>,
    /// Worktree content still carries conflict markers: a line
    /// starting with ≥7 `<` or ≥7 `>`. Gates the external-tool "Stage"
    /// (accept) button — staging a file with markers stages the conflict.
    /// Bare `=======` lines are ambiguous (markdown) and ignored; binary
    /// content is always `false` (unreadable).
    pub has_markers: bool,
}

/// Does `content` still contain unresolved conflict markers? Two distinctive
/// shapes count: `<<<<<<< ` (7+) and `>>>>>>> ` (7+). Pure fn, unit-tested.
pub fn has_conflict_markers(content: &str) -> bool {
    content.lines().any(|line| line.starts_with("<<<<<<<") || line.starts_with(">>>>>>>"))
}

/// How the user resolved a conflicted file.
#[derive(Debug, Clone)]
pub enum ResolveStrategy {
    /// Take stage 2 (ours); git writes the blob to the worktree.
    Ours,
    /// Take stage 3 (theirs); git writes the blob to the worktree.
    Theirs,
    /// Write the given content (UTF-8) — the manual-merge path.
    Manual(String),
    /// Accept whatever the worktree file holds now: `git add -A`
    /// stages the current content — the "tool resolved it" half of the
    /// external merge-tool loop. Also stages a deletion.
    Accept,
    /// Remove the file and stage the deletion.
    Delete,
}

/// The file itself or a folder it is in, when that is a link. On Windows,
/// junctions count.
pub(super) fn link_on_the_way(repo: &Path, path: &str) -> Option<String> {
    let folders = path.match_indices('/').map(|(at, _)| &path[..at]);
    let is_link =
        |part: &&str| std::fs::symlink_metadata(repo.join(part)).is_ok_and(|meta| meta.is_symlink());
    folders.chain([path]).find(is_link).map(String::from)
}

/// List every unmerged file with its stage presence and worktree content.
/// Two git calls regardless of conflict count: `status` (xy codes) +
/// `ls-files -u -z` (stage oids).
pub async fn conflict_files(exec: &GitExecutor, repo: &Path) -> Result<Vec<ConflictFile>, GitError> {
    let report = status(exec, repo).await?;
    let conflicted: Vec<(String, String)> = report
        .entries
        .iter()
        .filter_map(|e| match e {
            StatusEntry::Conflicted { xy, path } => Some((path.clone(), xy.clone())),
            _ => None,
        })
        .collect();
    if conflicted.is_empty() {
        return Ok(Vec::new());
    }

    // `git ls-files -u -z`: `<mode> SP <oid> SP <stage> TAB <path> NUL`
    // per stage record; a missing side simply has no record. Paths are
    // NUL-terminated and unquoted (safe for non-ASCII); split at the
    // FIRST tab (the left part is fixed-format, paths may contain tabs).
    let run = exec.run_ok(repo, &["ls-files", "-u", "-z"]).await?;
    let mut stages: HashMap<String, [bool; 3]> = HashMap::new();
    for rec in run.stdout.split('\0') {
        let Some((left, path)) = rec.split_once('\t') else { continue };
        let mut it = left.split(' ');
        let _mode = it.next();
        let _oid = it.next();
        if let Some(stage) = it.next().and_then(|s| s.parse::<usize>().ok()) {
            if (1..=3).contains(&stage) {
                stages.entry(path.to_string()).or_default()[stage - 1] = true;
            }
        }
    }

    let mut out = Vec::new();
    for (path, xy) in conflicted {
        let st = stages.get(&path).copied().unwrap_or([false, false, false]);
        let mut binary = false;
        let worktree =
            std::fs::read(repo.join(&path)).ok().and_then(|bytes| match String::from_utf8(bytes) {
                Ok(s) => Some(s),
                Err(_) => {
                    binary = true;
                    None
                }
            });
        let has_markers = worktree.as_deref().map(has_conflict_markers).unwrap_or(false);
        out.push(ConflictFile {
            path,
            xy,
            has_base: st[0],
            has_ours: st[1],
            has_theirs: st[2],
            binary,
            worktree,
            has_markers,
        });
    }
    Ok(out)
}

/// Apply a resolution: Ours/Theirs let git write the stage blob straight
/// to the worktree (binary-safe, never round-trips the UI), Manual writes
/// the given content, Delete removes the file. Every branch then stages
/// the path, which clears its unmerged state (`git add -A` also stages
/// deletions; `git rm -f --ignore-unmatch` covers unmerged + absent).
/// A non-zero exit is returned as-is (e.g. "no 'ours' side" when the
/// stage is missing) — the caller surfaces git's stderr. Paths are literal:
/// `[id].tsx` must not touch `i.tsx`.
pub async fn resolve_conflict(
    exec: &GitExecutor,
    repo: &Path,
    path: &str,
    strategy: ResolveStrategy,
) -> Result<GitRun, GitError> {
    match strategy {
        ResolveStrategy::Ours | ResolveStrategy::Theirs => {
            let flag = if matches!(strategy, ResolveStrategy::Ours) { "--ours" } else { "--theirs" };
            let run = exec.run(repo, &["--literal-pathspecs", "checkout", flag, "--", path]).await?;
            if run.code != Some(0) {
                return Ok(run); // missing stage: git's own error message
            }
            exec.run(repo, &["--literal-pathspecs", "add", "-A", "--", path]).await
        }
        ResolveStrategy::Manual(content) => {
            // Writing goes through a link, to a file that is none of this repository.
            if let Some(link) = link_on_the_way(repo, path) {
                return Err(GitError::InvalidArg(format!("{link} is a link: nothing was written")));
            }
            let file = repo.join(path);
            if let Some(folder) = file.parent() {
                std::fs::create_dir_all(folder).map_err(GitError::Io)?; // it went with its last file
            }
            std::fs::write(file, content.as_bytes()).map_err(GitError::Io)?;
            exec.run(repo, &["--literal-pathspecs", "add", "-A", "--", path]).await
        }
        ResolveStrategy::Accept => {
            // Stage the worktree as-is: the external tool (or manual edit)
            // wrote the resolution; `add -A` also stages a deletion.
            exec.run(repo, &["--literal-pathspecs", "add", "-A", "--", path]).await
        }
        ResolveStrategy::Delete => {
            // Best effort: git rm handles the unmerged index entry; an
            // already-absent worktree file is fine (--ignore-unmatch).
            let _ = std::fs::remove_file(repo.join(path));
            let args = ["--literal-pathspecs", "rm", "-f", "--quiet", "--ignore-unmatch", "--", path];
            exec.run(repo, &args).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ls-files -u -z` record parsing drives stage presence; the shape is
    /// verified against git 2.56 in tests/conflicts.rs (real fixtures).
    #[test]
    fn stage_record_shape() {
        // Mirror the parsing loop on a golden record set.
        let stdout = "100644 aaaa 1\ta.txt\u{0}100644 bbbb 2\ta.txt\u{0}";
        let mut stages: HashMap<String, [bool; 3]> = HashMap::new();
        for rec in stdout.split('\0') {
            let Some((left, path)) = rec.split_once('\t') else { continue };
            let mut it = left.split(' ');
            let _mode = it.next();
            let _oid = it.next();
            if let Some(stage) = it.next().and_then(|s| s.parse::<usize>().ok()) {
                if (1..=3).contains(&stage) {
                    stages.entry(path.to_string()).or_default()[stage - 1] = true;
                }
            }
        }
        assert_eq!(stages["a.txt"], [true, true, false]);
    }

    /// Marker detection: the two distinctive shapes count, bare
    /// `=======` (ambiguous markdown) does not, marker-free text does not.
    #[test]
    fn conflict_marker_scan() {
        assert!(has_conflict_markers("a\n<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> branch\nz"));
        assert!(has_conflict_markers(">>>>>>> feature\n"));
        assert!(!has_conflict_markers("just text\n"));
        assert!(!has_conflict_markers("a markdown separator\n=======\nmore\n"));
        assert!(!has_conflict_markers(""));
        // 6 chars is not a marker; 7+ is (starts_with is prefix-lenient).
        assert!(!has_conflict_markers("<<<<<< short\n"));
        assert!(has_conflict_markers("<<<<<<<< even longer\n"));
        // Markers must start the line.
        assert!(!has_conflict_markers("x <<<<<<< y\n"));
    }
}
