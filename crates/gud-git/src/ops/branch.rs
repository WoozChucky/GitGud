//! Branch and remote operations. Writes via the git binary (hooks run);
//! fetch/pull/push return full output — streaming progress events land with
//! the Phase 2 executor work.

use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use crate::executor::{GitError, GitExecutor, GitRun};

#[derive(Debug, Clone, Serialize)]
pub struct BranchInfo {
    pub name: String,
    pub oid: String,
    pub upstream: Option<String>,
    pub ahead: i32,
    pub behind: i32,
    pub is_current: bool,
    pub subject: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RemoteInfo {
    pub name: String,
    pub url: String,
}

/// One ref under `refs/remotes` (Phase 7c sidebar REMOTE section).
#[derive(Debug, Clone, Serialize)]
pub struct RemoteBranchInfo {
    /// Branch name with the remote prefix stripped (`main` from `origin/main`).
    pub name: String,
    pub oid: String,
    /// Remote name (`origin`).
    pub remote: String,
    pub subject: String,
}

// NOTE: for-each-ref does not interpret `%xHH` escapes (git log does); the
// separators must be real control bytes, which git passes through literally.
const BRANCH_FORMAT: &str =
    "--format=%(refname:short)\x1f%(objectname)\x1f%(upstream:short)\x1f%(upstream:track)\x1f%(subject)\x1e";

/// Local branches with upstream tracking info.
pub async fn branches(exec: &GitExecutor, repo: &Path) -> Result<Vec<BranchInfo>, GitError> {
    // Lossy for the subject, which may be in an undeclared encoding.
    let run = exec.run_lossy(repo, &["for-each-ref", BRANCH_FORMAT, "refs/heads"]).await?;
    if run.code != Some(0) {
        return Err(GitError::Failed { code: run.code, stderr: run.stderr });
    }
    let current = super::graph::head_branch(exec, repo).await?.unwrap_or_default();
    let mut out = Vec::new();
    for rec in run.stdout.split('\x1e') {
        let rec = rec.trim();
        if rec.is_empty() {
            continue;
        }
        let f: Vec<&str> = rec.split('\x1f').collect();
        if f.len() != 5 {
            continue;
        }
        let (ahead, behind) = parse_track(f[3]);
        out.push(BranchInfo {
            name: f[0].to_string(),
            oid: f[1].to_string(),
            upstream: if f[2].is_empty() { None } else { Some(f[2].to_string()) },
            ahead,
            behind,
            is_current: f[0] == current,
            subject: f[4].to_string(),
        });
    }
    out.sort_by_key(|r| r.name.to_lowercase());
    Ok(out)
}

/// Parse `[ahead 1, behind 2]` / `[gone]` → (ahead, behind).
fn parse_track(track: &str) -> (i32, i32) {
    let mut ahead = 0;
    let mut behind = 0;
    for part in track.trim_matches(|c| c == '[' || c == ']').split(',') {
        let mut it = part.split_whitespace();
        match (it.next(), it.next()) {
            (Some("ahead"), Some(n)) => ahead = n.parse().unwrap_or(0),
            (Some("behind"), Some(n)) => behind = n.parse().unwrap_or(0),
            _ => {}
        }
    }
    (ahead, behind)
}

pub async fn create_branch(
    exec: &GitExecutor,
    repo: &Path,
    name: &str,
    start_point: Option<&str>,
) -> Result<GitRun, GitError> {
    let mut args: Vec<&str> = vec!["branch", name];
    if let Some(sp) = start_point {
        args.push(sp);
    }
    exec.run_ok(repo, &args).await
}

/// `-d` refuses unmerged branches; `force` uses `-D`.
pub async fn delete_branch(
    exec: &GitExecutor,
    repo: &Path,
    name: &str,
    force: bool,
) -> Result<GitRun, GitError> {
    let flag = if force { "-D" } else { "-d" };
    exec.run_ok(repo, &["branch", flag, name]).await
}

/// `git branch -m {old} {new}` — git allows renaming the checked-out
/// branch too (HEAD follows), so no current-branch special case.
pub async fn rename_branch(
    exec: &GitExecutor,
    repo: &Path,
    old: &str,
    new: &str,
) -> Result<GitRun, GitError> {
    exec.run_ok(repo, &["branch", "-m", old, new]).await
}

/// `git branch --set-upstream-to={upstream} {name}` — the sidebar branch
/// menu's "Set Upstream"; no push involved.
pub async fn set_upstream(
    exec: &GitExecutor,
    repo: &Path,
    name: &str,
    upstream: &str,
) -> Result<GitRun, GitError> {
    let spec = format!("--set-upstream-to={upstream}");
    exec.run_ok(repo, &["branch", &spec, name]).await
}

/// Switch branch (or checkout any ref: `git checkout <target>`).
pub async fn checkout(exec: &GitExecutor, repo: &Path, target: &str) -> Result<GitRun, GitError> {
    exec.run_ok(repo, &["checkout", target]).await
}

/// Configured remotes with their fetch URLs.
pub async fn remotes(exec: &GitExecutor, repo: &Path) -> Result<Vec<RemoteInfo>, GitError> {
    let run = exec.run_ok(repo, &["remote", "-v"]).await?;
    Ok(parse_remotes(&run.stdout))
}

/// `name<TAB>url (fetch)`, then the same for `(push)`. Partial clones add
/// their filter after the parenthesis.
fn parse_remotes(output: &str) -> Vec<RemoteInfo> {
    output
        .lines()
        .filter_map(|line| {
            let (name, rest) = line.split_once('\t')?;
            let (url, _) = rest.rsplit_once(" (fetch)")?;
            Some(RemoteInfo { name: name.to_string(), url: url.to_string() })
        })
        .collect()
}

pub async fn add_remote(exec: &GitExecutor, repo: &Path, name: &str, url: &str) -> Result<GitRun, GitError> {
    // git accepts such a name, and every later command would take it for an option.
    if name.starts_with('-') {
        return Err(GitError::InvalidArg(format!("not a valid remote name: {name}")));
    }
    exec.run_ok(repo, &["remote", "add", "--", name, url]).await
}

pub async fn set_remote_url(
    exec: &GitExecutor,
    repo: &Path,
    name: &str,
    url: &str,
) -> Result<GitRun, GitError> {
    exec.run_ok(repo, &["remote", "set-url", "--", name, url]).await
}

/// Also drops its remote-tracking branches; nothing on the server changes.
pub async fn remove_remote(exec: &GitExecutor, repo: &Path, name: &str) -> Result<GitRun, GitError> {
    exec.run_ok(repo, &["remote", "remove", "--", name]).await
}

const REMOTE_BRANCH_FORMAT: &str = "--format=%(refname:short)\x1f%(objectname)\x1f%(subject)\x1e";

/// Remote-tracking branches (`refs/remotes/**`), Phase 7c sidebar REMOTE
/// section. `%(refname:short)` keeps the remote prefix; split at
/// the first `/`. The symbolic `origin/HEAD` alias is skipped (not a branch).
pub async fn remote_branches(exec: &GitExecutor, repo: &Path) -> Result<Vec<RemoteBranchInfo>, GitError> {
    let run = exec.run_ok(repo, &["for-each-ref", REMOTE_BRANCH_FORMAT, "refs/remotes"]).await?;
    let mut out = Vec::new();
    for rec in run.stdout.split('\x1e') {
        let rec = rec.trim();
        if rec.is_empty() {
            continue;
        }
        let f: Vec<&str> = rec.split('\x1f').collect();
        if f.len() != 3 {
            continue;
        }
        let Some((remote, name)) = f[0].split_once('/') else {
            continue; // unexpected shape without a remote prefix; ignore
        };
        if name == "HEAD" {
            continue; // symbolic alias, not a branch
        }
        out.push(RemoteBranchInfo {
            name: name.to_string(),
            oid: f[1].to_string(),
            remote: remote.to_string(),
            subject: f[2].to_string(),
        });
    }
    out.sort_by_key(|r| (r.remote.to_lowercase(), r.name.to_lowercase()));
    Ok(out)
}

/// `git fetch <remote|origin>` (empty = all remotes: `git fetch --all`).
pub async fn fetch(exec: &GitExecutor, repo: &Path, remote: &str) -> Result<GitRun, GitError> {
    if remote.is_empty() {
        return exec.run_ok(repo, &["fetch", "--all", "--prune"]).await;
    }
    exec.run_ok(repo, &["fetch", remote, "--prune"]).await
}

/// Fetches every remote without anybody waiting for it: nothing may ask for a
/// password, and git is stopped after `limit`. A remote that needs one fails,
/// and an ordinary [`fetch`] can ask.
pub async fn fetch_quietly(exec: &GitExecutor, repo: &Path, limit: Duration) -> Result<(), GitError> {
    let mut exec = exec
        .clone()
        .with_env("GIT_ASKPASS", "")
        .with_env("SSH_ASKPASS", "")
        // Git Credential Manager would open its own sign-in window.
        .with_env("GCM_INTERACTIVE", "never");
    if let Some(ssh) = batch_ssh(&exec, repo).await? {
        exec = exec.with_env("GIT_SSH_COMMAND", ssh);
    }
    let mut lines = Vec::new();
    // FETCH_HEAD belongs to the fetches somebody runs on purpose.
    let args = ["fetch", "--all", "--prune", "--no-write-fetch-head"];
    let code = exec
        .run_streaming(repo, &args, |line| lines.push(line.to_string()), tokio::time::sleep(limit))
        .await?;
    match code {
        Some(Some(0)) => Ok(()),
        Some(code) => Err(GitError::Failed { code, stderr: lines.join("\n") }),
        None => Err(GitError::Failed {
            code: None,
            stderr: format!("no answer within {} seconds", limit.as_secs()),
        }),
    }
}

/// The configured ssh command, told not to ask for anything. `None` leaves
/// ssh alone: other programs do not know the option.
async fn batch_ssh(exec: &GitExecutor, repo: &Path) -> Result<Option<String>, GitError> {
    if std::env::var_os("GIT_SSH").is_some() {
        return Ok(None);
    }
    let command = match std::env::var("GIT_SSH_COMMAND") {
        Ok(command) => command,
        Err(_) => exec.run(repo, &["config", "--get", "core.sshCommand"]).await?.stdout.trim().to_string(),
    };
    Ok(match command.as_str() {
        "" => Some("ssh -oBatchMode=yes".to_string()),
        other if other.to_lowercase().contains("plink") => None,
        other => Some(format!("{other} -oBatchMode=yes")),
    })
}

/// `git pull` on the current branch.
pub async fn pull(exec: &GitExecutor, repo: &Path) -> Result<GitRun, GitError> {
    exec.run_ok(repo, &["pull", "--ff-only"]).await
}

/// `git push <remote> HEAD:refs/heads/<branch>` — push the checked-out
/// commit onto a remote branch of any name (the branch-drag menu's "Push X
/// to origin/Y" pushes HEAD under the dragged branch's name, which the
/// bare-branch [`push`] above cannot express). No `-u`: upstream tracking
/// of HEAD onto a foreign branch name would be wrong.
pub async fn push_head_to(
    exec: &GitExecutor,
    repo: &Path,
    remote: &str,
    branch: &str,
) -> Result<GitRun, GitError> {
    let refspec = format!("HEAD:refs/heads/{branch}");
    exec.run(repo, &["push", remote, &refspec]).await
}

/// How many commits would be on no branch or tag any more, were the local
/// branch `local` and the remote branch `remote` (`origin/x`) deleted.
pub async fn commits_only_on(
    exec: &GitExecutor,
    repo: &Path,
    local: Option<&str>,
    remote: Option<&str>,
) -> Result<usize, GitError> {
    let mut args = vec!["rev-list".to_string(), "--count".into()];
    args.extend(local.map(|name| format!("refs/heads/{name}")));
    args.extend(remote.map(|name| format!("refs/remotes/{name}")));
    if args.len() == 2 {
        return Ok(0);
    }
    args.extend(["--not".into(), "HEAD".into(), "--tags".into()]);
    // Each --exclude counts for the next option only.
    args.extend(local.map(|name| format!("--exclude={name}")));
    args.push("--branches".into());
    args.extend(remote.map(|name| format!("--exclude={name}")));
    args.extend(["--remotes".into(), "--".into()]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let run = exec.run_ok(repo, &args).await?;
    run.stdout.trim().parse().map_err(|_| GitError::InvalidArg("unexpected answer from git rev-list".into()))
}

/// `git push <remote> --delete <branch>`. A branch the remote no longer has
/// counts as deleted: only our record of it is left to remove.
pub async fn delete_remote_branch(
    exec: &GitExecutor,
    repo: &Path,
    remote: &str,
    branch: &str,
) -> Result<GitRun, GitError> {
    let reference = format!("refs/heads/{branch}");
    match exec.run_ok(repo, &["push", remote, "--delete", &reference]).await {
        Err(GitError::Failed { stderr, .. }) if stderr.contains("remote ref does not exist") => {
            exec.run_ok(repo, &["branch", "-D", "-r", &format!("{remote}/{branch}")]).await
        }
        result => result,
    }
}

/// `git push` (empty remote/branch = git defaults; `-u` when no upstream
/// is configured for the current branch).
pub async fn push(
    exec: &GitExecutor,
    repo: &Path,
    remote: &str,
    branch: &str,
    set_upstream: bool,
) -> Result<GitRun, GitError> {
    let mut args: Vec<&str> = vec!["push"];
    if set_upstream {
        args.push("-u");
    }
    if !remote.is_empty() {
        args.push(remote);
    }
    if !branch.is_empty() {
        args.push(branch);
    }
    exec.run_ok(repo, &args).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_remote_urls() {
        let out = "origin\thttps://x/o/r.git (fetch) [blob:none]\norigin\tgit@push:o/r (push)\nmy disk\tC:/a (fetch) b (fetch)\n";
        let found: Vec<_> = parse_remotes(out).into_iter().map(|r| (r.name, r.url)).collect();
        assert_eq!(
            found,
            [
                ("origin".to_string(), "https://x/o/r.git".to_string()),
                ("my disk".into(), "C:/a (fetch) b".into())
            ]
        );
    }

    #[test]
    fn parses_track_strings() {
        assert_eq!(parse_track("[ahead 1, behind 2]"), (1, 2));
        assert_eq!(parse_track("[ahead 3]"), (3, 0));
        assert_eq!(parse_track("[behind 5]"), (0, 5));
        assert_eq!(parse_track("[gone]"), (0, 0));
        assert_eq!(parse_track(""), (0, 0));
    }
}
