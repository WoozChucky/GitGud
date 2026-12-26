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

use serde::{Deserialize, Serialize};

use crate::executor::{GitError, GitExecutor, GitRun};
use crate::ops::ending::metadata;
use crate::ops::status::{status, StatusEntry};

/// The objects of the versions in a conflict. They tell it from the next one of
/// the same file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stages {
    pub base: Option<String>,
    pub ours: Option<String>,
    pub theirs: Option<String>,
}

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
    pub stages: Stages,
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
    /// Why the file cannot be read now, for example because another program has it
    /// open. Then nothing is known about its content.
    pub error: Option<String>,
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
    /// Write the given content and stage nothing: not all of it is solved yet.
    Keep(String),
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

/// `None` when there is no file. One that cannot be read now, as another program
/// has it open, is an error: to take it for a missing one could replace it.
pub(super) fn read_if_there(repo: &Path, path: &str) -> Result<Option<Vec<u8>>, GitError> {
    match metadata(repo, path.as_bytes())? {
        Some(metadata) if !metadata.is_dir() => {
            let named = |error: std::io::Error| std::io::Error::new(error.kind(), format!("{path}: {error}"));
            std::fs::read(repo.join(path)).map(Some).map_err(|error| GitError::Io(named(error)))
        }
        _ => Ok(None),
    }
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
    let mut stages = stages_in(&run.stdout);

    let mut out = Vec::new();
    for (path, xy) in conflicted {
        let stages = stages.remove(&path).unwrap_or_default();
        let mut binary = false;
        let (bytes, error) = match read_if_there(repo, &path) {
            Ok(bytes) => (bytes, None),
            // The others can be solved meanwhile.
            Err(error) => (None, Some(error.to_string())),
        };
        let worktree = bytes.and_then(|bytes| match String::from_utf8(bytes) {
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
            has_base: stages.base.is_some(),
            has_ours: stages.ours.is_some(),
            has_theirs: stages.theirs.is_some(),
            stages,
            binary,
            worktree,
            has_markers,
            error,
        });
    }
    Ok(out)
}

fn stages_in(list: &str) -> HashMap<String, Stages> {
    let mut all: HashMap<_, Stages> = HashMap::new();
    for record in list.split('\0') {
        let Some((about, path)) = record.split_once('\t') else { continue };
        let [_, oid, stage] = about.split(' ').collect::<Vec<_>>()[..] else { continue };
        let of = all.entry(path.to_owned()).or_default();
        match stage {
            "1" => of.base = Some(oid.to_owned()),
            "2" => of.ours = Some(oid.to_owned()),
            "3" => of.theirs = Some(oid.to_owned()),
            _ => {}
        }
    }
    all
}

/// [`resolve_conflict`], but only of the conflict with these versions, looked at
/// right before. None at all are those of a file that is in no conflict.
pub async fn resolve_this_conflict(
    exec: &GitExecutor,
    repo: &Path,
    path: &str,
    strategy: ResolveStrategy,
    expected: &Stages,
) -> Result<GitRun, GitError> {
    let run = exec.run_ok_lossy(repo, &["--literal-pathspecs", "ls-files", "-u", "-z", "--", path]).await?;
    if stages_in(&run.stdout).remove(path).unwrap_or_default() != *expected {
        return Err(GitError::OtherConflict);
    }
    resolve_conflict(exec, repo, path, strategy).await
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
    let modes = modes(exec, repo, path).await?;
    let mode = match strategy {
        ResolveStrategy::Ours => modes[1].clone(),
        ResolveStrategy::Theirs => modes[2].clone(),
        ResolveStrategy::Manual(_) | ResolveStrategy::Accept => {
            let [base, ours, theirs] = modes;
            // Who has changed it is right.
            if ours == base {
                theirs
            } else {
                ours
            }
        }
        ResolveStrategy::Keep(_) if modes.iter().all(Option::is_none) => {
            // Its text has markers, which have no place in a file that is solved.
            return Err(GitError::InvalidArg(format!("{path} is not in conflict: nothing was written")));
        }
        ResolveStrategy::Keep(_) | ResolveStrategy::Delete => None,
    };
    match strategy {
        ResolveStrategy::Ours | ResolveStrategy::Theirs => {
            let flag = if matches!(strategy, ResolveStrategy::Ours) { "--ours" } else { "--theirs" };
            let run = exec.run(repo, &["--literal-pathspecs", "checkout", flag, "--", path]).await?;
            if run.code != Some(0) {
                return Ok(run); // missing stage: git's own error message
            }
        }
        ResolveStrategy::Manual(content) => write(repo, path, &content)?,
        ResolveStrategy::Keep(content) => {
            write(repo, path, &content)?;
            // Nothing else, but the answer is that of Git.
            return exec.run(repo, &["--literal-pathspecs", "ls-files", "-u", "--", path]).await;
        }
        // The external tool (or manual edit) wrote the resolution.
        ResolveStrategy::Accept => {}
        ResolveStrategy::Delete => {
            // Best effort: git rm handles the unmerged index entry; an
            // already-absent worktree file is fine (--ignore-unmatch).
            let _ = std::fs::remove_file(repo.join(path));
            return also_sparse(exec, repo, &["rm", "-f", "--quiet", "--ignore-unmatch"], path).await;
        }
    }
    let run = also_sparse(exec, repo, &["add", "-A"], path).await?;
    if run.code == Some(0) {
        keep_mode(exec, repo, path, mode).await?;
    }
    Ok(run)
}

