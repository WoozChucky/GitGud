//! Merges, reverts, cherry-picks and rebases that stopped and wait for
//! somebody: what they are about, and how they go on or end.
//! How they end is in [`ending`](super::ending).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::executor::{GitError, GitExecutor, GitRun};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoppedKind {
    Merge,
    Revert,
    CherryPick,
    Rebase,
}

impl StoppedKind {
    /// The command of Git.
    pub(super) fn command(self) -> &'static str {
        match self {
            StoppedKind::Merge => "merge",
            StoppedKind::Revert => "revert",
            StoppedKind::CherryPick => "cherry-pick",
            StoppedKind::Rebase => "rebase",
        }
    }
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
pub(super) struct Found {
    pub kind: StoppedKind,
    pub oid: Option<String>,
    /// All commits of a merge: with several branches there are more.
    pub merged: Vec<String>,
    /// What is still to come of several reverts or cherry-picks.
    pub todo: String,
    pub git_dir: PathBuf,
}

impl Found {
    /// Whether it still waits at the same place.
    pub fn is_same(&self, other: &Found) -> bool {
        (self.kind, &self.oid, &self.todo) == (other.kind, &other.oid, &other.todo)
    }

    /// The message that Git has prepared, with its remarks.
    fn words(&self) -> String {
        let words = std::fs::read(self.git_dir.join("MERGE_MSG")).unwrap_or_default();
        String::from_utf8_lossy(&words).into_owned()
    }

