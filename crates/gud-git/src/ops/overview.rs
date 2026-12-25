//! What a refresh reads besides the history and the [`lists`](super::lists). The
//! parts ask Git partly the same, so they share the answers.

use std::path::Path;

use serde::Serialize;

use super::branch::{branches, BranchInfo};
use super::cherry::{cherry_pick_status, CherryPickStatus};
use super::conflicts::{conflict_files, ConflictFile};
use super::rebase::{rebase_status, RebaseStatus};
use super::status::{status, StatusReport};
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
    /// None when it could not be read, as with the next.
    pub rebase: Option<RebaseStatus>,
    pub cherry_pick: Option<CherryPickStatus>,
    /// Nothing is missing because it could not be read.
    pub complete: bool,
}

/// Fails when there is no status or there are no branches.
pub async fn overview(exec: &GitExecutor, repo: &Path) -> Result<Overview, GitError> {
    let exec = &exec.once();
    // These two only look where the Git folder is and what a mark in it names.
    let plain = &exec.plain().await;
    let must = async { tokio::try_join!(status(exec, repo), branches(exec, repo)) };
    let (must, conflicts, rebase, cherry_pick) = tokio::join!(
        must,
        conflict_files(exec, repo),
        rebase_status(plain, repo),
        cherry_pick_status(plain, repo),
    );
    let (status, branches) = must?;
    Ok(Overview {
        status,
        branches,
        complete: conflicts.is_ok() && rebase.is_ok() && cherry_pick.is_ok(),
        conflicts: conflicts.unwrap_or_default(),
        rebase: rebase.ok(),
        cherry_pick: cherry_pick.ok(),
    })
}
