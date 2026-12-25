//! Branches: listing, creating, renaming, deleting, checking out.

use gud_git::ops;

use crate::remotes::{remote_out, RemoteOpOutput};
use crate::run::RunningKind;
use crate::Core;

impl Core {
    pub async fn list_branches(&self, path: String) -> Result<Vec<ops::BranchInfo>, String> {
        ops::branch::branches(self.executor(), std::path::Path::new(&path)).await.map_err(|e| e.to_string())
    }

    /// Remote-tracking branches for the sidebar REMOTE section (Phase 7c).
    pub async fn list_remote_branches(&self, path: String) -> Result<Vec<ops::RemoteBranchInfo>, String> {
        ops::branch::remote_branches(self.executor(), std::path::Path::new(&path))
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn create_branch(
        &self,
        path: String,
        name: String,
        start_point: Option<String>,
    ) -> Result<(), String> {
        let _running = self.runs(RunningKind::Change, &path);
        ops::branch::create_branch(
            self.executor(),
            std::path::Path::new(&path),
            &name,
            start_point.as_deref(),
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub async fn delete_branch(&self, path: String, name: String, force: Option<bool>) -> Result<(), String> {
        let _running = self.runs(RunningKind::Change, &path);
        ops::branch::delete_branch(
            self.executor(),
            std::path::Path::new(&path),
            &name,
            force.unwrap_or(false),
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Commits that deleting these branches would leave on no branch or tag.
    pub async fn commits_only_on(
        &self,
        path: String,
        local: Option<String>,
        remote: Option<String>,
    ) -> Result<usize, String> {
        ops::branch::commits_only_on(
            self.executor(),
            std::path::Path::new(&path),
            local.as_deref(),
            remote.as_deref(),
        )
        .await
        .map_err(|e| e.to_string())
    }

    pub async fn delete_remote_branch(
        &self,
        path: String,
        remote: String,
        name: String,
    ) -> Result<RemoteOpOutput, String> {
        // Whose logins it uses is clear now, not when its turn comes.
        let (core, git) = (self.clone(), self.executor().as_now());
        self.to_the_end(async move {
            let _running = core.runs(RunningKind::Remote, &path);
            let _turn = core.remote_turn(&path).await;
            ops::branch::delete_remote_branch(&git, std::path::Path::new(&path), &remote, &name)
                .await
                .map(remote_out)
                .map_err(|e| e.to_string())
        })
        .await
    }

    pub async fn checkout_branch(&self, path: String, target: String) -> Result<(), String> {
        let _running = self.runs(RunningKind::Change, &path);
        ops::branch::checkout(self.executor(), std::path::Path::new(&path), &target)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Rename a branch (`git branch -m`), sidebar branch menu.
    pub async fn rename_branch(&self, path: String, old: String, new: String) -> Result<(), String> {
        let _running = self.runs(RunningKind::Change, &path);
        ops::branch::rename_branch(self.executor(), std::path::Path::new(&path), &old, &new)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Point a branch at an upstream without pushing (`git branch
    /// --set-upstream-to=`), sidebar branch menu.
    pub async fn set_upstream(&self, path: String, name: String, upstream: String) -> Result<(), String> {
        let _running = self.runs(RunningKind::Change, &path);
        ops::branch::set_upstream(self.executor(), std::path::Path::new(&path), &name, &upstream)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}