    /// What Git keeps about a rebase.
    pub fn of_rebase(&self, name: &str) -> Option<String> {
        let folders = ["rebase-merge", "rebase-apply"].into_iter();
        let mut texts =
            folders.filter_map(|dir| std::fs::read_to_string(self.git_dir.join(dir).join(name)).ok());
        texts.next().map(|text| text.trim().to_owned()).filter(|text| !text.is_empty())
    }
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

pub(super) async fn find(exec: &GitExecutor, repo: &Path) -> Result<Option<Found>, GitError> {
    let git_dir = git_dir(exec, repo).await?;
    let merged = std::fs::read_to_string(git_dir.join("MERGE_HEAD")).unwrap_or_default();
    let merged: Vec<String> = merged.lines().map(|line| line.trim().to_owned()).collect();
    let todo = std::fs::read_to_string(git_dir.join("sequencer/todo")).unwrap_or_default();
    // `git am` uses the same folder for something else.
    let is_mail = git_dir.join("rebase-apply/applying").exists();
    if git_dir.join("rebase-merge").is_dir() || (git_dir.join("rebase-apply").is_dir() && !is_mail) {
        // With `--rebase-merges` it can stop in a merge.
        let oid = match merged.first() {
            None => marked_commit(exec, repo, &git_dir, "REBASE_HEAD").await?,
            merged => merged.cloned(),
        };
        return Ok(Some(Found { kind: StoppedKind::Rebase, oid, merged, todo, git_dir }));
    }
    if let Some(oid) = merged.first().cloned() {
        return Ok(Some(Found { kind: StoppedKind::Merge, oid: Some(oid), merged, todo, git_dir }));
    }
    for (name, kind) in [("CHERRY_PICK_HEAD", StoppedKind::CherryPick), ("REVERT_HEAD", StoppedKind::Revert)]
    {
        if let Some(oid) = marked_commit(exec, repo, &git_dir, name).await? {
            return Ok(Some(Found { kind, oid: Some(oid), merged, todo, git_dir }));
        }
    }
    // One of several was committed by hand, and the others wait.
    let kind = match todo.split_whitespace().next() {
        Some("pick") => StoppedKind::CherryPick,
        Some("revert") => StoppedKind::Revert,
        _ => return Ok(None),
    };
    Ok(Some(Found { kind, oid: None, merged, todo, git_dir }))
}

/// The operation that waits, if any. A rebase counts before the cherry-pick it
/// is made of.
pub async fn stopped(exec: &GitExecutor, repo: &Path) -> Result<Option<Stopped>, GitError> {
    let Some(found) = find(exec, repo).await? else { return Ok(None) };
    let words = found.words();
    let is_empty = async {
        let staged = exec.run(repo, &["diff-index", "--cached", "--quiet", "HEAD"]).await?;
        Ok(staged.code == Some(0))
    };
    let sides = sides(exec, repo, &found, &words);
    let (message, is_empty, (ours, theirs)) =
        tokio::try_join!(without_remarks(exec, repo, &words), is_empty, sides)?;
    let Found { kind, oid, .. } = found;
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
    found: &Found,
    words: &str,
) -> Result<(Named, Named), GitError> {
    let own = found.of_rebase("head-name");
    let own = own.and_then(|name| name.strip_prefix("refs/heads/").map(String::from));
    if !found.merged.is_empty() {
        // A rebase can stop in a merge that it makes again, on the own branch.
        let (mut ours, theirs) = tokio::try_join!(checked_out(exec, repo), async {
            match &found.merged[..] {
                [oid] => merged(exec, repo, oid, words).await,
                // One after the other: which one it is depends on the file.
                _ => Ok(Named::default()),
            }
        })?;
        ours.branch = ours.branch.or(own);
        return Ok((ours, theirs));
    }
    let theirs = async {
        match &found.oid {
            Some(oid) => named(exec, repo, oid).await,
            None => Ok(Named::default()),
        }
    };
    if found.kind != StoppedKind::Rebase {
        return tokio::try_join!(checked_out(exec, repo), theirs);
    }
    let ours = async {
        let Some(onto) = found.of_rebase("onto") else { return Ok(Named::default()) };
        let mut named = named(exec, repo, &onto).await?;
        let mut refs = refs_at(exec, repo, &onto).await?;
        refs.retain(|name| name.strip_prefix("refs/heads/") != own.as_deref());
        named.branch = rebased_onto(exec, repo, &refs, own.as_deref()).await?;
        Ok::<_, GitError>(named)
    };
    let (ours, mut theirs) = tokio::try_join!(ours, theirs)?;
    theirs.branch = own;
    Ok((ours, theirs))
}

/// A commit that is merged, with the name of its branch.
async fn merged(exec: &GitExecutor, repo: &Path, oid: &str, words: &str) -> Result<Named, GitError> {
    let mut named = named(exec, repo, oid).await?;
    named.branch = merged_branch(&refs_at(exec, repo, oid).await?, words);
    Ok(named)
}

/// Whose contents these are, when several branches are merged at once: Git puts
/// the second one on top of the first, so ours need not be the own branch. `None`
/// when there are not several.
pub(super) async fn sides_of_file(
    exec: &GitExecutor,
    repo: &Path,
    path: &str,
    [ours, theirs]: [&str; 2],
) -> Result<Option<(Named, Named)>, GitError> {
    let Some(found) = find(exec, repo).await?.filter(|found| found.merged.len() > 1) else {
        return Ok(None);
    };
    let asked: String = ["HEAD"]
        .into_iter()
        .chain(found.merged.iter().map(|oid| &**oid))
        .map(|of| format!("{of}:{path}\n"))
        .collect();
    let args = ["cat-file", "--batch-check=%(objectname)"];
    let there = exec.run_with_stdin(repo, &args, asked.as_bytes()).await?;
    let there: Vec<&str> = there.stdout.lines().collect();
    let words = found.words();
    let of = async |oid: &str, is_ours: bool| match there.iter().position(|other| *other == oid) {
        Some(0) if is_ours => checked_out(exec, repo).await,
        Some(at) if at > 0 => merged(exec, repo, &found.merged[at - 1], &words).await,
        // Something that Git has merged on the way.
        _ => Ok(Named::default()),
    };
    Ok(Some((of(ours, true).await?, of(theirs, false).await?)))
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
/// another one. Then no other branch is said.
fn merged_branch(refs: &[String], words: &str) -> Option<String> {
    let title = words.lines().next().unwrap_or_default();
    if !title.starts_with("Merge ") || !title.contains('\'') {
        return some_branch(refs);
    }
    let is_named = |name: &str| title.contains(&format!("'{name}'"));
    let exact = refs.iter().map(|name| short(name)).find(|name| is_named(name));
    // After a pull it is the name at the server, which can be the own branch too.
    let mut fetched = refs.iter().filter_map(|name| name.strip_prefix("refs/remotes/"));
    let fetched = fetched.find(|name| name.split_once('/').is_some_and(|(_, name)| is_named(name)));
    let moved = || {
        let rest = ["Merge branch '", "Merge remote-tracking branch '"];
        let rest = rest.iter().find_map(|start| title.strip_prefix(start))?;
        let rest = rest.split("' into ").next()?;
        // From a server that has no name here: 'main' of https://...
        let (name, server) = rest.split_once("' of ").unwrap_or((rest.trim_end_matches('\''), ""));
        Some(if server.is_empty() { name.to_owned() } else { format!("{name} of {server}") })
    };
    exact.or(fetched).map(String::from).or_else(moved)
}

/// The reflog has the name that was given to the rebase, unless it was a pull.
async fn rebased_onto(
    exec: &GitExecutor,
    repo: &Path,
    refs: &[String],
    own: Option<&str>,
) -> Result<Option<String>, GitError> {
    let run = exec.run_lossy(repo, &["reflog", "show", "-n", "1000", "--format=%gs", "HEAD", "--"]).await?;
    let given = run.stdout.lines().find_map(|line| line.split_once("(start): checkout "));
    if let Some((_, given)) = given {
        if let Some(name) = refs.iter().map(|name| short(name)).find(|name| *name == given) {
            return Ok(Some(name.to_owned()));
        }
        // It has moved on since.
        let kinds = ["refs/heads/", "refs/remotes/"].map(|kind| format!("{kind}{given}"));
        let args = ["for-each-ref", "--format=%(refname)", &kinds[0], &kinds[1]];
        if exec.run_lossy(repo, &args).await?.stdout.lines().any(|name| kinds.iter().any(|kind| kind == name))
        {
            return Ok(Some(given.to_owned()));
        }
    }
    if let Some(own) = own {
        let args = ["for-each-ref", "--format=%(upstream)", &format!("refs/heads/{own}")];
        let upstream = exec.run_lossy(repo, &args).await?.stdout;
        if let Some(name) = refs.iter().find(|name| *name == upstream.trim()) {
            return Ok(Some(short(name).to_owned()));
        }
    }
    Ok(some_branch(refs))
}

/// Whether nothing else waits by now. When nothing does, Git says so itself.
pub(super) fn is_still(found: Option<&Found>, kind: StoppedKind) -> Result<(), GitError> {
    match found.filter(|found| found.kind != kind) {
        Some(found) => {
            let command = found.kind.command();
            Err(GitError::InvalidArg(format!("a {command} is in progress by now: nothing was changed")))
        }
        None => Ok(()),
    }
}

/// Commits what is staged with the message of the operation, and applies what
/// is still to come. Only a rebase opens the editor for messages: one of its
/// steps can be to change one.
pub async fn go_on(exec: &GitExecutor, repo: &Path, kind: StoppedKind) -> Result<GitRun, GitError> {
    // In a rebase that merges, `merge --continue` would work too, and do half.
    is_still(find(exec, repo).await?.as_ref(), kind)?;
    match kind {
        StoppedKind::Rebase => exec.run(repo, &["rebase", "--continue"]).await,
        // Git takes this one as "no editor", without starting anything.
        _ => exec.clone().with_env("GIT_EDITOR", ":").run(repo, &[kind.command(), "--continue"]).await,
    }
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
        assert_eq!(named(&["refs/heads/a"], "Merge branch 'feat/x'").as_deref(), Some("feat/x"));
        assert_eq!(named(&two[..2], pulled).as_deref(), Some("main of https://github.com/o/r"));
        assert_eq!(named(&["refs/tags/v1"], "Merge commit '1a2b3c4'"), None);
        let several = "Merge branches 'a' and 'gone' into main";
        assert_eq!(named(&two, several).as_deref(), Some("a"));
        assert_eq!(named(&two[2..], several), None);
    }
}
