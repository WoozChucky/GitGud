//! Pull requests, their reviews and comments, and issues of the host.

use std::path::Path;
use std::sync::Arc;

use gud_git::ops;
use gud_integrations::{
    IntegrationsError, IssueState, MergeMethod, NewPullRequest, PrState, PullRequest, RepoRef,
    ResolvedHosting,
};
use serde::Serialize;

use crate::account::{NEW_COMMITS, UNKNOWN_COMMITS};
use crate::hosting::{provider_key, provider_name, Host};
use crate::{Core, ProfileId};

/// `open` | `merged` | `closed` → [`PrState`]; shared by `repo_pulls`
/// and the Focus fan-out. Unknown values fall back to open
/// (the same default the Pulls tab has always used).
fn pr_state_filter(s: &str) -> PrState {
    match s {
        "merged" => PrState::Merged,
        "closed" => PrState::Closed,
        _ => PrState::Open,
    }
}

/// What is asked and done at a [`Host`]: always there, whatever `origin`, the
/// profile or the account is by then, or not at all.
impl Core {
    pub async fn repo_pulls(
        &self,
        host: Host,
        // `open` | `merged` | `closed`
        state_filter: String,
        limit: Option<u32>,
    ) -> Result<Vec<gud_integrations::PullRequest>, String> {
        let state = pr_state_filter(&state_filter);
        let adapter = self.at(&host)?;
        adapter.list_prs(host.repo(), state, limit.unwrap_or(50) as usize).await.map_err(|e| e.to_string())
    }

    /// How it is now, also when no list has it.
    pub async fn repo_pr(&self, host: Host, number: u64) -> Result<PullRequest, String> {
        self.at(&host)?.get_pr(host.repo(), number).await.map_err(|e| e.to_string())
    }

    pub async fn repo_pr_merge(
        &self,
        host: Host,
        number: u64,
        // `merge` | `squash` | `rebase`
        method: String,
        // The newest commit the user has seen, as `head_commit` told.
        head: Option<String>,
    ) -> Result<(), String> {
        let method = match method.as_str() {
            "squash" => MergeMethod::Squash,
            "rebase" => MergeMethod::Rebase,
            _ => MergeMethod::Merge,
        };
        let adapter = self.at(&host)?;
        // Without it the host would merge whatever is there, seen or not.
        let head = head.filter(|head| !head.is_empty()).ok_or(UNKNOWN_COMMITS)?;
        self.to_the_end(async move {
            let merged = adapter.merge_pr(host.repo(), number, method, Some(&head)).await;
            merged.map_err(|error| match error {
                IntegrationsError::NewCommits => NEW_COMMITS.into(),
                error => error.to_string(),
            })
        })
        .await
    }

    pub async fn repo_pr_comments(
        &self,
        host: Host,
        number: u64,
    ) -> Result<gud_integrations::Discussion, String> {
        self.at(&host)?.list_comments(host.repo(), number).await.map_err(|e| e.to_string())
    }

    pub async fn repo_pr_comment(
        &self,
        host: Host,
        number: u64,
        body: String,
    ) -> Result<gud_integrations::Comment, String> {
        if body.trim().is_empty() {
            return Err("comment is empty".into());
        }
        let adapter = self.at(&host)?;
        self.to_the_end(async move {
            adapter.add_comment(host.repo(), number, &body).await.map_err(|e| e.to_string())
        })
        .await
    }

    pub async fn repo_pr_reviews(
        &self,
        host: Host,
        number: u64,
    ) -> Result<Vec<gud_integrations::Review>, String> {
        self.at(&host)?.list_reviews(host.repo(), number).await.map_err(|e| e.to_string())
    }

    pub async fn repo_pr_review(
        &self,
        host: Host,
        number: u64,
        // `approve` | `request_changes` | `comment`
        review_state: String,
        body: String,
        // As for a merge. The review is about that one.
        head: Option<String>,
    ) -> Result<gud_integrations::Review, String> {
        let st = match review_state.as_str() {
            "approve" => gud_integrations::ReviewState::Approved,
            "request_changes" => gud_integrations::ReviewState::ChangesRequested,
            _ => gud_integrations::ReviewState::Commented,
        };
        // GitHub rejects a changes-request with no body (422); catch it here
        // with the same shape as the empty-comment guard above.
        if st == gud_integrations::ReviewState::ChangesRequested && body.trim().is_empty() {
            return Err("a request for changes needs a body".into());
        }
        let adapter = self.at(&host)?;
        self.to_the_end(async move {
            let head = head.as_deref();
            adapter.submit_review(host.repo(), number, st, &body, head).await.map_err(|e| e.to_string())
        })
        .await
    }

