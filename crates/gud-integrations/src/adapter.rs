//! The adapter contract: one trait, one implementation per
//! hosting provider. Callers hold `Arc<dyn HostingAdapter>`; the UI and
//! CLI never see provider wire types.

use async_trait::async_trait;

use crate::error::IntegrationsError;
use crate::models::{
    AccountRepo, Comment, Discussion, Issue, IssueQuery, IssueState, MergeMethod, MergeOutcome,
    NewPullRequest, PrStack, PrState, PullRequest, RepoInfo, RepoRef, Review, ReviewState, StatusTransition,
    TrackerIssue, UserRef,
};

/// Enough to choose from; reading more would take too long.
pub const MAX_BRANCHES: usize = 1000;

#[async_trait]
pub trait HostingAdapter: Send + Sync {
    /// Stable provider id — also the keyring target for the token
    /// (`gud-store::credentials::integration_*`, kind `int`).
    fn provider_id(&self) -> &'static str;

    /// Validate the token and identify the account (connect-time check).
    async fn whoami(&self) -> Result<UserRef, IntegrationsError>;

    /// Repositories of the connected account, most recently active first.
    async fn list_account_repos(&self, _limit: usize) -> Result<Vec<AccountRepo>, IntegrationsError> {
        Err(IntegrationsError::Unsupported("listing repositories".into()))
    }

    /// PRs in `state` (Merged is provider-mapped: GitHub reports merged
    /// PRs as closed with `merged_at` set). `limit` caps the page size.
    async fn list_prs(
        &self,
        repo: &RepoRef,
        state: PrState,
        limit: usize,
    ) -> Result<Vec<PullRequest>, IntegrationsError>;

    async fn get_pr(&self, repo: &RepoRef, number: u64) -> Result<PullRequest, IntegrationsError>;

    async fn repo_info(&self, repo: &RepoRef) -> Result<RepoInfo, IntegrationsError>;

    /// Names of the repository's branches, up to [`MAX_BRANCHES`].
    async fn list_branches(&self, repo: &RepoRef) -> Result<Vec<String>, IntegrationsError>;

    /// Creates a pull request into `repo`.
    async fn create_pr(&self, repo: &RepoRef, pr: &NewPullRequest) -> Result<PullRequest, IntegrationsError>;

    /// Merge a PR with the given strategy. `NotMergeable` when the
    /// provider refuses (conflicts, failing checks, not merged-yet rules).
    /// `seen` is the newest commit the user knows of. When there are others by
    /// now nothing is merged, and the answer is `NewCommits`.
    async fn merge_pr(
        &self,
        repo: &RepoRef,
        number: u64,
        method: MergeMethod,
        seen: Option<&str>,
    ) -> Result<MergeOutcome, IntegrationsError>;

    /// Why a merge was refused, for hosts that give the same answer to new
    /// commits and to conflicts.
    async fn why_not_merged(&self, repo: &RepoRef, number: u64, seen: Option<&str>) -> IntegrationsError {
        if seen.is_some() && self.get_pr(repo, number).await.is_ok_and(|pr| pr.is_ahead_of(seen)) {
            IntegrationsError::NewCommits
        } else {
            IntegrationsError::NotMergeable
        }
    }

    /// Issues in `state` (PRs never appear — providers that mix them into
    /// the issues endpoint are filtered by adapters).
    async fn list_issues(
        &self,
        repo: &RepoRef,
        state: IssueState,
        limit: usize,
    ) -> Result<Vec<Issue>, IntegrationsError>;

    /// Comment on a PR or issue (same endpoint on GitHub).
    async fn add_comment(
        &self,
        repo: &RepoRef,
        number: u64,
        body: &str,
    ) -> Result<Comment, IntegrationsError>;

    /// Discussion history of a PR or issue, oldest first.
    async fn list_comments(&self, repo: &RepoRef, number: u64) -> Result<Discussion, IntegrationsError>;

    /// Comments on an issue, oldest first. Only providers that number
    /// issues and PRs separately need their own.
    async fn list_issue_comments(
        &self,
        repo: &RepoRef,
        number: u64,
    ) -> Result<Discussion, IntegrationsError> {
        self.list_comments(repo, number).await
    }

    async fn add_issue_comment(
        &self,
        repo: &RepoRef,
        number: u64,
        body: &str,
    ) -> Result<Comment, IntegrationsError> {
        self.add_comment(repo, number, body).await
    }

    /// Review history of a PR. Default: `Unsupported` — only
    /// GitHub has per-user review events; GitLab's approval rules are a
    /// different model and adapters opt in when they grow one.
    async fn list_reviews(&self, _repo: &RepoRef, _number: u64) -> Result<Vec<Review>, IntegrationsError> {
        Err(IntegrationsError::Unsupported("PR reviews".into()))
    }

    /// Submit a review on a PR. Only the three user-facing events exist
    /// (`Approve`, `ChangesRequested`, `Commented`); dismissals and
    /// pending/draft reviews are out of scope. It is about the commit in
    /// `seen`, also when there are newer ones. Default: `Unsupported`.
    async fn submit_review(
        &self,
        _repo: &RepoRef,
        _number: u64,
        _state: ReviewState,
        _body: &str,
        _seen: Option<&str>,
    ) -> Result<Review, IntegrationsError> {
        Err(IntegrationsError::Unsupported("PR reviews".into()))
    }

    /// Stack membership for a PR: the PR it stacks on (its head
    /// is this PR's base) and the PRs stacked on it (their base is this
    /// PR's head). Default: `Unsupported` — only GitHub exposes stack
    /// membership; adapters opt in when they grow one.
    async fn pr_stack(&self, _repo: &RepoRef, _number: u64) -> Result<PrStack, IntegrationsError> {
        Err(IntegrationsError::Unsupported("PR stacks".into()))
    }
}

/// Issue-tracker contract: trackers have no git hosting,
/// so this sits beside `HostingAdapter` instead of implementing it —
/// issue keys are strings, lists are scoped by `IssueQuery` (JQL on
/// Jira), and there are no repos, PRs, or merges. Callers hold
/// `Arc<dyn IssueTrackerAdapter>`; the UI and CLI never see provider
/// wire types.
#[async_trait]
pub trait IssueTrackerAdapter: Send + Sync {
    /// Stable provider id — also the keyring target for the token
    /// (`gud-store::credentials::integration_*`, kind `int`).
    fn provider_id(&self) -> &'static str;

    /// Validate the token and identify the account (connect-time check).
    async fn whoami(&self) -> Result<UserRef, IntegrationsError>;

    /// Issues matching `query`, at most `limit` (adapters clamp to the
    /// provider's page cap).
    async fn list_issues(
        &self,
        query: &IssueQuery,
        limit: usize,
    ) -> Result<Vec<TrackerIssue>, IntegrationsError>;

    /// One issue by key, transitions expanded (the UI dropdown reads
    /// them off this value).
    async fn get_issue(&self, key: &str) -> Result<TrackerIssue, IntegrationsError>;

    /// Status transitions available on an issue (its workflow allows).
    async fn list_transitions(&self, key: &str) -> Result<Vec<StatusTransition>, IntegrationsError>;

    /// Move an issue to the state a transition leads to. 2xx = done
    /// (fire-and-confirm, the Azure merge precedent).
    async fn transition_issue(&self, key: &str, transition_id: &str) -> Result<(), IntegrationsError>;

    /// Comment on an issue.
    async fn add_comment(&self, key: &str, body: &str) -> Result<Comment, IntegrationsError>;

    /// Comment history of an issue, oldest first.
    async fn list_comments(&self, key: &str) -> Result<Discussion, IntegrationsError>;
}
