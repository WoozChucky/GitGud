//! Staging + commit creation. All writes go through the git binary so hooks,
//! filters and GPG behave exactly as on the CLI.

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

/// Stage paths (`git add`). Empty path list = stage everything
/// (`git add -A`), matching the "stage all" action.
pub async fn stage(exec: &GitExecutor, repo: &Path, paths: &[String]) -> Result<GitRun, GitError> {
    if paths.is_empty() {
        return exec.run_ok(repo, &["add", "-A"]).await;
    }
    run_on_paths(exec, repo, &["add"], paths).await
}

/// Unstage paths back to their HEAD state. For files only in the index
/// (newly added), they become untracked again. HEAD is left implicit so this
/// also works before the first commit.
pub async fn unstage(exec: &GitExecutor, repo: &Path, paths: &[String]) -> Result<GitRun, GitError> {
    if paths.is_empty() {
        return exec.run_ok(repo, &["reset", "-q"]).await;
    }
    run_on_paths(exec, repo, &["reset", "-q"], paths).await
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
    let mut args: Vec<&str> = vec!["commit", "-m", message];
    if opts.amend {
        args.push("--amend");
    }
    if opts.sign_off {
        args.push("--signoff");
    }
    if opts.allow_empty {
        args.push("--allow-empty");
    }
    exec.run_ok(repo, &args).await
}
