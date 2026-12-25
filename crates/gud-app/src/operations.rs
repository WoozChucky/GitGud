//! Rebase, cherry-pick, reset, revert and merge.

use gud_git::ops::{self, StoppedKind};
use gud_git::GitError;

use crate::remotes::{remote_out, RemoteOpOutput};
use crate::run::RunningKind;
use crate::Core;

impl Core {
    /// `git rebase -i <base>`; the todo editor modal appears via the
    /// `gud-seqeditor` helper. A conflict stop exits non-zero and stays in
    /// progress — inspect with `repo_overview`, then resolve + continue
    /// or abort.
    pub async fn repo_rebase_start(&self, path: String, base: String) -> Result<RemoteOpOutput, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let run = ops::rebase::rebase_start(&self.author()?, std::path::Path::new(&path), &base)
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    /// Plain `git rebase <base>` (the branch-drag menu's "Rebase X onto Y");
    /// `repo_rebase_start` is the interactive twin. A conflict stop arrives as
    /// Ok with a non-zero code, like the other stops.
    pub async fn repo_rebase_onto(&self, path: String, base: String) -> Result<RemoteOpOutput, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let run = ops::rebase::rebase_plain(&self.author()?, std::path::Path::new(&path), &base)
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_rebase_continue(&self, path: String) -> Result<RemoteOpOutput, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let run = ops::rebase::rebase_continue(&self.author()?, std::path::Path::new(&path))
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_rebase_abort(&self, path: String) -> Result<RemoteOpOutput, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let ended = ops::rebase::rebase_abort(self.executor(), std::path::Path::new(&path)).await;
        noted(ended)
    }

    /// `git cherry-pick <oid>...`. A conflict stop exits non-zero and stays in
    /// progress — inspect `repo_overview`, resolve with the conflict
    /// resolver (operation-agnostic, serves cherry-pick), then continue/abort.
    /// Merge commits need `-m N` (out of scope; git's error surfaces).
    pub async fn repo_cherry_pick(&self, path: String, oids: Vec<String>) -> Result<RemoteOpOutput, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let refs: Vec<&str> = oids.iter().map(String::as_str).collect();
        let run = ops::cherry::cherry_pick(&self.author()?, std::path::Path::new(&path), &refs)
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_cherry_pick_continue(&self, path: String) -> Result<RemoteOpOutput, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let run = ops::cherry::cherry_pick_continue(&self.author()?, std::path::Path::new(&path))
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_cherry_pick_abort(&self, path: String) -> Result<RemoteOpOutput, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let ended = ops::cherry::cherry_pick_abort(self.executor(), std::path::Path::new(&path)).await;
        noted(ended)
    }

    // Commit context menu: reset + revert. Reset moves
    // HEAD in one of git's three modes; revert writes a
    // reversing commit (`--no-edit`, so no editor blocks the menu action). A
    // revert conflict stop behaves like the cherry-pick stop: non-zero exit,
    // state kept, the operation-agnostic resolver serves it.

    pub async fn repo_reset(&self, path: String, oid: String, mode: String) -> Result<(), String> {
        let _running = self.begin(RunningKind::Change, &path)?;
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
        let _running = self.begin(RunningKind::Change, &path)?;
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
        let _running = self.begin(RunningKind::Change, &path)?;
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

    // A merge, revert, cherry-pick or rebase that waits: what it is, and how it
    // goes on or ends. `kind` is what the user saw. When something else waits by
    // now, nothing is done.

    pub async fn repo_stopped(&self, path: String) -> Result<Option<ops::Stopped>, String> {
        let exec = self.executor().for_reading();
        ops::stopped(&exec, std::path::Path::new(&path)).await.map_err(|e| e.to_string())
    }

    /// Commits with the message that Git has prepared. Without an editor, except
    /// in a rebase.
    pub async fn repo_stopped_continue(
        &self,
        path: String,
        kind: StoppedKind,
    ) -> Result<RemoteOpOutput, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let run = ops::stopped::go_on(&self.author()?, std::path::Path::new(&path), kind).await;
        Ok(remote_out(run.map_err(|e| e.to_string())?))
    }

    /// What would go with aborting or skipping, to be named in the question.
    pub async fn repo_stopped_loses(
        &self,
        path: String,
        kind: StoppedKind,
        how: ops::How,
    ) -> Result<ops::Losses, String> {
        let exec = self.executor();
        ops::ending::loses(exec, std::path::Path::new(&path), kind, how).await.map_err(|e| e.to_string())
    }

    /// Leaves out a revert or cherry-pick, such as one that became empty.
    /// `agreed` is `seen` of the losses that the user was shown: when they are
    /// others by now, that is an error and nothing is done.
    pub async fn repo_stopped_skip(
        &self,
        path: String,
        kind: StoppedKind,
        agreed: Option<String>,
    ) -> Result<RemoteOpOutput, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let repo = std::path::Path::new(&path);
        noted(ops::ending::skip(&self.author()?, repo, kind, agreed.as_deref()).await)
    }

    /// Goes back to before it began. `agreed` as in
    /// [`repo_stopped_skip`](Self::repo_stopped_skip).
    pub async fn repo_stopped_abort(
        &self,
        path: String,
        kind: StoppedKind,
        agreed: Option<String>,
    ) -> Result<RemoteOpOutput, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let repo = std::path::Path::new(&path);
        noted(ops::ending::abort(self.executor(), repo, kind, agreed.as_deref()).await)
    }

    /// The copies of work that was in no commit when something was ended.
    pub async fn repo_kept(&self, path: String) -> Result<Vec<ops::Kept>, String> {
        let exec = self.executor().for_reading();
        ops::kept::kept(&exec, std::path::Path::new(&path)).await.map_err(|e| e.to_string())
    }

    /// Removes one of them, for example because of a password in it.
    pub async fn repo_kept_delete(&self, path: String, id: String) -> Result<(), String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        ops::kept::delete(self.executor(), std::path::Path::new(&path), &id).await.map_err(|e| e.to_string())
    }

    /// Writes one of them into a new or empty folder, and names its commits by a
    /// new branch. Nothing else is changed. `to` is a full path.
    pub async fn repo_kept_bring_back(
        &self,
        path: String,
        id: String,
        to: String,
    ) -> Result<ops::BroughtBack, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let [repo, to] = [&path, &to].map(std::path::Path::new);
        ops::kept::bring_back(self.executor(), repo, &id, to).await.map_err(|e| e.to_string())
    }
}

/// Without GitGud the copy has to be found too, so the way is in the log.
fn noted(ended: Result<ops::Ended, GitError>) -> Result<RemoteOpOutput, String> {
    let ops::Ended { run, kept } = ended.map_err(|e| e.to_string())?;
    if let Some(id) = kept {
        // No path: these notes are added to bug reports.
        crate::problems::note(&format!(
            "not a problem: before something was ended, the work that is in no commit was copied. To get \
             it, in the repository: {}",
            ops::kept::way_back(&id).replace('\n', " and then: ")
        ));
    }
    Ok(remote_out(run))
}
