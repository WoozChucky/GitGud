//! Merges, reverts, cherry-picks and rebases that stopped and wait for
//! somebody: what they are about, and how they go on or end.
//!
//! What `--abort` and `--skip` do with work that is not part of the operation
//! (tried with Git 2.52, see `tests/stopped.rs`):
//!
//! - After a merge, revert or cherry-pick they are a `git reset --merge`. That
//!   keeps changes which are not staged. It throws away **everything staged**
//!   without a word: a change from before the merge that was staged since, and
//!   a new file, which is then nowhere any more. When a file of the operation
//!   was changed further and not staged, Git refuses and changes nothing.
//! - After a rebase it is a `git reset --hard`. All changes of tracked files go
//!   without a word, and new files that were staged.
//! - A file that Git does not know is never replaced: Git refuses.
//! - What `--autostash` put away comes back. When it does not fit, Git says so
//!   and keeps it in the list of stashes.
//!
//! Hence [`abort`] and [`skip`] first take own files out of the index, where
//! that saves them, and refuse as long as something goes that nobody agreed to.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::executor::{GitError, GitExecutor, GitRun};
use crate::ops::staging::run_on_paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoppedKind {
    Merge,
    Revert,
    CherryPick,
    Rebase,
}

/// What one side of a conflict is called. Whatever is not known is `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Named {
    pub branch: Option<String>,
    pub oid: Option<String>,
    pub subject: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Stopped {
    pub kind: StoppedKind,
    /// The commit that is merged, reverted or applied. `None` between two of
    /// them, where there is nothing to skip.
    pub oid: Option<String>,
    /// Stage 2. In a rebase it is the branch to build on, not the own one.
    pub ours: Named,
    /// Stage 3. In a rebase it is the own branch, with the commit that is
    /// applied. For a revert it is that commit too, and its side is what was there
    /// before it.
    pub theirs: Named,
    /// What Git would write into the commit, without its remarks.
    pub message: String,
    /// Nothing is staged, so the commit would be empty. A merge can be committed
    /// all the same: it took everything from ours.
    pub is_empty: bool,
}

/// What is going on, before anything more is asked.
struct Found {
    kind: StoppedKind,
    oid: Option<String>,
    git_dir: PathBuf,
}

pub(super) async fn git_dir(exec: &GitExecutor, repo: &Path) -> Result<PathBuf, GitError> {
    let run = exec.run_ok(repo, &["rev-parse", "--absolute-git-dir"]).await?;
    Ok(PathBuf::from(run.stdout.trim()))
}

/// The commit that a mark such as `CHERRY_PICK_HEAD` names. Usually that is a
/// file, but Git can keep all of them in tables.
pub(super) async fn marked_commit(
    exec: &GitExecutor,
    repo: &Path,
    git_dir: &Path,
    name: &str,
) -> Result<Option<String>, GitError> {
    let first =
        |text: &str| text.lines().next().map(str::trim).filter(|oid| !oid.is_empty()).map(String::from);
    if let Ok(text) = std::fs::read_to_string(git_dir.join(name)) {
        return Ok(first(&text));
    }
    if !git_dir.join("reftable").is_dir() {
        return Ok(None);
    }
    Ok(first(&exec.run(repo, &["rev-parse", "-q", "--verify", name]).await?.stdout))
}

async fn find(exec: &GitExecutor, repo: &Path) -> Result<Option<Found>, GitError> {
    let git_dir = git_dir(exec, repo).await?;
    // `git am` uses the same folder for something else.
    let is_mail = git_dir.join("rebase-apply/applying").exists();
    if git_dir.join("rebase-merge").is_dir() || (git_dir.join("rebase-apply").is_dir() && !is_mail) {
        // With `--rebase-merges` it can stop in a merge.
        let oid = match marked_commit(exec, repo, &git_dir, "MERGE_HEAD").await? {
            None => marked_commit(exec, repo, &git_dir, "REBASE_HEAD").await?,
            merged => merged,
        };
        return Ok(Some(Found { kind: StoppedKind::Rebase, oid, git_dir }));
    }
    for (name, kind) in [
        ("MERGE_HEAD", StoppedKind::Merge),
        ("CHERRY_PICK_HEAD", StoppedKind::CherryPick),
        ("REVERT_HEAD", StoppedKind::Revert),
    ] {
        if let Some(oid) = marked_commit(exec, repo, &git_dir, name).await? {
            return Ok(Some(Found { kind, oid: Some(oid), git_dir }));
        }
    }
    // One of several was committed by hand, and the others wait.
    let todo = std::fs::read_to_string(git_dir.join("sequencer/todo")).unwrap_or_default();
    let kind = match todo.split_whitespace().next() {
        Some("pick") => StoppedKind::CherryPick,
        Some("revert") => StoppedKind::Revert,
        _ => return Ok(None),
    };
    Ok(Some(Found { kind, oid: None, git_dir }))
}

