//! Unified PR/issue/comment model: each provider maps its wire shape into
//! these.
//!
//! Timestamps stay raw RFC3339 strings: formatting belongs to the UI and
//! every provider formats differently; parsing can land with the UI part.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

/// A repository on a hosting provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoRef {
    pub owner: String,
    pub name: String,
}

impl RepoRef {
    pub fn new(owner: impl Into<String>, name: impl Into<String>) -> Self {
        Self { owner: owner.into(), name: name.into() }
    }

    /// From `owner/name`, where the owner may contain more slashes.
    pub fn parse(full_name: &str) -> Option<Self> {
        full_name.rsplit_once('/').map(|(owner, name)| Self::new(owner, name))
    }

    /// REST path segment: `owner/name`.
    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}

/// A repository the connected account can clone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountRepo {
    /// `owner/name`, with every parent group on GitLab.
    pub full_name: String,
    pub clone_url: String,
    pub private: bool,
    pub description: Option<String>,
}

/// A provider user (author, assignee, commenter).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserRef {
    pub login: String,
    pub avatar_url: Option<String>,
}

/// A label/tag on a PR or issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    pub name: String,
    /// Hex color without `#` when the provider gives one (GitHub does).
    pub color: String,
}

/// Pull-request lifecycle. Providers disagree (GitHub "closed" includes
/// merges, GitLab has a separate merged state) — adapters map to this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PrState {
    #[default]
    Open,
    Merged,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum IssueState {
    #[default]
    Open,
    Closed,
}

/// Merge strategy for `merge_pr`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

impl MergeMethod {
    /// Provider wire value (GitHub `merge_method` enum).
    pub fn wire(&self) -> &'static str {
        match self {
            MergeMethod::Merge => "merge",
            MergeMethod::Squash => "squash",
            MergeMethod::Rebase => "rebase",
        }
    }
}

/// Unified pull request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub state: PrState,
    pub author: UserRef,
    pub source_branch: String,
    pub target_branch: String,
    pub draft: bool,
    /// RFC3339 creation/update times (raw provider strings).
    pub created_at: String,
    pub updated_at: String,
    /// Web URL (open in browser / external).
    pub url: String,
    pub labels: Vec<Label>,
    /// Description, in Markdown. Azure DevOps shortens it in lists.
    pub body: String,
    /// The newest commit of the source branch, where the host tells. Bitbucket
    /// shortens it.
    #[serde(default)]
    pub head_commit: Option<String>,
}

impl PullRequest {
    /// Whether this is known to have other commits than when `seen` was its
    /// newest.
    pub fn is_ahead_of(&self, seen: Option<&str>) -> bool {
        let known = |commit: Option<&str>| commit.map(str::to_ascii_lowercase).filter(|one| !one.is_empty());
        match (known(seen), known(self.head_commit.as_deref())) {
            (Some(seen), Some(now)) => !now.starts_with(&seen) && !seen.starts_with(&now),
            _ => false,
        }
    }
}

/// What a repository says about itself before a pull request is made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoInfo {
    /// None while the repository is empty.
    pub default_branch: Option<String>,
    /// The repository this one is a fork of.
    pub parent: Option<RepoRef>,
}

/// A pull request to be created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPullRequest {
    /// Repository the branch `head` is in; another one for forks.
    pub head_repo: RepoRef,
    pub head: String,
    pub base: String,
    pub title: String,
    /// Description, in Markdown.
    pub body: String,
    pub draft: bool,
}

/// Unified issue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    pub number: u64,
    pub title: String,
    pub state: IssueState,
    /// The provider's own name for the state ("Active"), where there are
    /// more than two.
    pub status: Option<String>,
    /// "Bug", "User Story", …, where issues have types.
    pub kind: Option<String>,
    pub author: UserRef,
    pub assignees: Vec<UserRef>,
    pub created_at: String,
    pub updated_at: String,
    pub url: String,
    pub labels: Vec<Label>,
    /// Description, in Markdown.
    pub body: String,
}