fn write(repo: &Path, path: &str, content: &str) -> Result<(), GitError> {
    // Writing goes through a link, to a file that is none of this repository.
    if let Some(link) = link_on_the_way(repo, path) {
        return Err(GitError::InvalidArg(format!("{link} is a link: nothing was written")));
    }
    let file = repo.join(path);
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(GitError::Io)?; // it went with its last file
    }
    std::fs::write(file, content.as_bytes()).map_err(GitError::Io)
}

/// Git writes files in conflict into the folder even when the checkout is a
/// sparse one without them, but then refuses to stage them.
async fn also_sparse(
    exec: &GitExecutor,
    repo: &Path,
    command: &[&str],
    path: &str,
) -> Result<GitRun, GitError> {
    let with = [&["--literal-pathspecs"], command, &["--sparse", "--", path]].concat();
    let run = exec.run(repo, &with).await?;
    if run.code != Some(129) {
        return Ok(run);
    }
    // Before 2.34, Git does not know the option.
    exec.run(repo, &[&["--literal-pathspecs"], command, &["--", path]].concat()).await
}

/// The modes of base, ours and theirs.
async fn modes(exec: &GitExecutor, repo: &Path, path: &str) -> Result<[Option<String>; 3], GitError> {
    let run = exec.run_ok_lossy(repo, &["--literal-pathspecs", "ls-files", "-u", "-z", "--", path]).await?;
    let mut modes = [None, None, None];
    for record in run.stdout.split('\0') {
        let Some((about, _)) = record.split_once('\t').filter(|(_, of)| *of == path) else { continue };
        let [mode, _, stage] = about.split(' ').collect::<Vec<_>>()[..] else { continue };
        let stage = stage.parse::<usize>().ok().and_then(|stage| modes.get_mut(stage.wrapping_sub(1)));
        stage.into_iter().for_each(|stage| *stage = Some(mode.to_owned()));
    }
    Ok(modes)
}

/// On Windows a file cannot say whether it is a program, and Git would take the
/// mode of ours.
async fn keep_mode(
    exec: &GitExecutor,
    repo: &Path,
    path: &str,
    mode: Option<String>,
) -> Result<(), GitError> {
    let flag = match mode.as_deref() {
        Some("100755") => "--chmod=+x",
        Some("100644") => "--chmod=-x",
        _ => return Ok(()),
    };
    let has_modes = exec.run(repo, &["config", "--type=bool", "core.fileMode"]).await?;
    if has_modes.stdout.trim() != "false" {
        return Ok(());
    }
    let args = ["--literal-pathspecs", "ls-files", "-s", "-z", "--", path];
    let staged = exec.run_ok_lossy(repo, &args).await?.stdout;
    let is_file = staged.starts_with("100755 ") || staged.starts_with("100644 ");
    if is_file && !staged.starts_with(mode.as_deref().unwrap_or_default()) {
        exec.run_ok(repo, &["update-index", flag, "--", path]).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ls-files -u -z` record parsing drives stage presence; the shape is
    /// verified against git 2.56 in tests/conflicts.rs (real fixtures).
    #[test]
    fn stage_record_shape() {
        let stages = stages_in("100644 aaaa 1\ta.txt\u{0}100644 bbbb 2\ta.txt\u{0}");
        assert_eq!(
            stages["a.txt"],
            Stages { base: Some("aaaa".into()), ours: Some("bbbb".into()), theirs: None }
        );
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