    /// Stack membership for a PR: parent + children derived from
    /// branch topology. Read-only, no guards.
    pub async fn repo_pr_stack(&self, host: Host, number: u64) -> Result<gud_integrations::PrStack, String> {
        self.at(&host)?.pr_stack(host.repo(), number).await.map_err(|e| e.to_string())
    }

    pub async fn repo_issues(
        &self,
        host: Host,
        // `open` | `closed`
        state_filter: String,
        limit: Option<u32>,
    ) -> Result<Vec<gud_integrations::Issue>, String> {
        let st = if state_filter == "closed" { IssueState::Closed } else { IssueState::Open };
        let adapter = self.at(&host)?;
        adapter.list_issues(host.repo(), st, limit.unwrap_or(50) as usize).await.map_err(|e| e.to_string())
    }

    pub async fn repo_issue_comments(
        &self,
        host: Host,
        number: u64,
    ) -> Result<gud_integrations::Discussion, String> {
        self.at(&host)?.list_issue_comments(host.repo(), number).await.map_err(|e| e.to_string())
    }

    pub async fn repo_issue_comment(
        &self,
        host: Host,
        number: u64,
        body: String,
    ) -> Result<gud_integrations::Comment, String> {
        let adapter = self.at(&host)?;
        self.to_the_end(async move {
            adapter.add_issue_comment(host.repo(), number, &body).await.map_err(|e| e.to_string())
        })
        .await
    }
}

// ---- the "Create pull request" dialog ----

/// More commits than this are not worth reading for a description.
const MAX_COMMITS: usize = 100;

/// A repository the pull request can go into.
#[derive(Serialize)]
pub struct PullTarget {
    pub repo: RepoRef,
    pub default_branch: Option<String>,
    pub branches: Vec<String>,
    /// The local remote for it, whose branches changes can be compared with.
    pub remote: Option<String>,
}

#[derive(Serialize)]
pub struct PullTargets {
    /// The repository the branch is in, for [`Core::create_pull`].
    pub host: Host,
    pub provider: &'static str,
    /// The repository the branch is in, then the one it is a fork of.
    pub targets: Vec<PullTarget>,
}

fn same_repo(a: &RepoRef, b: &RepoRef) -> bool {
    a.full_name().eq_ignore_ascii_case(&b.full_name())
}

#[derive(Serialize)]
pub struct PullCommits {
    /// Merges included, which `commits` leaves out.
    pub total: usize,
    /// Newest first.
    pub commits: Vec<gud_git::ops::log::CommitText>,
}

impl Core {
    /// Where a branch of `remote` can go. None when the host is not known or not
    /// connected, so its website has to do.
    pub async fn pull_targets(
        &self,
        profile: ProfileId,
        path: String,
        remote: String,
    ) -> Result<Option<PullTargets>, String> {
        let account = self.account(&profile)?;
        let mut remotes =
            gud_git::remotes(self.executor(), Path::new(&path)).await.map_err(|e| e.to_string())?;
        // As the panels show what its host has.
        remotes.sort_by_key(|remote| remote.name != "origin");
        let remotes: Vec<(String, ResolvedHosting)> = remotes
            .into_iter()
            .filter_map(|remote| Some((remote.name, account.resolve(&remote.url)?)))
            .collect();
        let Some((_, source)) = remotes.iter().find(|(name, _)| *name == remote) else { return Ok(None) };
        let Some(host) = Host::of(&account, source)? else { return Ok(None) };
        let adapter = self.at(&host)?;
        let (info, branches) =
            tokio::join!(adapter.repo_info(&source.repo), adapter.list_branches(&source.repo));
        let info = info.map_err(|e| e.to_string())?;
        let mut found =
            vec![(source.repo.clone(), info.default_branch, branches.map_err(|e| e.to_string())?)];
        if let Some(parent) = info.parent {
            // One the account cannot see is no place to send anything.
            if let (Ok(info), Ok(branches)) =
                tokio::join!(adapter.repo_info(&parent), adapter.list_branches(&parent))
            {
                found.push((parent, info.default_branch, branches));
            }
        }
        let targets = found
            .into_iter()
            .map(|(repo, default_branch, branches)| {
                let remote = remotes
                    .iter()
                    .find(|(_, other)| {
                        other.provider == source.provider
                            && other.api_base == source.api_base
                            && same_repo(&other.repo, &repo)
                    })
                    .map(|(name, _)| name.clone());
                PullTarget { repo, default_branch, branches, remote }
            })
            .collect();
        let provider = provider_key(source.provider);
        Ok(Some(PullTargets { host, provider, targets }))
    }