/// Unified comment (issue/PR discussion entry).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    /// Only to tell it from the others of the same discussion; services write
    /// them in ways of their own. Empty when the service did not say.
    pub id: String,
    pub author: UserRef,
    pub body: String,
    pub created_at: String,
}

/// More comments than these are not read, or not shown.
pub const MAX_COMMENTS: usize = 500;

/// What was written about something.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Discussion {
    /// Oldest first.
    pub comments: Vec<Comment>,
    /// There are older ones, which are left out.
    pub has_more: bool,
}

impl Discussion {
    /// The newest [`MAX_COMMENTS`] of these, which are oldest first. `has_older`
    /// when some were not even read.
    pub fn newest(mut comments: Vec<Comment>, has_older: bool) -> Self {
        let surplus = comments.len().saturating_sub(MAX_COMMENTS);
        comments.drain(..surplus);
        Self { comments, has_more: has_older || surplus > 0 }
    }
}

impl Discussion {
    /// The same for those that were read page by page with the newest first. One
    /// that is written meanwhile moves others to the next page, so they can
    /// come twice.
    pub(crate) fn from_newest(mut comments: Vec<Comment>) -> Self {
        let mut known = HashSet::new();
        comments.retain(|comment| comment.id.is_empty() || known.insert(comment.id.clone()));
        comments.reverse();
        Self::newest(comments, false)
    }
}

/// All there are.
impl From<Vec<Comment>> for Discussion {
    fn from(comments: Vec<Comment>) -> Self {
        Self { comments, has_more: false }
    }
}

impl FromIterator<Comment> for Discussion {
    fn from_iter<T: IntoIterator<Item = Comment>>(comments: T) -> Self {
        Vec::from_iter(comments).into()
    }
}

/// Outcome of a pull-request review (GitHub review states; unknown wire
/// values map to `Commented` — the safe, non-blocking interpretation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ReviewState {
    #[default]
    Commented,
    Approved,
    ChangesRequested,
    Dismissed,
    Pending,
}

/// Unified PR review: one reviewer's approve / request-
/// changes / comment submission on a pull request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Review {
    pub id: u64,
    pub author: UserRef,
    pub state: ReviewState,
    pub body: String,
    /// RFC3339 submission time (raw provider string; empty for pending
    /// reviews, which have no submission yet).
    pub submitted_at: String,
}

/// Stack membership: a PR plus its neighbours in a stacked
/// chain, derived from branch topology (parent's head == this base;
/// children's base == this head). Full PR values so the UI can navigate
/// to a neighbour by reusing the object it already holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrStack {
    pub anchor: PullRequest,
    /// PR whose head branch is the anchor's base branch (the stack's
    /// downward neighbour); None when the base is a long-lived branch.
    pub parent: Option<PullRequest>,
    /// PRs whose base branch is the anchor's head branch (stacked on
    /// top), creation order; empty when nothing stacks here.
    pub children: Vec<PullRequest>,
}

// ---- Issue trackers (Phase 6 part 6j) ----
//
// Jira is the first tracker integration: no git hosting, string keys
// (`GUD-123`), workflow transitions. It sits beside the PR model, not
// inside it.

/// Issue-list scope. Maps to JQL in the Jira adapter: `mine` → `assignee =
/// currentUser()`, `state` →
/// `statusCategory !=/= Done` (None = no clause = all states),
/// `project` → `project = KEY`, `text` → `summary ~ "…"`. Values are
/// JQL-escaped at query-build time, never by callers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueQuery {
    /// Only issues assigned to the authenticated user.
    pub mine: bool,
    /// None = all states.
    pub state: Option<IssueState>,
    /// Scope container: Jira project key (`project = KEY`);
    /// Trello board id — Trello lists are board-scoped. Adapters interpret per
    /// provider; callers pass the value the
    /// provider's own listing produced.
    pub project: Option<String>,
    /// Free-text summary search (`summary ~ "…"`).
    pub text: Option<String>,
}

