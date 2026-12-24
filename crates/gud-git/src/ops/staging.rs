//! Staging + commit creation. All writes go through the git binary so hooks,
//! filters and GPG behave exactly as on the CLI.

use std::collections::HashSet;
use std::path::Path;

use serde::Serialize;

use crate::executor::{GitError, GitExecutor, GitRun};

/// Runs `args` on exactly these paths. They go through stdin: a long list
/// does not fit on a Windows command line, and as literal pathspecs a file
/// called `[id].tsx` means that file, not a pattern.
async fn run_on_paths(
    exec: &GitExecutor,
    repo: &Path,
    args: &[&str],
    paths: &[String],
) -> Result<GitRun, GitError> {
    let mut full = vec!["--literal-pathspecs"];
    full.extend(args);
    full.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
    let run = exec.run_with_stdin(repo, &full, paths.join("\0").as_bytes()).await?;
    if run.code != Some(0) {
        return Err(GitError::Failed { code: run.code, stderr: run.stderr });
    }
    Ok(run)
}

/// The files in conflict. To git, staging one marks it as resolved, and
/// unstaging one forgets the conflict; both leave the markers in the file.
async fn conflicts(exec: &GitExecutor, repo: &Path) -> Result<HashSet<String>, GitError> {
    // `<mode> SP <oid> SP <stage> TAB <path> NUL`
    let run = exec.run_ok(repo, &["ls-files", "-u", "-z"]).await?;
    Ok(run
        .stdout
        .split('\0')
        .filter_map(|record| record.split_once('\t'))
        .map(|(_, path)| path.to_string())
        .collect())
}

/// Refuses `paths` when one of them is in conflict, or a folder with a file
/// that is.
fn refuse_conflicts(conflicts: &HashSet<String>, paths: &[String]) -> Result<(), GitError> {
    match conflicts.iter().find(|file| paths.iter().any(|path| Path::new(file).starts_with(path))) {
        Some(file) => Err(GitError::InvalidArg(format!("{file} is in conflict: resolve it first"))),
        None => Ok(()),
    }
}

/// Runs `args` on every path that the git command `list` prints, except those
/// in conflict.
async fn run_on_others(
    exec: &GitExecutor,
    repo: &Path,
    args: &[&str],
    list: &[&str],
    conflicts: &HashSet<String>,
) -> Result<GitRun, GitError> {
    let listed = exec.run_ok(repo, list).await?;
    let others: Vec<String> = listed
        .stdout
        .split('\0')
        .filter(|path| !path.is_empty() && !conflicts.contains(*path))
        .map(str::to_string)
        .collect();
    if others.is_empty() {
        return Ok(listed); // to git, no paths would mean all of them
    }
    run_on_paths(exec, repo, args, &others).await
}

/// Stage paths (`git add`). An empty list stages everything that is not in
/// conflict. A path in conflict is refused: only
/// [`resolve_conflict`](crate::ops::conflicts::resolve_conflict) stages those.
pub async fn stage(exec: &GitExecutor, repo: &Path, paths: &[String]) -> Result<GitRun, GitError> {
    let conflicts = conflicts(exec, repo).await?;
    if !paths.is_empty() {
        refuse_conflicts(&conflicts, paths)?;
        return run_on_paths(exec, repo, &["add"], paths).await;
    }
    if conflicts.is_empty() {
        return exec.run_ok(repo, &["add", "-A"]).await;
    }
    // Changed and deleted files on their own: without `-u`, git refuses one in
    // an ignored folder, and `-f` would let ignored files in.
    run_on_others(exec, repo, &["add", "-u"], &["ls-files", "-m", "-z"], &conflicts).await?;
    let untracked = ["ls-files", "-o", "--exclude-standard", "-z"];
    run_on_others(exec, repo, &["add"], &untracked, &conflicts).await
}

/// Unstage paths back to their HEAD state. For files only in the index
/// (newly added), they become untracked again. HEAD is left implicit so this
/// also works before the first commit. An empty list unstages everything that
/// is not in conflict; a path in conflict is refused.
pub async fn unstage(exec: &GitExecutor, repo: &Path, paths: &[String]) -> Result<GitRun, GitError> {
    let conflicts = conflicts(exec, repo).await?;
    if !paths.is_empty() {
        refuse_conflicts(&conflicts, paths)?;
        return run_on_paths(exec, repo, &["reset", "-q"], paths).await;
    }
    if conflicts.is_empty() {
        return exec.run_ok(repo, &["reset", "-q"]).await;
    }
    // Both names of a renamed file.
    let list = ["diff", "--cached", "--name-only", "--no-renames", "-z"];
    run_on_others(exec, repo, &["reset", "-q"], &list, &conflicts).await
}

