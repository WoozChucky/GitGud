//! What a refresh reads besides the history and the [`lists`](super::lists). The
//! parts ask Git partly the same, so they share the answers.

use std::path::Path;

use serde::Serialize;

use super::branch::{branches, BranchInfo};
use super::conflicts::{conflict_files, ConflictFile};
use super::status::{status, StatusReport};
use super::stopped::{stopped, Stopped};
use crate::executor::{GitError, GitExecutor};

/// All that a change of files in the folder or of the index can change.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RepoFiles {
    pub status: StatusReport,
    pub conflicts: Vec<ConflictFile>,
}

pub async fn files(exec: &GitExecutor, repo: &Path) -> Result<RepoFiles, GitError> {
    let exec = &exec.once();
    let (status, conflicts) = tokio::try_join!(status(exec, repo), conflict_files(exec, repo))?;
    Ok(RepoFiles { status, conflicts })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Overview {
    pub status: StatusReport,
    pub branches: Vec<BranchInfo>,
    pub conflicts: Vec<ConflictFile>,
    /// The merge, revert, cherry-pick or rebase that waits. It may have some when
    /// there is none here and not everything is `complete`.
    pub stopped: Option<Stopped>,
    /// Nothing is missing because it could not be read.
    pub complete: bool,
}

/// Fails when there is no status or there are no branches.
pub async fn overview(exec: &GitExecutor, repo: &Path) -> Result<Overview, GitError> {
    let exec = &exec.once();
    let must = async { tokio::try_join!(status(exec, repo), branches(exec, repo)) };
    let (must, conflicts, stopped) = tokio::join!(must, conflict_files(exec, repo), stopped(exec, repo));
    let (status, branches) = must?;
    Ok(Overview {
        status,
        branches,
        complete: conflicts.is_ok() && stopped.is_ok(),
        conflicts: conflicts.unwrap_or_default(),
        stopped: stopped.unwrap_or_default(),
    })
}