/// The operation that waits, if any. A rebase counts before the cherry-pick it
/// is made of.
pub async fn stopped(exec: &GitExecutor, repo: &Path) -> Result<Option<Stopped>, GitError> {
    let Some(Found { kind, oid, git_dir }) = find(exec, repo).await? else { return Ok(None) };
    let words = std::fs::read(git_dir.join("MERGE_MSG")).unwrap_or_default();
    let words = String::from_utf8_lossy(&words).into_owned();
    let is_empty = async {
        let staged = exec.run(repo, &["diff-index", "--cached", "--quiet", "HEAD"]).await?;
        Ok(staged.code == Some(0))
    };
    let sides = sides(exec, repo, kind, oid.as_deref(), &git_dir, &words);
    let (message, is_empty, (ours, theirs)) =
        tokio::try_join!(without_remarks(exec, repo, &words), is_empty, sides)?;
    Ok(Some(Stopped { kind, oid, ours, theirs, message, is_empty }))
}

/// The user may have chosen another sign for remarks, which Git knows.
async fn without_remarks(exec: &GitExecutor, repo: &Path, words: &str) -> Result<String, GitError> {
    if words.is_empty() {
        return Ok(String::new());
    }
    let run = exec.run_with_stdin(repo, &["stripspace", "--strip-comments"], words.as_bytes()).await?;
    Ok(run.stdout.trim_end().to_owned())
}

async fn sides(
    exec: &GitExecutor,
    repo: &Path,
    kind: StoppedKind,
    oid: Option<&str>,
    git_dir: &Path,
    words: &str,
) -> Result<(Named, Named), GitError> {
    if kind != StoppedKind::Rebase {
        let theirs = async {
            let Some(oid) = oid else { return Ok(Named::default()) };
            let mut named = named(exec, repo, oid).await?;
            if kind == StoppedKind::Merge {
                named.branch = merged_branch(&refs_at(exec, repo, oid).await?, words);
            }
            Ok(named)
        };
        return tokio::try_join!(checked_out(exec, repo), theirs);
    }
    let read = |name: &str| {
        let folders = ["rebase-merge", "rebase-apply"].into_iter();
        let mut texts = folders.filter_map(|dir| std::fs::read_to_string(git_dir.join(dir).join(name)).ok());
        texts.next().map(|text| text.trim().to_owned()).filter(|text| !text.is_empty())
    };
    let own = read("head-name").and_then(|name| name.strip_prefix("refs/heads/").map(String::from));
    let ours = async {
        let Some(onto) = read("onto") else { return Ok(Named::default()) };
        let mut named = named(exec, repo, &onto).await?;
        let mut refs = refs_at(exec, repo, &onto).await?;
        refs.retain(|name| name.strip_prefix("refs/heads/") != own.as_deref());
        named.branch = rebased_onto(exec, repo, &refs).await?;
        Ok::<_, GitError>(named)
    };
    let theirs = async {
        Ok(match oid {
            Some(oid) => named(exec, repo, oid).await?,
            None => Named::default(),
        })
    };
    let (ours, mut theirs) = tokio::try_join!(ours, theirs)?;
    theirs.branch = own;
    Ok((ours, theirs))
}

/// The branch and the commit that are checked out.
pub(super) async fn checked_out(exec: &GitExecutor, repo: &Path) -> Result<Named, GitError> {
    let branch = async {
        let run = exec.run(repo, &["symbolic-ref", "-q", "HEAD"]).await?;
        Ok(run.stdout.trim().strip_prefix("refs/heads/").map(String::from))
    };
    let (branch, named) = tokio::try_join!(branch, named(exec, repo, "HEAD"))?;
    Ok(Named { branch, ..named })
}

