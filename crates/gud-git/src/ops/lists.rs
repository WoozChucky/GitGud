//! The lists beside the graph. What Git can say about several of them at once is
//! one question.

use std::path::Path;

use serde::Serialize;

use super::branch::{remotes, unattended, RemoteBranchInfo, RemoteInfo};
use super::stash::{stash_entries, stash_list, StashEntry};
use super::tag::TagInfo;
use super::worktree::{worktree_list, WorktreeInfo};
use crate::executor::{GitError, GitExecutor};

/// All but the submodules, for which Git takes far longer.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RepoLists {
    pub remotes: Vec<RemoteInfo>,
    pub remote_branches: Vec<RemoteBranchInfo>,
    pub tags: Vec<TagInfo>,
    pub stashes: Vec<StashEntry>,
    pub worktrees: Vec<WorktreeInfo>,
    /// Nothing is missing because it could not be read.
    pub complete: bool,
}

/// What cannot be read counts as not there.
pub async fn lists(exec: &GitExecutor, repo: &Path) -> RepoLists {
    let (of_refs, remotes, worktrees) =
        tokio::join!(of_refs(exec, repo), remotes(exec, repo), worktree_list(exec, repo));
    let (branches, tags, stashes) = of_refs;
    RepoLists {
        complete: branches.is_ok() && tags.is_ok() && stashes.is_ok() && remotes.is_ok() && worktrees.is_ok(),
        remotes: remotes.unwrap_or_default(),
        remote_branches: branches.map(|refs| refs.remote_branches).unwrap_or_default(),
        tags: tags.map(|refs| refs.tags).unwrap_or_default(),
        stashes: stashes.unwrap_or_default(),
        worktrees: worktrees.unwrap_or_default(),
    }
}

type OfRefs = (Result<Refs, GitError>, Result<Refs, GitError>, Result<Vec<StashEntry>, GitError>);

/// Remote branches, tags and stashes.
async fn of_refs(exec: &GitExecutor, repo: &Path) -> OfRefs {
    let kinds = ["refs/remotes", "refs/tags", "refs/stash"];
    if let Ok(mut refs) = read_refs(&exec.plain(), repo, &kinds).await {
        // `git stash list` asks nothing more either when this ref is not there.
        let stashes = if refs.has_stash { stash_entries(exec, repo).await } else { Ok(Vec::new()) };
        let tags = Refs { tags: std::mem::take(&mut refs.tags), ..Refs::default() };
        return (Ok(refs), Ok(tags), stashes);
    }
    // A single broken ref fails them all, so each by itself. In a partial clone
    // Git may also have to fetch something first, with all that it needs.
    let exec = &unattended(exec, repo).await.unwrap_or_else(|_| exec.without_prompts());
    tokio::join!(
        read_refs(exec, repo, &kinds[..1]),
        read_refs(exec, repo, &kinds[1..2]),
        stash_list(exec, repo)
    )
}

/// Real control bytes: `for-each-ref` does not interpret `\x` escapes.
const FORMAT: &str = "--format=%(refname)\x1f%(refname:short)\x1f%(objecttype)\x1f%(objectname)\x1f\
    %(*objectname)\x1f%(creatordate:iso8601)\x1f%(subject)\x1e";

#[derive(Default)]
pub(super) struct Refs {
    pub remote_branches: Vec<RemoteBranchInfo>,
    pub tags: Vec<TagInfo>,
    pub has_stash: bool,
}

pub(super) async fn read_refs(exec: &GitExecutor, repo: &Path, kinds: &[&str]) -> Result<Refs, GitError> {
    let args = [&["for-each-ref", FORMAT], kinds].concat();
    // Lossy for the subject, which may be in an undeclared encoding.
    exec.run_ok_lossy(repo, &args).await.map(|run| parse(&run.stdout))
}

fn parse(printed: &str) -> Refs {
    let mut refs = Refs::default();
    for record in printed.split('\x1e') {
        let fields: Vec<&str> = record.trim_start().splitn(7, '\x1f').collect();
        let [full, short, kind, oid, target, date, subject] = fields[..] else { continue };
        if full == "refs/stash" {
            refs.has_stash = true;
        } else if full.starts_with("refs/tags/") {
            refs.tags.push(TagInfo {
                name: short.to_string(),
                annotated: kind == "tag",
                oid: if target.is_empty() { oid } else { target }.to_string(),
                subject: subject.to_string(),
                date: date.to_string(),
            });
        } else if let Some((remote, name)) = short.split_once('/').filter(|(_, name)| *name != "HEAD") {
            // `origin/HEAD` only names another one.
            let (name, remote) = (name.to_string(), remote.to_string());
            refs.remote_branches.push(RemoteBranchInfo {
                name,
                oid: oid.to_string(),
                remote,
                subject: subject.to_string(),
            });
        }
    }
    refs.remote_branches.sort_by_key(|r| (r.remote.to_lowercase(), r.name.to_lowercase()));
    refs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_of_ref_goes_to_its_list() {
        let printed = [
            "refs/remotes/origin/HEAD\x1forigin\x1fcommit\x1fa1\x1f\x1fd\x1fs",
            "refs/remotes/origin/next\x1forigin/next\x1fcommit\x1fa2\x1f\x1fd\x1fOne \x1f more",
            "refs/remotes/origin/feat/x\x1forigin/feat/x\x1fcommit\x1fa3\x1f\x1fd\x1f",
            "refs/stash\x1fstash\x1fcommit\x1fa4\x1f\x1fd\x1fWIP",
            "refs/tags/v1\x1fv1\x1fcommit\x1fa5\x1f\x1f2026-01-02 10:00:00 +0000\x1fa commit",
            "refs/tags/v2\x1ftags/v2\x1ftag\x1fa6\x1fa7\x1f\x1fa message",
            "too\x1fshort",
        ];
        let refs = parse(&printed.map(|record| record.to_owned() + "\x1e\n").concat());
        let remote = |r: &RemoteBranchInfo| [&r.remote, &r.name, &r.oid, &r.subject].map(String::clone);
        let remotes: Vec<_> = refs.remote_branches.iter().map(remote).collect();
        assert_eq!(remotes, [["origin", "feat/x", "a3", ""], ["origin", "next", "a2", "One \x1f more"]]);
        let tag = |t: &TagInfo| (t.annotated, [&t.name, &t.oid, &t.subject, &t.date].map(String::clone));
        let tags: Vec<_> = refs.tags.iter().map(tag).collect();
        let wanted = [
            (false, ["v1", "a5", "a commit", "2026-01-02 10:00:00 +0000"]),
            (true, ["tags/v2", "a7", "a message", ""]),
        ];
        assert_eq!(tags, wanted.map(|(annotated, fields)| (annotated, fields.map(String::from))));
        assert!(refs.has_stash && !parse("").has_stash);
    }
}
