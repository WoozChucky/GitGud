//! GitGud hosting-provider integrations (Phase 5 part 5b;
//! GitLab part 5k).
//!
//! Pure crate: a unified PR/issue/comment model behind a `HostingAdapter`
//! trait, REST adapters (GitHub, GitLab — PAT auth + OAuth PKCE browser
//! sign-in; Bitbucket Cloud — API token; Azure DevOps and Codeberg — PAT),
//! provider detection from git remote URLs, and self-hosted server
//! resolution (GitHub Enterprise / self-hosted GitLab base URLs). Token
//! storage lives in gud-store (OS credential store);
//! this crate never touches the keyring or the UI — callers pass tokens
//! in.

pub mod adapter;
mod adf;
pub mod azure;
pub mod bitbucket;
pub mod codeberg;
pub mod error;
pub mod github;
pub mod gitlab;
mod html;
pub mod jira;
pub mod models;
pub mod oauth;
mod paging;
pub mod pictures;
mod reading;
pub mod remote;
pub mod time;
pub mod trello;

use gud_http as http;
pub use gud_http::{is_same_address, ADDRESS_WITH_LOGIN};

pub use adapter::{HostingAdapter, IssueTrackerAdapter};
pub use azure::AzureDevOpsAdapter;
pub use bitbucket::BitbucketAdapter;
pub use codeberg::CodebergAdapter;
pub use error::IntegrationsError;
pub use github::GitHubAdapter;
pub use gitlab::GitLabAdapter;
pub use jira::JiraAdapter;
pub use models::{
    AccountRepo, Comment, Discussion, Issue, IssueQuery, IssueState, Label, MergeMethod, MergeOutcome,
    NewPullRequest, PrStack, PrState, PullRequest, RepoInfo, RepoRef, Review, ReviewState, StatusTransition,
    TrackerIssue, UserRef, MAX_COMMENTS,
};
pub use remote::{
    api_base, detect_provider, normalize_server_root, parse_azure_repo, parse_bitbucket_repo,
    parse_codeberg_repo, parse_github_repo, parse_gitlab_repo, resolve_hosting, Provider, ResolvedHosting,
};
pub use trello::{TrelloAdapter, TrelloBoard};