async fn named(exec: &GitExecutor, repo: &Path, revision: &str) -> Result<Named, GitError> {
    let args = ["log", "-1", "--no-show-signature", "--format=%H%x00%s", revision, "--"];
    let run = exec.run_lossy(repo, &args).await?;
    // Before the first commit there is none, and in a shallow copy it can be missing.
    let Some((oid, subject)) = run.stdout.trim_end().split_once('\0') else { return Ok(Named::default()) };
    Ok(Named { branch: None, oid: Some(oid.into()), subject: Some(subject.into()) })
}

/// The branches and tags at this commit, by their full names.
async fn refs_at(exec: &GitExecutor, repo: &Path, oid: &str) -> Result<Vec<String>, GitError> {
    let points_at = format!("--points-at={oid}");
    let args = ["for-each-ref", &points_at, "--format=%(refname) %(symref)"];
    let kinds = ["refs/heads", "refs/remotes", "refs/tags"];
    let run = exec.run_lossy(repo, &[&args[..], &kinds].concat()).await?;
    // `origin/HEAD` is only another name for one of them.
    let lines = run.stdout.lines().filter_map(|line| line.split_once(' '));
    Ok(lines.filter(|(_, other)| other.is_empty()).map(|(name, _)| name.to_owned()).collect())
}

fn short(name: &str) -> &str {
    ["refs/heads/", "refs/remotes/", "refs/tags/"]
        .iter()
        .find_map(|kind| name.strip_prefix(kind))
        .unwrap_or(name)
}

/// Any branch, the own ones first.
fn some_branch(refs: &[String]) -> Option<String> {
    let of = |kind| refs.iter().find_map(|name| name.strip_prefix(kind));
    of("refs/heads/").or_else(|| of("refs/remotes/")).map(String::from)
}

/// Several branches can be at the merged commit, and the one that was named
/// can have moved on since. Git's own message has the name, if nobody wrote
/// another one.
fn merged_branch(refs: &[String], words: &str) -> Option<String> {
    let title = words.lines().next().unwrap_or_default();
    let is_named = |name: &str| title.contains(&format!("'{name}'"));
    let exact = refs.iter().map(|name| short(name)).find(|name| is_named(name));
    // After a pull it is the name at the server, which can be the own branch too.
    let mut fetched = refs.iter().filter_map(|name| name.strip_prefix("refs/remotes/"));
    let fetched = fetched.find(|name| name.split_once('/').is_some_and(|(_, name)| is_named(name)));
    let moved = || {
        let rest = ["Merge branch '", "Merge remote-tracking branch '"];
        let rest = rest.iter().find_map(|start| title.strip_prefix(start))?;
        Some(rest[..rest.find("' into ").or_else(|| rest.rfind('\''))?].to_owned())
    };
    exact.or(fetched).map(String::from).or_else(|| some_branch(refs)).or_else(moved)
}

/// The reflog has the name that was given to the rebase.
async fn rebased_onto(exec: &GitExecutor, repo: &Path, refs: &[String]) -> Result<Option<String>, GitError> {
    if refs.len() < 2 {
        return Ok(some_branch(refs));
    }
    let run = exec.run_lossy(repo, &["reflog", "show", "-n", "1000", "--format=%gs", "HEAD", "--"]).await?;
    let given =
        run.stdout.lines().find_map(|line| line.split_once("(start): checkout ")).map(|(_, name)| name);
    let exact = refs.iter().map(|name| short(name)).find(|name| Some(*name) == given);
    Ok(exact.map(String::from).or_else(|| some_branch(refs)))
}

/// Commits what is staged with the message of the operation, and applies what
/// is still to come. Only a rebase opens the editor for messages: one of its
/// steps can be to change one.
pub async fn go_on(exec: &GitExecutor, repo: &Path, kind: StoppedKind) -> Result<GitRun, GitError> {
    match kind {
        StoppedKind::Rebase => exec.run(repo, &["rebase", "--continue"]).await,
        // Git takes this one as "no editor", without starting anything.
        _ => exec.clone().with_env("GIT_EDITOR", ":").run(repo, &[command(kind), "--continue"]).await,
    }
}

/// Leaves this commit out and applies what is still to come. Only for reverts and
/// cherry-picks. See [`abort`] for `agreed`.
pub async fn skip(
    exec: &GitExecutor,
    repo: &Path,
    kind: StoppedKind,
    agreed: &[String],
) -> Result<GitRun, GitError> {
    if !matches!(kind, StoppedKind::Revert | StoppedKind::CherryPick) {
        return Err(GitError::InvalidArg(format!("a {} has nothing to skip", command(kind))));
    }
    prepare(exec, repo, kind, agreed).await?;
    exec.clone().with_env("GIT_EDITOR", ":").run(repo, &[command(kind), "--skip"]).await
}