    /// Commits a pull request from `head` into `base` would have.
    pub async fn pull_commits(
        &self,
        path: String,
        base: String,
        head: String,
    ) -> Result<PullCommits, String> {
        use gud_git::ops::log::{commits_between, count_between};
        let repo = Path::new(&path);
        let (total, commits) = tokio::join!(
            count_between(self.executor(), repo, &base, &head),
            commits_between(self.executor(), repo, &base, &head, MAX_COMMITS),
        );
        Ok(PullCommits {
            total: total.map_err(|e| e.to_string())?,
            commits: commits.map_err(|e| e.to_string())?,
        })
    }

    /// Creates a pull request into `repo` from a branch of `host`, which is that
    /// of [`PullTargets`].
    #[allow(clippy::too_many_arguments)] // the fields of the dialog
    pub async fn create_pull(
        &self,
        host: Host,
        repo: RepoRef,
        head: String,
        base: String,
        title: String,
        body: String,
        draft: bool,
    ) -> Result<PullRequest, String> {
        let adapter = self.at(&host)?;
        self.to_the_end(async move {
            // Exactly as in the remote's address, so that a plain pull request is not
            // taken for one between forks.
            let head_repo = host.repo().clone();
            let repo = if same_repo(&repo, &head_repo) { head_repo.clone() } else { repo };
            let pull = NewPullRequest { head_repo, head, base, title, body, draft };
            adapter.create_pr(&repo, &pull).await.map_err(|e| e.to_string())
        })
        .await
    }

    /// Writes title and description from the commits and changes between two
    /// revisions. `into` is the target branch as the user knows it.
    #[allow(clippy::too_many_arguments)] // what the dialog knows
    pub async fn ai_generate_pull_request(
        &self,
        profile: ProfileId,
        path: String,
        base: String,
        head: String,
        branch: String,
        into: String,
        draft: String,
    ) -> Result<String, String> {
        let repo = Path::new(&path);
        let ai = self.account(&profile)?.commit_ai()?;
        let (commits, diff) = tokio::join!(
            gud_git::ops::log::commits_between(self.executor(), repo, &base, &head, MAX_COMMITS),
            gud_git::diff_text(self.executor(), repo, gud_git::DiffTarget::Range(&base, &head), None),
        );
        let commits: Vec<String> = commits
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|commit| format!("{}\n\n{}", commit.subject, commit.body))
            .collect();
        let diff = diff.map_err(|e| e.to_string())?;
        if diff.trim().is_empty() {
            return Err("there are no changes to describe".into());
        }
        let context = gud_ai::PullRequestContext {
            branch: &branch,
            base: &into,
            commits: &commits,
            diff: &diff,
            draft: &draft,
        };
        let messages = gud_ai::pull_request_prompt(&context, &ai.user_instructions);
        gud_ai::complete(&ai.base_url, ai.api_key.as_deref(), &ai.model, &messages)
            .await
            .and_then(|reply| gud_ai::clean_pull_request(&reply))
            .map_err(|e| e.to_string())
    }
}

// ---- Focus View (part 6g) ----
//
// One feed of pull requests across every open repo tab. GitGud has no
// account of its own to scope it by, so the open tabs are the scope.
// Per-repo failures become notes, never fatal.

/// Per-repo page size for the Focus scan (the Pulls tab uses 50;
/// Focus is a scan, not a deep list).
const FOCUS_PER_REPO: u32 = 25;

/// Cap on the merged feed (newest first).
const FOCUS_MAX_TOTAL: usize = 200;

/// One PR in the cross-repo feed, tagged with the repo tab it came from.
#[derive(Serialize)]
pub struct FocusPr {
    pub repo_path: String,
    /// With folders above it where another one has the same name.
    pub repo_name: String,
    /// Where it is from: `origin` can be another repository by the time
    /// somebody opens it.
    pub host: Host,
    pub pr: gud_integrations::PullRequest,
}

/// Why nothing came from a repository, beginning with its name.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct FocusNote {
    pub repo_path: String,
    pub text: String,
}

/// Merged Focus feed: items newest-first + per-repo skip notes.
#[derive(Serialize)]
pub struct FocusFeed {
    pub items: Vec<FocusPr>,
    pub notes: Vec<FocusNote>,
}