/// Throws away unstaged work: tracked files go back to what is staged (or
/// committed), untracked files are deleted. Staged changes stay.
pub async fn discard(
    exec: &GitExecutor,
    repo: &Path,
    tracked: &[String],
    untracked: &[String],
) -> Result<(), GitError> {
    if !tracked.is_empty() {
        run_on_paths(exec, repo, &["restore", "--worktree"], tracked).await?;
    }
    // `git clean` cannot read paths from stdin. An empty list would mean the
    // whole repository, so there is no call without paths.
    let mut rest = untracked;
    while !rest.is_empty() {
        let mut length = 0;
        let fits = rest
            .iter()
            .take_while(|path| {
                length += path.len() + 3;
                length < 16_000
            })
            .count()
            .max(1);
        let (batch, later) = rest.split_at(fits);
        let mut args = vec!["--literal-pathspecs", "clean", "-f", "-d", "-q", "--"];
        args.extend(batch.iter().map(String::as_str));
        exec.run_ok(repo, &args).await?;
        rest = later;
    }
    Ok(())
}

/// Apply one hunk's patch to the index (`git apply --cached`, patch fed
/// via stdin — no temp files, byte-exact). The patch is the diff
/// file header + a single hunk, from
/// [`patch_for_hunk`](crate::ops::diff::patch_for_hunk).
pub async fn stage_hunk(exec: &GitExecutor, repo: &Path, patch: &str) -> Result<(), GitError> {
    apply_patch(exec, repo, patch, false).await
}

/// Reverse-apply one hunk's patch to the index (`git apply --cached
/// --reverse`) = unstage just that hunk.
pub async fn unstage_hunk(exec: &GitExecutor, repo: &Path, patch: &str) -> Result<(), GitError> {
    apply_patch(exec, repo, patch, true).await
}

async fn apply_patch(exec: &GitExecutor, repo: &Path, patch: &str, reverse: bool) -> Result<(), GitError> {
    let mut args: Vec<&str> = vec!["apply", "--cached"];
    if reverse {
        args.push("--reverse");
    }
    let run = exec.run_with_stdin(repo, &args, patch.as_bytes()).await?;
    if run.code != Some(0) {
        return Err(GitError::Failed { code: run.code, stderr: run.stderr });
    }
    Ok(())
}

/// `git apply <patch-file>` onto the working tree (the sidebar branch
/// menu's "Apply patch…"). Unlike the hunk helpers
/// above this touches the worktree, not the index, and the full output
/// (success prints nothing; conflicts print git's reject list) goes back
/// to the UI as a [`GitRun`].
pub async fn apply_patch_file(exec: &GitExecutor, repo: &Path, patch_path: &str) -> Result<GitRun, GitError> {
    exec.run(repo, &["apply", patch_path]).await
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct CommitOptions {
    /// `--amend`: replace HEAD instead of creating a new commit.
    pub amend: bool,
    /// `--signoff`: append Signed-off-by trailer.
    pub sign_off: bool,
    /// `--allow-empty`: commit without changes (used by tests/fixtures).
    pub allow_empty: bool,
    /// `--only`: with `amend`, change the message and leave staged files
    /// staged.
    pub message_only: bool,
    /// Commit only while this is still the checked-out commit.
    pub expected_head: Option<String>,
}

/// Commit the index with `message`. Hook failures surface as
/// [`GitError::Failed`] with git's stderr, so the UI can show the hook's
/// output.
pub async fn commit(
    exec: &GitExecutor,
    repo: &Path,
    message: &str,
    opts: &CommitOptions,
) -> Result<GitRun, GitError> {
    if let Some(expected) = &opts.expected_head {
        let head = exec.run_ok(repo, &["rev-parse", "HEAD"]).await?;
        if head.stdout.trim() != expected {
            return Err(GitError::InvalidArg(
                "another commit is checked out by now: nothing was changed".into(),
            ));
        }
    }
    // Through stdin: a long message does not fit on a Windows command line.
    // Git treats it like one given with `-m`.
    let mut args: Vec<&str> = vec!["commit", "-F", "-"];
    if opts.amend {
        args.push("--amend");
    }
    if opts.message_only {
        args.push("--only");
    }
    if opts.sign_off {
        args.push("--signoff");
    }
    // The message of an empty commit can be changed like any other.
    if opts.allow_empty || (opts.amend && opts.message_only) {
        args.push("--allow-empty");
    }
    let run = exec.run_with_stdin(repo, &args, message.as_bytes()).await?;
    if run.code != Some(0) {
        return Err(GitError::Failed { code: run.code, stderr: run.stderr });
    }
    Ok(run)
}