/// Goes back to where the operation began. `agreed` has the files whose changes
/// may go: [`loses`] names them. If there are others by now, nothing is done.
pub async fn abort(
    exec: &GitExecutor,
    repo: &Path,
    kind: StoppedKind,
    agreed: &[String],
) -> Result<GitRun, GitError> {
    prepare(exec, repo, kind, agreed).await?;
    exec.run(repo, &[command(kind), "--abort"]).await
}

/// The files with changes that are not of the operation and that [`abort`] or
/// [`skip`] would throw away. How its conflicts were solved goes in any case and
/// is not in here.
pub async fn loses(exec: &GitExecutor, repo: &Path, kind: StoppedKind) -> Result<Vec<String>, GitError> {
    Ok(own_work(exec, repo, kind).await?.lost)
}

fn command(kind: StoppedKind) -> &'static str {
    match kind {
        StoppedKind::Merge => "merge",
        StoppedKind::Revert => "revert",
        StoppedKind::CherryPick => "cherry-pick",
        StoppedKind::Rebase => "rebase",
    }
}

async fn prepare(
    exec: &GitExecutor,
    repo: &Path,
    kind: StoppedKind,
    agreed: &[String],
) -> Result<(), GitError> {
    let own = own_work(exec, repo, kind).await?;
    let lost: Vec<&str> = own.lost.iter().filter(|path| !agreed.contains(path)).map(|path| &**path).collect();
    if !lost.is_empty() {
        let lost = lost.join("\n");
        return Err(GitError::InvalidArg(format!("Changes in these files would be lost:\n{lost}")));
    }
    unstage_own(exec, repo, &own).await
}

/// For the commands that cannot ask yet: saves what can be saved.
pub(super) async fn save_own(exec: &GitExecutor, repo: &Path, kind: StoppedKind) -> Result<(), GitError> {
    unstage_own(exec, repo, &own_work(exec, repo, kind).await?).await
}

async fn unstage_own(exec: &GitExecutor, repo: &Path, own: &OwnWork) -> Result<(), GitError> {
    if !own.kept.is_empty() {
        run_on_paths(exec, repo, &["reset", "-q"], &own.kept).await?;
    }
    Ok(())
}

/// Changes that somebody made and not the operation.
#[derive(Default)]
struct OwnWork {
    /// They stay when they are not staged.
    kept: Vec<String>,
    lost: Vec<String>,
}

/// A record of `git status` about a tracked file.
struct Tracked<'a> {
    is_staged: bool,
    /// The file differs from the index, and is there.
    is_changed: bool,
    is_in_head: bool,
    /// What the index has, or None when it is deleted there.
    staged: Option<&'a str>,
    path: &'a str,
}

fn is_nothing(oid: &str) -> bool {
    oid.bytes().all(|digit| digit == b'0')
}

async fn own_work(exec: &GitExecutor, repo: &Path, kind: StoppedKind) -> Result<OwnWork, GitError> {
    let Some(found) = find(exec, repo).await? else { return Ok(OwnWork::default()) }; // Git says so
    if found.kind != kind {
        return Err(GitError::InvalidArg(format!(
            "a {} is in progress by now: nothing was changed",
            command(found.kind)
        )));
    }
    let resets_files = kind == StoppedKind::Rebase;
    let status = ["status", "--porcelain=v2", "-z", "--no-renames", "--untracked-files=no"];
    let solved = ["ls-files", "--resolve-undo", "-z"];
    let (status, solved, written) = tokio::try_join!(
        exec.run_ok_lossy(repo, &status),
        exec.run_ok_lossy(repo, &solved),
        written(exec, repo, &found),
    )?;
    let solved: HashSet<&str> =
        solved.stdout.split('\0').filter_map(|record| Some(record.split_once('\t')?.1)).collect();

    let mut own = OwnWork::default();
    for record in status.stdout.split('\0') {
        let Some(file) = tracked(record).filter(|file| !solved.contains(file.path)) else { continue };
        match written.files.get(file.path) {
            // The operation did this and nobody touched it since, or it was changed.
            Some(oid) => {
                let is_as_written = oid.as_deref().is_none_or(|oid| file.staged.is_none_or(|own| own == oid));
                if (file.is_staged && !is_as_written) || (resets_files && file.is_changed) {
                    own.lost.push(file.path.into());
                }
            }
            None if resets_files && file.is_in_head => {
                if file.is_changed || (file.is_staged && file.staged.is_some()) {
                    own.lost.push(file.path.into());
                }
            }
            None if !file.is_staged => {}
            // What Git did to rename a file could look like this. To say too much
            // is better than to leave something behind.
            None if !written.is_exact || !can_be_named(file.path) => own.lost.push(file.path.into()),
            None => own.kept.push(file.path.into()),
        }
    }
    Ok(own)
}

