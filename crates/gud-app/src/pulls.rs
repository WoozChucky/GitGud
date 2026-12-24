//! Pull requests, their reviews and comments, and issues of the host.

use std::path::Path;

use gud_git::ops;
use gud_integrations::{
    HostingAdapter, IssueState, MergeMethod, NewPullRequest, PrState, PullRequest, RepoRef, ResolvedHosting,
};
use serde::Serialize;

use crate::ai::resolve_ai;
use crate::hosting::{build_hosting_adapter, provider_key, provider_name};
use crate::Core;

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

impl Core {
    pub async fn repo_pulls(
        &self,
        path: String,
        // `open` | `merged` | `closed`
        state_filter: String,
        limit: Option<u32>,
    ) -> Result<Vec<gud_integrations::PullRequest>, String> {
        let (adapter, repo) = self.hosting_adapter_for(&path).await?;
        adapter
            .list_prs(&repo, pr_state_filter(&state_filter), limit.unwrap_or(50) as usize)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn repo_pr_merge(
        &self,
        path: String,
        number: u64,
        // `merge` | `squash` | `rebase`
        method: String,
    ) -> Result<(), String> {
        let core = self.clone();
        self.to_the_end(async move {
            let (adapter, repo) = core.hosting_adapter_for(&path).await?;
            let m = match method.as_str() {
                "squash" => MergeMethod::Squash,
                "rebase" => MergeMethod::Rebase,
                _ => MergeMethod::Merge,
            };
            adapter.merge_pr(&repo, number, m).await.map_err(|e| e.to_string())
        })
        .await
    }

    pub async fn repo_pr_comments(
        &self,
        path: String,
        number: u64,
    ) -> Result<Vec<gud_integrations::Comment>, String> {
        let (adapter, repo) = self.hosting_adapter_for(&path).await?;
        adapter.list_comments(&repo, number).await.map_err(|e| e.to_string())
    }

    pub async fn repo_pr_comment(
        &self,
        path: String,
        number: u64,
        body: String,
    ) -> Result<gud_integrations::Comment, String> {
        if body.trim().is_empty() {
            return Err("comment is empty".into());
        }
        let core = self.clone();
        self.to_the_end(async move {
            let (adapter, repo) = core.hosting_adapter_for(&path).await?;
            adapter.add_comment(&repo, number, &body).await.map_err(|e| e.to_string())
        })
        .await
    }

    pub async fn repo_pr_reviews(
        &self,
        path: String,
        number: u64,
    ) -> Result<Vec<gud_integrations::Review>, String> {
        let (adapter, repo) = self.hosting_adapter_for(&path).await?;
        adapter.list_reviews(&repo, number).await.map_err(|e| e.to_string())
    }

    pub async fn repo_pr_review(
        &self,
        path: String,
        number: u64,
        // `approve` | `request_changes` | `comment`
        review_state: String,
        body: String,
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
        let core = self.clone();
        self.to_the_end(async move {
            let (adapter, repo) = core.hosting_adapter_for(&path).await?;
            adapter.submit_review(&repo, number, st, &body).await.map_err(|e| e.to_string())
        })
        .await
    }

    /// Stack membership for a PR: parent + children derived from
    /// branch topology. Read-only, no guards.
    pub async fn repo_pr_stack(
        &self,
        path: String,
        number: u64,
    ) -> Result<gud_integrations::PrStack, String> {
        let (adapter, repo) = self.hosting_adapter_for(&path).await?;
        adapter.pr_stack(&repo, number).await.map_err(|e| e.to_string())
    }

    pub async fn repo_issues(
        &self,
        path: String,
        // `open` | `closed`
        state_filter: String,
        limit: Option<u32>,
    ) -> Result<Vec<gud_integrations::Issue>, String> {
        let (adapter, repo) = self.hosting_adapter_for(&path).await?;
        let st = if state_filter == "closed" { IssueState::Closed } else { IssueState::Open };
        adapter.list_issues(&repo, st, limit.unwrap_or(50) as usize).await.map_err(|e| e.to_string())
    }

    pub async fn repo_issue_comments(
        &self,
        path: String,
        number: u64,
    ) -> Result<Vec<gud_integrations::Comment>, String> {
        let (adapter, repo) = self.hosting_adapter_for(&path).await?;
        adapter.list_issue_comments(&repo, number).await.map_err(|e| e.to_string())
    }

    pub async fn repo_issue_comment(
        &self,
        path: String,
        number: u64,
        body: String,
    ) -> Result<gud_integrations::Comment, String> {
        let core = self.clone();
        self.to_the_end(async move {
            let (adapter, repo) = core.hosting_adapter_for(&path).await?;
            adapter.add_issue_comment(&repo, number, &body).await.map_err(|e| e.to_string())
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
    pub provider: &'static str,
    /// The repository the branch is in, then the one it is a fork of.
    pub targets: Vec<PullTarget>,
}

fn same_repo(a: &RepoRef, b: &RepoRef) -> bool {
    a.full_name().eq_ignore_ascii_case(&b.full_name())
}

type Host = (Box<dyn HostingAdapter>, ResolvedHosting);

#[derive(Serialize)]
pub struct PullCommits {
    /// Merges included, which `commits` leaves out.
    pub total: usize,
    /// Newest first.
    pub commits: Vec<gud_git::ops::log::CommitText>,
}

impl Core {
    /// Every remote whose host is known. `origin` comes first, as the panels show
    /// what its host has.
    async fn hosted_remotes(&self, path: &str) -> Result<Vec<(String, ResolvedHosting)>, String> {
        let mut remotes =
            gud_git::remotes(self.executor(), Path::new(path)).await.map_err(|e| e.to_string())?;
        remotes.sort_by_key(|remote| remote.name != "origin");
        let settings = self.settings().lock().map_err(|e| e.to_string())?;
        let (github, gitlab) =
            (settings.hosting.github_base_url.as_deref(), settings.hosting.gitlab_base_url.as_deref());
        Ok(remotes
            .into_iter()
            .filter_map(|remote| {
                Some((remote.name, gud_integrations::resolve_hosting(&remote.url, github, gitlab)?))
            })
            .collect())
    }

    /// The host of `remote`; None when it is not known or not connected.
    fn host_of(&self, remotes: &[(String, ResolvedHosting)], remote: &str) -> Result<Option<Host>, String> {
        let Some((_, hosting)) = remotes.iter().find(|(name, _)| name == remote) else { return Ok(None) };
        let Some(token) = self.vault()?.token(provider_key(hosting.provider)) else { return Ok(None) };
        let adapter = build_hosting_adapter(hosting.provider, hosting.api_base.clone(), token)?;
        Ok(Some((adapter, hosting.clone())))
    }

    /// Where a branch of `remote` can go. None when the host is not known or not
    /// connected, so its website has to do.
    pub async fn pull_targets(&self, path: String, remote: String) -> Result<Option<PullTargets>, String> {
        let remotes = self.hosted_remotes(&path).await?;
        let Some((adapter, source)) = self.host_of(&remotes, &remote)? else { return Ok(None) };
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
        Ok(Some(PullTargets { provider: provider_key(source.provider), targets }))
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

    /// Creates a pull request into `repo` from a branch of `remote`.
    #[allow(clippy::too_many_arguments)] // the fields of the dialog
    pub async fn create_pull(
        &self,
        path: String,
        remote: String,
        repo: RepoRef,
        head: String,
        base: String,
        title: String,
        body: String,
        draft: bool,
    ) -> Result<PullRequest, String> {
        let core = self.clone();
        self.to_the_end(async move {
            let remotes = core.hosted_remotes(&path).await?;
            let (adapter, source) =
                core.host_of(&remotes, &remote)?.ok_or("The host of this repository is not connected.")?;
            // Exactly as in the remote's address, so that a plain pull request is not
            // taken for one between forks.
            let repo = if same_repo(&repo, &source.repo) { source.repo.clone() } else { repo };
            let pull = NewPullRequest { head_repo: source.repo, head, base, title, body, draft };
            adapter.create_pr(&repo, &pull).await.map_err(|e| e.to_string())
        })
        .await
    }

    /// Writes title and description from the commits and changes between two
    /// revisions. `into` is the target branch as the user knows it.
    pub async fn ai_generate_pull_request(
        &self,
        path: String,
        base: String,
        head: String,
        branch: String,
        into: String,
        draft: String,
    ) -> Result<String, String> {
        let repo = Path::new(&path);
        let ai = {
            let settings = self.settings().lock().map_err(|e| e.to_string())?;
            resolve_ai(&settings, settings.ai.commit_message_model.clone())?
        };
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
            .map(|reply| gud_ai::clean_pull_request(&reply))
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
    pub repo_name: String,
    pub pr: gud_integrations::PullRequest,
}

/// Merged Focus feed: items newest-first + per-repo skip notes.
#[derive(Serialize)]
pub struct FocusFeed {
    pub items: Vec<FocusPr>,
    pub notes: Vec<String>,
}

/// One repo's slice of the feed, or the note explaining why it was
/// skipped (bad origin, not connected, API failure).
struct FocusPart {
    repo_path: String,
    repo_name: String,
    prs: Vec<gud_integrations::PullRequest>,
}

/// Display name for a repo path (last component; fallback: the full
/// path). Same semantics as the frontend's repoName().
fn focus_repo_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

/// Pure merge of the per-repo fan-out results: items sorted
/// by updated_at descending (RFC3339 — both providers emit UTC `Z`, so
/// lexicographic ≈ chronological), tie-break repo_path asc then number
/// desc (deterministic); truncated to FOCUS_MAX_TOTAL; notes sorted
/// (JoinSet completion order is nondeterministic).
fn merge_focus(parts: Vec<Result<FocusPart, String>>) -> FocusFeed {
    let mut items: Vec<FocusPr> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for part in parts {
        match part {
            Ok(p) => {
                let FocusPart { repo_path, repo_name, prs } = p;
                items.extend(prs.into_iter().map(|pr| FocusPr {
                    repo_path: repo_path.clone(),
                    repo_name: repo_name.clone(),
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
    notes.sort();
    FocusFeed { items, notes }
}

impl Core {
    /// Focus feed across the given repo paths. Parallel fan-out
    /// via JoinSet — `#[async_trait]` makes the adapter futures Send, and
    /// the tasks own everything they touch (State borrows can't be
    /// spawned). Per-repo failures become notes. Read-only.
    pub async fn focus_prs(
        &self,
        paths: Vec<String>,
        // `open` | `merged` | `closed`
        state_filter: String,
        limit: Option<u32>,
    ) -> Result<FocusFeed, String> {
        let st = pr_state_filter(&state_filter);
        let per_repo = limit.unwrap_or(FOCUS_PER_REPO);
        // Snapshot what the tasks need — State borrows, tasks must own.
        let (gh_base, gl_base, vault, executor) = {
            let s = self.settings().lock().map_err(|e| e.to_string())?;
            (
                s.hosting.github_base_url.clone(),
                s.hosting.gitlab_base_url.clone(),
                s.vault(),
                self.executor().clone(),
            )
        };
        let mut set = tokio::task::JoinSet::new();
        for path in paths {
            let (executor, vault) = (executor.clone(), vault.clone());
            let (gh_base, gl_base) = (gh_base.clone(), gl_base.clone());
            set.spawn(async move {
                let name = focus_repo_name(&path);
                let remotes = ops::branch::remotes(&executor, std::path::Path::new(&path))
                    .await
                    .map_err(|e| format!("{name}: {e}"))?;
                let origin =
                    remotes.iter().find(|r| r.name == "origin").map(|r| r.url.as_str()).unwrap_or("");
                let resolved = gud_integrations::resolve_hosting(
                    origin,
                    gh_base.as_deref(),
                    gl_base.as_deref(),
                )
                .ok_or_else(|| {
                    format!("{name}: origin is not on a supported host or a configured self-hosted server")
                })?;
                let token = vault.token(provider_key(resolved.provider)).ok_or_else(|| {
                    format!(
                        "{name}: {} is not connected — Settings → Integrations",
                        provider_name(resolved.provider)
                    )
                })?;
                let adapter = build_hosting_adapter(resolved.provider, resolved.api_base, token)?;
                let prs = adapter
                    .list_prs(&resolved.repo, st, per_repo as usize)
                    .await
                    .map_err(|e| format!("{name}: {e}"))?;
                Ok(FocusPart { repo_path: path, repo_name: name, prs })
            });
        }
        let mut parts = Vec::new();
        while let Some(joined) = set.join_next().await {
            match joined {
                Ok(part) => parts.push(part),
                Err(e) => parts.push(Err(format!("focus task failed: {e}"))),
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

    fn part(path: &str, prs: Vec<(u64, &str)>) -> Result<FocusPart, String> {
        Ok(FocusPart {
            repo_path: path.into(),
            repo_name: focus_repo_name(path),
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
                })
                .collect(),
        })
    }

    #[test]
    fn focus_repo_name_variants() {
        assert_eq!(focus_repo_name("C:\\dev\\gitshot"), "gitshot");
        assert_eq!(focus_repo_name("C:\\dev\\gitshot\\"), "gitshot");
        assert_eq!(focus_repo_name("/home/u/repos/api"), "api");
        // Fallback: no file name (empty path) → the input itself.
        assert_eq!(focus_repo_name(""), "");
    }

    #[test]
    fn merge_focus_sorts_ties_and_collects_notes() {
        let parts = vec![
            part("/r/b", vec![(2, "2026-01-02T00:00:00Z"), (1, "2026-01-01T00:00:00Z")]),
            Err("b: nope".to_string()),
            part("/r/a", vec![(3, "2026-01-03T00:00:00Z"), (4, "2026-01-03T00:00:00Z")]),
            Err("a: also nope".to_string()),
        ];
        let feed = merge_focus(parts);
        // Newest first; the equal-timestamp pair tie-breaks repo_path
        // asc then number desc (#4 before #3); oldest last.
        let order: Vec<u64> = feed.items.iter().map(|i| i.pr.number).collect();
        assert_eq!(order, vec![4, 3, 2, 1]);
        // Notes sorted (JoinSet order is nondeterministic).
        assert_eq!(feed.notes, vec!["a: also nope", "b: nope"]);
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
