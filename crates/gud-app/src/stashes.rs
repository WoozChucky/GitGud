//! Stashes: listing, creating, applying, dropping.

use gud_git::ops;

use crate::remotes::{remote_out, RemoteOpOutput};
use crate::run::RunningKind;
use crate::Core;

impl Core {
    pub async fn repo_stash_list(&self, path: String) -> Result<Vec<ops::stash::StashEntry>, String> {
        ops::stash::stash_list(self.executor(), std::path::Path::new(&path)).await.map_err(|e| e.to_string())
    }

    pub async fn repo_stash_push(
        &self,
        path: String,
        message: Option<String>,
        untracked: bool,
    ) -> Result<RemoteOpOutput, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let run = ops::stash::stash_push(
            self.executor(),
            std::path::Path::new(&path),
            message.as_deref(),
            untracked,
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_stash_apply(&self, path: String, index: String) -> Result<RemoteOpOutput, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let run = ops::stash::stash_apply(self.executor(), std::path::Path::new(&path), &index)
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_stash_pop(&self, path: String, index: String) -> Result<RemoteOpOutput, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let run = ops::stash::stash_pop(self.executor(), std::path::Path::new(&path), &index)
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_stash_drop(&self, path: String, index: String) -> Result<RemoteOpOutput, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let run = ops::stash::stash_drop(self.executor(), std::path::Path::new(&path), &index)
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }
}