/// One repo's slice of the feed, or the note explaining why it was
/// skipped (bad origin, not connected, API failure).
struct FocusPart {
    repo_path: String,
    repo_name: String,
    host: Host,
    prs: Vec<gud_integrations::PullRequest>,
}

/// Display name for each repo path: its last component, as the frontend's
/// repoName(), with as many folders above it as tell it from the others
/// (fallback: the full path).
fn focus_repo_names(paths: &[String]) -> Vec<String> {
    fn end(path: &str, count: usize) -> Option<String> {
        let parts: Vec<_> = path.split(['/', '\\']).filter(|part| !part.is_empty()).collect();
        let from = parts.len().checked_sub(count)?;
        Some(parts.get(from..)?.join("/"))
    }
    let name = |path: &String| {
        let mut ends = (1..).map_while(|count| Some((count, end(path, count)?)));
        let is_only = |(count, name): &(usize, String)| {
            paths.iter().all(|other| other == path || end(other, *count).as_ref() != Some(name))
        };
        ends.find(is_only).map_or_else(|| path.clone(), |(_, name)| name)
    };
    paths.iter().map(name).collect()
}

/// Pure merge of the per-repo fan-out results: items sorted
/// by updated_at descending (RFC3339 — both providers emit UTC `Z`, so
/// lexicographic ≈ chronological), tie-break repo_path asc then number
/// desc (deterministic); truncated to FOCUS_MAX_TOTAL; notes sorted
/// (JoinSet completion order is nondeterministic).
fn merge_focus(parts: Vec<Result<FocusPart, FocusNote>>) -> FocusFeed {
    let mut items: Vec<FocusPr> = Vec::new();
    let mut notes: Vec<FocusNote> = Vec::new();
    for part in parts {
        match part {
            Ok(p) => {
                let FocusPart { repo_path, repo_name, host, prs } = p;
                items.extend(prs.into_iter().map(|pr| FocusPr {
                    repo_path: repo_path.clone(),
                    repo_name: repo_name.clone(),
                    host: host.clone(),
                    pr,
                }));
            }
            Err(note) => notes.push(note),
        }
    }
    items.sort_by(|a, b| {
        b.pr.updated_at
            .cmp(&a.pr.updated_at)
            .then_with(|| a.repo_path.cmp(&b.repo_path))
            .then_with(|| b.pr.number.cmp(&a.pr.number))
    });
    items.truncate(FOCUS_MAX_TOTAL);
    notes.sort_by(|a, b| (&a.text, &a.repo_path).cmp(&(&b.text, &b.repo_path)));
    FocusFeed { items, notes }
}

impl Core {
    /// Focus feed across the given repo paths. Parallel fan-out
    /// via JoinSet — `#[async_trait]` makes the adapter futures Send, and
    /// the tasks own everything they touch (State borrows can't be
    /// spawned). Per-repo failures become notes. Read-only.
    pub async fn focus_prs(
        &self,
        profile: ProfileId,
        paths: Vec<String>,
        // `open` | `merged` | `closed`
        state_filter: String,
        limit: Option<u32>,
    ) -> Result<FocusFeed, String> {
        let st = pr_state_filter(&state_filter);
        let per_repo = limit.unwrap_or(FOCUS_PER_REPO);
        let account = Arc::new(self.account(&profile)?);
        let mut set = tokio::task::JoinSet::new();
        for (name, path) in focus_repo_names(&paths).into_iter().zip(paths) {
            let (core, account) = (self.clone(), account.clone());
            set.spawn(async move {
                let note =
                    |why: String| FocusNote { repo_path: path.clone(), text: format!("{name}: {why}") };
                let remotes = ops::branch::remotes(core.executor(), std::path::Path::new(&path))
                    .await
                    .map_err(|e| note(e.to_string()))?;
                let origin =
                    remotes.iter().find(|r| r.name == "origin").map(|r| r.url.as_str()).unwrap_or("");
                let resolved = account.resolve(origin).ok_or_else(|| {
                    note("origin is not on a supported host or a configured self-hosted server".into())
                })?;
                let host = Host::of(&account, &resolved).map_err(note)?.ok_or_else(|| {
                    note(format!(
                        "{} is not connected — Settings → Integrations",
                        provider_name(resolved.provider)
                    ))
                })?;
                let adapter = core.at(&host).map_err(note)?;
                let prs = adapter
                    .list_prs(host.repo(), st, per_repo as usize)
                    .await
                    .map_err(|e| note(e.to_string()))?;
                Ok(FocusPart { repo_path: path, repo_name: name, host, prs })
            });
        }
        let mut parts = Vec::new();
        while let Some(joined) = set.join_next().await {
            match joined {
                Ok(part) => parts.push(part),
                Err(e) => {
                    let text = format!("focus task failed: {e}");
                    parts.push(Err(FocusNote { repo_path: String::new(), text }));
                }
            }
        }
        Ok(merge_focus(parts))
    }
}