/// A tracker issue (Jira today; any tracker tomorrow). The key is a
/// string — `Issue.number: u64` cannot hold `GUD-123`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackerIssue {
    /// Provider-native issue key ("GUD-123").
    pub key: String,
    /// Summary/title.
    pub title: String,
    /// Mapped from the status category (Jira: `done` → Closed,
    /// everything else Open).
    pub state: IssueState,
    /// Raw status name ("In Progress").
    pub status: String,
    /// Jira status category key ("new"/"indeterminate"/"done";
    /// "" when the wire omitted it).
    pub status_category: String,
    /// Issue type name ("Bug", "Task", …).
    pub issue_type: String,
    pub project_key: String,
    pub project_name: String,
    /// Creator.
    pub author: UserRef,
    pub assignee: Option<UserRef>,
    /// RFC3339-ish raw provider strings (same policy as the PR model).
    pub created_at: String,
    pub updated_at: String,
    /// Web URL (Jira: `{site}/browse/{KEY}`).
    pub url: String,
    pub labels: Vec<Label>,
    /// Description text, when the issue has one (field configurations
    /// can hide it — Jira omits the field rather than sending empty).
    pub description: Option<String>,
    /// Available status transitions — populated by `get_issue` (Jira
    /// `expand=transitions`), empty on list reads.
    pub transitions: Vec<StatusTransition>,
}

/// A status change available from an issue's current state (a Jira
/// workflow transition).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusTransition {
    /// Transition id (Jira: numeric string).
    pub id: String,
    /// Transition name ("Start Progress").
    pub name: String,
    /// Target status name.
    pub to_status: String,
    /// Target status category key ("new"/"indeterminate"/"done").
    pub to_category: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_commits_are_known_when_both_are() {
        let pull = |head: Option<&str>| -> PullRequest {
            serde_json::from_value(serde_json::json!({
                "number": 1, "title": "", "state": "open", "author": { "login": "ana", "avatar_url": null },
                "source_branch": "a", "target_branch": "b", "draft": false, "created_at": "",
                "updated_at": "", "url": "", "labels": [], "body": "", "head_commit": head,
            }))
            .unwrap()
        };
        for (now, seen, is_ahead) in [
            (Some("abcdef12"), Some("abcdef12"), false),
            (Some("abcdef12"), Some("ABCDEF1234567890"), false),
            (Some("abcdef1234567890"), Some("abcdef12"), false),
            (Some("bbcdef12"), Some("abcdef12"), true),
            (Some("abcdef12"), None, false),
            (None, Some("abcdef12"), false),
            (Some(""), Some("abcdef12"), false),
            (Some("abcdef12"), Some(""), false),
        ] {
            assert_eq!(pull(now).is_ahead_of(seen), is_ahead, "{now:?} {seen:?}");
        }
    }

    #[test]
    fn of_a_long_discussion_the_newest_comments_stay() {
        let comments = |count: usize| {
            let author = || UserRef { login: "ana".into(), avatar_url: None };
            let one = |id: usize| Comment {
                id: id.to_string(),
                author: author(),
                body: String::new(),
                created_at: String::new(),
            };
            (1..=count).map(one).collect::<Vec<_>>()
        };
        let all = Discussion::newest(comments(MAX_COMMENTS), false);
        assert_eq!((all.comments.len(), all.has_more), (MAX_COMMENTS, false));
        let cut = Discussion::newest(comments(MAX_COMMENTS + 2), false);
        assert_eq!((cut.comments.len(), cut.has_more), (MAX_COMMENTS, true));
        assert_eq!((cut.comments[0].id.as_str(), cut.comments.last().unwrap().id.as_str()), ("3", "502"));
        assert!(Discussion::newest(comments(1), true).has_more, "older ones were not read");
    }
}
