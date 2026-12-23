//! Tauri commands behind the "Create pull request" dialog.

use std::path::Path;

use gud_integrations::{HostingAdapter, NewPullRequest, PullRequest, RepoRef, ResolvedHosting};
use serde::Serialize;
use tauri::State;

use crate::{build_hosting_adapter, provider_key, resolve_ai, AppInner};

/// More commits than this are not worth reading for a description.
const MAX_COMMITS: usize = 100;

/// A repository the pull request can go into.
#[derive(Serialize)]
pub(crate) struct PullTarget {
    repo: RepoRef,
    default_branch: Option<String>,
    branches: Vec<String>,
    /// The local remote for it, whose branches changes can be compared with.
    remote: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct PullTargets {
    provider: &'static str,
    /// The repository the branch is in, then the one it is a fork of.
    targets: Vec<PullTarget>,
}

fn same_repo(a: &RepoRef, b: &RepoRef) -> bool {
    a.full_name().eq_ignore_ascii_case(&b.full_name())
}

/// Every remote whose host is known. `origin` comes first, as the panels show
/// what its host has.
async fn hosted_remotes(
    state: &State<'_, AppInner>,
    path: &str,
) -> Result<Vec<(String, ResolvedHosting)>, String> {
    let mut remotes = gud_git::remotes(&state.executor, Path::new(path)).await.map_err(|e| e.to_string())?;
    remotes.sort_by_key(|remote| remote.name != "origin");
    let settings = state.settings.lock().map_err(|e| e.to_string())?;
    let (github, gitlab) =
        (settings.hosting.github_base_url.as_deref(), settings.hosting.gitlab_base_url.as_deref());
    Ok(remotes
        .into_iter()
        .filter_map(|remote| {
            Some((remote.name, gud_integrations::resolve_hosting(&remote.url, github, gitlab)?))
        })
        .collect())
}

type Host = (Box<dyn HostingAdapter>, ResolvedHosting);

/// The host of `remote`; None when it is not known or not connected.
fn host_of(
    state: &State<'_, AppInner>,
    remotes: &[(String, ResolvedHosting)],
    remote: &str,
) -> Result<Option<Host>, String> {
    let Some((_, hosting)) = remotes.iter().find(|(name, _)| name == remote) else { return Ok(None) };
    let Some(token) = state.vault()?.token(provider_key(hosting.provider)) else { return Ok(None) };
    let adapter = build_hosting_adapter(hosting.provider, hosting.api_base.clone(), token)?;
    Ok(Some((adapter, hosting.clone())))
}

/// Where a branch of `remote` can go. None when the host is not known or not
/// connected, so its website has to do.
#[tauri::command]
pub(crate) async fn pull_targets(
    state: State<'_, AppInner>,
    path: String,
    remote: String,
) -> Result<Option<PullTargets>, String> {
    let remotes = hosted_remotes(&state, &path).await?;
    let Some((adapter, source)) = host_of(&state, &remotes, &remote)? else { return Ok(None) };
    let (info, branches) = tokio::join!(adapter.repo_info(&source.repo), adapter.list_branches(&source.repo));
    let info = info.map_err(|e| e.to_string())?;
    let mut found = vec![(source.repo.clone(), info.default_branch, branches.map_err(|e| e.to_string())?)];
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

#[derive(Serialize)]
pub(crate) struct PullCommits {
    /// Merges included, which `commits` leaves out.
    total: usize,
    /// Newest first.
    commits: Vec<gud_git::ops::log::CommitText>,
}

/// Commits a pull request from `head` into `base` would have.
#[tauri::command]
pub(crate) async fn pull_commits(
    state: State<'_, AppInner>,
    path: String,
    base: String,
    head: String,
) -> Result<PullCommits, String> {
    use gud_git::ops::log::{commits_between, count_between};
    let repo = Path::new(&path);
    let (total, commits) = tokio::join!(
        count_between(&state.executor, repo, &base, &head),
        commits_between(&state.executor, repo, &base, &head, MAX_COMMITS),
    );
    Ok(PullCommits { total: total.map_err(|e| e.to_string())?, commits: commits.map_err(|e| e.to_string())? })
}

/// Creates a pull request into `repo` from a branch of `remote`.
#[tauri::command]
#[allow(clippy::too_many_arguments)] // the fields of the dialog
pub(crate) async fn create_pull(
    state: State<'_, AppInner>,
    path: String,
    remote: String,
    repo: RepoRef,
    head: String,
    base: String,
    title: String,
    body: String,
    draft: bool,
) -> Result<PullRequest, String> {
    let remotes = hosted_remotes(&state, &path).await?;
    let (adapter, source) =
        host_of(&state, &remotes, &remote)?.ok_or("The host of this repository is not connected.")?;
    // Exactly as in the remote's address, so that a plain pull request is not
    // taken for one between forks.
    let repo = if same_repo(&repo, &source.repo) { source.repo.clone() } else { repo };
    let pull = NewPullRequest { head_repo: source.repo, head, base, title, body, draft };
    adapter.create_pr(&repo, &pull).await.map_err(|e| e.to_string())
}

/// Writes title and description from the commits and changes between two
/// revisions. `into` is the target branch as the user knows it.
#[tauri::command]
pub(crate) async fn ai_generate_pull_request(
    state: State<'_, AppInner>,
    path: String,
    base: String,
    head: String,
    branch: String,
    into: String,
    draft: String,
) -> Result<String, String> {
    let repo = Path::new(&path);
    let ai = {
        let settings = state.settings.lock().map_err(|e| e.to_string())?;
        resolve_ai(&settings, settings.ai.commit_message_model.clone())?
    };
    let (commits, diff) = tokio::join!(
        gud_git::ops::log::commits_between(&state.executor, repo, &base, &head, MAX_COMMITS),
        gud_git::diff_text(&state.executor, repo, gud_git::DiffTarget::Range(&base, &head), None),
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
