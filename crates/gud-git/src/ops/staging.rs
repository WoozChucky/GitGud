//! Staging + commit creation. All writes go through the git binary so hooks,
//! filters and GPG behave exactly as on the CLI.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::Serialize;

use crate::executor::{GitError, GitExecutor, GitRun};
use crate::ops::status::{parse_porcelain_v2, StatusEntry};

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

/// What `git add -N` has only announced: the index has the name and nothing to
/// go back to.
#[derive(Default)]
struct Announced {
    /// Those with a file in the folder. Git looked for it, so it is neither a
    /// folder by now nor behind a link.
    here: Vec<String>,
    gone: Vec<String>,
}

/// The announced files among `paths`, and which of `paths` are missing from
/// the folder. Both of a renamed file count on their own.
async fn announced_and_missing<'a>(
    exec: &GitExecutor,
    repo: &Path,
    paths: &'a [String],
) -> Result<(Announced, Vec<&'a String>), GitError> {
    let status = ["status", "--porcelain=v2", "-z", "--no-renames", "--untracked-files=no"];
    let entries = parse_porcelain_v2(&exec.run_ok(repo, &status).await?.stdout).entries;
    let flags: HashMap<&str, &str> = entries
        .iter()
        .filter_map(|entry| match entry {
            StatusEntry::Modified { xy, path } => Some((path.as_str(), xy.as_str())),
            _ => None,
        })
        .collect();
    let (mut announced, mut missing) = (Announced::default(), Vec::new());
    for path in paths {
        match flags.get(path.as_str()) {
            Some(xy) if xy.ends_with('A') => announced.here.push(path.clone()),
            Some(&"DD") => announced.gone.push(path.clone()),
            Some(xy) if xy.ends_with('D') => missing.push(path),
            _ => {}
        }
    }
    if missing.is_empty() {
        return Ok((announced, missing));
    }
    // Without its file, one looks like an empty file of the last commit. Only
    // there it is new. This lists it like one that is staged, which the status
    // tells apart; before the first commit it fails, and all of them are new.
    let new = ["diff-index", "--cached", "--no-renames", "--diff-filter=A", "--name-only", "-z", "HEAD"];
    let run = exec.run(repo, &new).await?;
    let new: Option<HashSet<&str>> = (run.code == Some(0)).then(|| run.stdout.split('\0').collect());
    missing.retain(|path| {
        let is_unstaged = flags[path.as_str()].starts_with('.');
        let is_announced = is_unstaged && new.as_ref().is_none_or(|new| new.contains(path.as_str()));
        if is_announced {
            announced.gone.push((*path).clone());
        }
        !is_announced
    });
    Ok((announced, missing))
}

/// What took the place of a file that is missing: a folder with something in
/// it, or a file where one of its folders was. Git would delete it.
fn in_the_way(repo: &Path, path: &str) -> Option<String> {
    let is_full = |dir: &Path| std::fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_some());
    let place = Path::new(path);
    let found = place.ancestors().filter(|part| !part.as_os_str().is_empty()).find(|part| {
        let here = repo.join(part);
        let Ok(meta) = std::fs::symlink_metadata(&here) else { return false };
        if *part == place {
            meta.is_dir() && is_full(&here)
        } else {
            !meta.is_dir()
        }
    })?;
    Some(found.to_string_lossy().replace('\\', "/"))
}

/// Throws away unstaged work: tracked files go back to what is staged (or
/// committed); untracked files are deleted, and those that are only announced.
/// Staged changes stay, and so does everything that is not named here.
pub async fn discard(
    exec: &GitExecutor,
    repo: &Path,
    tracked: &[String],
    untracked: &[String],
) -> Result<(), GitError> {
    let (announced, missing) = if tracked.is_empty() {
        Default::default()
    } else {
        announced_and_missing(exec, repo, tracked).await?
    };
    // What goes makes room for what comes back: on Windows, a name that differs
    // only in case is the same file.
    for path in &announced.here {
        let file = repo.join(path);
        // A repository can be announced too, and stays like an untracked one.
        if std::fs::symlink_metadata(&file).is_ok_and(|meta| !meta.is_dir()) {
            std::fs::remove_file(&file).map_err(GitError::Io)?;
        }
    }
    let announced = [announced.here, announced.gone].concat();
    if !announced.is_empty() {
        let args = ["update-index", "--force-remove", "-z", "--stdin"];
        let run = exec.run_with_stdin(repo, &args, format!("{}\0", announced.join("\0")).as_bytes()).await?;
        if run.code != Some(0) {
            return Err(GitError::Failed { code: run.code, stderr: run.stderr });
        }
    }
    delete_untracked(exec, repo, untracked).await?;
    if let Some((path, thing)) = missing.iter().find_map(|path| Some((path, in_the_way(repo, path)?))) {
        return Err(GitError::InvalidArg(format!("{thing} is in the way of {path}: move it away first")));
    }
    let known: HashSet<&String> = announced.iter().collect();
    let tracked: Vec<String> = tracked.iter().filter(|path| !known.contains(path)).cloned().collect();
    if !tracked.is_empty() {
        run_on_paths(exec, repo, &["restore", "--worktree"], &tracked).await?;
    }
    Ok(())
}

async fn delete_untracked(exec: &GitExecutor, repo: &Path, untracked: &[String]) -> Result<(), GitError> {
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