// Focus View pure helpers. The fan-out itself needs git
// + credentials, so it is covered by the CDP smoke, not hermetically.
#[cfg(test)]
mod focus_tests {
    use super::*;

    fn note(path: &str, text: &str) -> FocusNote {
        FocusNote { repo_path: path.into(), text: text.into() }
    }

    fn part(path: &str, prs: Vec<(u64, &str)>) -> Result<FocusPart, FocusNote> {
        Ok(FocusPart {
            repo_path: path.into(),
            repo_name: path.into(),
            host: serde_json::from_value(serde_json::json!({
                "profile": "default", "provider": "github", "server": null,
                "repo": { "owner": "o", "name": "r" }, "login": "",
            }))
            .unwrap(),
            prs: prs
                .into_iter()
                .map(|(number, updated)| gud_integrations::PullRequest {
                    number,
                    title: format!("PR #{number}"),
                    state: PrState::Open,
                    author: gud_integrations::UserRef { login: "u".into(), avatar_url: None },
                    source_branch: "a".into(),
                    target_branch: "b".into(),
                    draft: false,
                    created_at: String::new(),
                    updated_at: updated.into(),
                    url: String::new(),
                    labels: vec![],
                    body: String::new(),
                    head_commit: None,
                })
                .collect(),
        })
    }

    #[test]
    fn focus_repo_name_variants() {
        let names =
            |paths: &[&str]| focus_repo_names(&paths.iter().map(|path| path.to_string()).collect::<Vec<_>>());
        assert_eq!(names(&["C:\\dev\\gitshot"]), ["gitshot"]);
        assert_eq!(names(&["C:\\dev\\gitshot\\"]), ["gitshot"]);
        assert_eq!(names(&["/home/u/repos/api"]), ["api"]);
        // Fallback: no file name (empty path) → the input itself.
        assert_eq!(names(&[""]), [""]);
        // As much as tells them apart.
        let same = ["C:/work/shop", "C:/home/shop", "D:/home/shop", "C:/shops", "C:/home/tools"];
        assert_eq!(names(&same), ["work/shop", "C:/home/shop", "D:/home/shop", "shops", "tools"]);
        assert_eq!(names(&["C:/shop", "C:/x/C:/shop"]), ["C:/shop", "x/C:/shop"]);
    }

    #[test]
    fn merge_focus_sorts_ties_and_collects_notes() {
        let parts = vec![
            part("/r/b", vec![(2, "2026-01-02T00:00:00Z"), (1, "2026-01-01T00:00:00Z")]),
            Err(note("/r/b", "b: nope")),
            part("/r/a", vec![(3, "2026-01-03T00:00:00Z"), (4, "2026-01-03T00:00:00Z")]),
            Err(note("/r/a", "a: also nope")),
        ];
        let feed = merge_focus(parts);
        // Newest first; the equal-timestamp pair tie-breaks repo_path
        // asc then number desc (#4 before #3); oldest last.
        let order: Vec<u64> = feed.items.iter().map(|i| i.pr.number).collect();
        assert_eq!(order, vec![4, 3, 2, 1]);
        // Notes sorted (JoinSet order is nondeterministic).
        assert_eq!(feed.notes, [note("/r/a", "a: also nope"), note("/r/b", "b: nope")]);
    }

    #[test]
    fn merge_focus_truncates_to_cap() {
        let total = FOCUS_MAX_TOTAL as u64 + 5;
        let prs: Vec<(u64, &str)> = (0..total).map(|i| (i, "2026-01-01T00:00:00Z")).collect();
        let feed = merge_focus(vec![part("/r/x", prs)]);
        assert_eq!(feed.items.len(), FOCUS_MAX_TOTAL);
        // Equal timestamps + one repo → number desc; the cap keeps the
        // highest numbers (total-1 down to total-FOCUS_MAX_TOTAL).
        assert_eq!(feed.items[0].pr.number, total - 1);
        assert_eq!(feed.items[FOCUS_MAX_TOTAL - 1].pr.number, total - FOCUS_MAX_TOTAL as u64);
    }
}