/// A name that is not UTF-8 is not what Git calls the file.
fn can_be_named(path: &str) -> bool {
    !path.contains('\u{fffd}')
}

/// Not for files in conflict, nor for submodules, whose folders stay as they are.
fn tracked(record: &str) -> Option<Tracked<'_>> {
    // 1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>
    let fields: Vec<&str> = record.splitn(9, ' ').collect();
    let ["1", xy, "N...", _, _, _, head, index, path] = fields[..] else { return None };
    let (staged, changed) = xy.split_at_checked(1)?;
    Some(Tracked {
        is_staged: staged != "." || changed == "A", // `git add -N`: only its name is staged
        is_changed: !matches!(changed, "." | "D"),
        is_in_head: !is_nothing(head),
        staged: (!is_nothing(index)).then_some(index),
        path,
    })
}

/// The files that differ from HEAD because of the operation.
struct Written {
    /// With what it has put there, or None when that is not known.
    files: HashMap<String, Option<String>>,
    is_exact: bool,
}

async fn written(exec: &GitExecutor, repo: &Path, found: &Found) -> Result<Written, GitError> {
    // What Git has written into the folder before it stopped, markers and all. If
    // it is of an earlier stop, own files are not in it either.
    let args = ["diff-tree", "-r", "-z", "--raw", "--no-renames", "HEAD", "AUTO_MERGE", "--"];
    let run = exec.run_lossy(repo, &args).await?;
    if run.code == Some(0) {
        let mut parts = run.stdout.split('\0');
        let mut files = HashMap::new();
        while let Some((about, path)) = parts.next().zip(parts.next()) {
            // :<mode> <mode> <oid> <oid> <status>
            files.insert(path.to_owned(), about.split(' ').nth(3).map(String::from));
        }
        return Ok(Written { files, is_exact: true });
    }
    // An older Git, or another way to merge.
    let Some(oid) = &found.oid else { return Ok(Written { files: HashMap::new(), is_exact: false }) };
    let merged = format!("HEAD...{oid}");
    let args = match found.kind {
        StoppedKind::Merge => vec!["diff", "--name-only", "-z", "--no-renames", &merged, "--"],
        _ => vec!["diff-tree", "-r", "-m", "--root", "--no-commit-id", "--name-only", "-z", oid, "--"],
    };
    let run = exec.run_ok_lossy(repo, &args).await?;
    let files = run.stdout.split('\0').filter(|path| !path.is_empty());
    Ok(Written { files: files.map(|path| (path.to_owned(), None)).collect(), is_exact: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_of_the_merged_branch_is_the_one_that_was_given() {
        let named = |refs: &[&str], words: &str| {
            let refs: Vec<_> = refs.iter().map(|name| name.to_string()).collect();
            merged_branch(&refs, words)
        };
        let two = ["refs/heads/a", "refs/heads/it's/b", "refs/remotes/origin/main"];
        assert_eq!(named(&two, "Merge branch 'it's/b' into main\n").as_deref(), Some("it's/b"));
        assert_eq!(named(&two, "Merge remote-tracking branch 'origin/main'").as_deref(), Some("origin/main"));
        let pulled = "Merge branch 'main' of https://github.com/o/r";
        assert_eq!(named(&two, pulled).as_deref(), Some("origin/main"));
        assert_eq!(named(&two, "Something of my own").as_deref(), Some("a"));
        assert_eq!(named(&two[2..], "").as_deref(), Some("origin/main"));
        assert_eq!(named(&["refs/tags/v1"], "Merge tag 'v1'").as_deref(), Some("v1"));
        // It has moved on since.
        assert_eq!(named(&[], "Merge branch 'feat/x' into dev").as_deref(), Some("feat/x"));
        assert_eq!(named(&["refs/tags/v1"], "Merge commit '1a2b3c4'"), None);
    }
}
