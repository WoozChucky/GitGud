//! Rebase, cherry-pick, reset, revert and merge.

use gud_git::ops;

use crate::remotes::{remote_out, RemoteOpOutput};
use crate::run::RunningKind;
use crate::Core;

impl Core {
    /// `git rebase -i <base>`; the todo editor modal appears via the
    /// `gud-seqeditor` helper. A conflict stop exits non-zero and stays in
    /// progress — inspect with `repo_rebase_status`, then resolve + continue
    /// or abort.
    pub async fn repo_rebase_start(&self, path: String, base: String) -> Result<RemoteOpOutput, String> {
        let _running = self.runs(RunningKind::Change, &path);
        let run = ops::rebase::rebase_start(&self.author()?, std::path::Path::new(&path), &base)
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    /// Plain `git rebase <base>` (the branch-drag menu's "Rebase X onto Y");
    /// `repo_rebase_start` is the interactive twin. A conflict stop arrives as
    /// Ok with a non-zero code, like the other stops.
    pub async fn repo_rebase_onto(&self, path: String, base: String) -> Result<RemoteOpOutput, String> {
        let _running = self.runs(RunningKind::Change, &path);
        let run = ops::rebase::rebase_plain(&self.author()?, std::path::Path::new(&path), &base)
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_rebase_status(&self, path: String) -> Result<ops::rebase::RebaseStatus, String> {
        ops::rebase::rebase_status(self.executor(), std::path::Path::new(&path))
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn repo_rebase_continue(&self, path: String) -> Result<RemoteOpOutput, String> {
        let _running = self.runs(RunningKind::Change, &path);
        let run = ops::rebase::rebase_continue(&self.author()?, std::path::Path::new(&path))
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_rebase_abort(&self, path: String) -> Result<RemoteOpOutput, String> {
        let _running = self.runs(RunningKind::Change, &path);
        let run = ops::rebase::rebase_abort(self.executor(), std::path::Path::new(&path))
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    /// `git cherry-pick <oid>...`. A conflict stop exits non-zero and stays in
    /// progress — inspect `repo_cherry_pick_status`, resolve with the conflict
    /// resolver (operation-agnostic, serves cherry-pick), then continue/abort.
    /// Merge commits need `-m N` (out of scope; git's error surfaces).
    pub async fn repo_cherry_pick(&self, path: String, oids: Vec<String>) -> Result<RemoteOpOutput, String> {
        let _running = self.runs(RunningKind::Change, &path);
        let refs: Vec<&str> = oids.iter().map(String::as_str).collect();
        let run = ops::cherry::cherry_pick(&self.author()?, std::path::Path::new(&path), &refs)
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_cherry_pick_status(
        &self,
        path: String,
    ) -> Result<ops::cherry::CherryPickStatus, String> {
        ops::cherry::cherry_pick_status(self.executor(), std::path::Path::new(&path))
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn repo_cherry_pick_continue(&self, path: String) -> Result<RemoteOpOutput, String> {
        let _running = self.runs(RunningKind::Change, &path);
        let run = ops::cherry::cherry_pick_continue(&self.author()?, std::path::Path::new(&path))
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_cherry_pick_abort(&self, path: String) -> Result<RemoteOpOutput, String> {
        let _running = self.runs(RunningKind::Change, &path);
        let run = ops::cherry::cherry_pick_abort(self.executor(), std::path::Path::new(&path))
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    // Commit context menu: reset + revert. Reset moves
    // HEAD in one of git's three modes; revert writes a
    // reversing commit (`--no-edit`, so no editor blocks the menu action). A
    // revert conflict stop behaves like the cherry-pick stop: non-zero exit,
    // state kept, the operation-agnostic resolver serves it.

    pub async fn repo_reset(&self, path: String, oid: String, mode: String) -> Result<(), String> {
        let _running = self.runs(RunningKind::Change, &path);
        ops::history::reset_to(self.executor(), std::path::Path::new(&path), &oid, &mode)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub async fn repo_revert(
        &self,
        path: String,
        oid: String,
        mainline: Option<u32>,
    ) -> Result<RemoteOpOutput, String> {
        let _running = self.runs(RunningKind::Change, &path);
        let run = ops::history::revert_commit(&self.author()?, std::path::Path::new(&path), &oid, mainline)
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_merge(
        &self,
        path: String,
        oid: String,
        ff_only: Option<bool>,
    ) -> Result<RemoteOpOutput, String> {
        let _running = self.runs(RunningKind::Change, &path);
        let run = ops::history::merge_commit(
            &self.author()?,
            std::path::Path::new(&path),
            &oid,
            ff_only.unwrap_or(false),
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }
}
