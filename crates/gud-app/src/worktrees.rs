//! Worktrees, tags, reflog and submodules.

use gud_git::ops;

use crate::remotes::{remote_out, RemoteOpOutput};
use crate::run::RunningKind;
use crate::Core;

/// Normalize a Windows path for comparison (git reports forward slashes;
/// the frontend may send backslashes; case differs by drive letter etc.).
fn norm_path(p: &str) -> String {
    p.replace('\\', "/").to_lowercase()
}

impl Core {
    pub async fn repo_worktree_list(&self, path: String) -> Result<Vec<ops::worktree::WorktreeInfo>, String> {
        ops::worktree::worktree_list(self.executor(), std::path::Path::new(&path))
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn repo_worktree_add(
        &self,
        path: String,
        dir: String,
        branch: Option<String>,
        base: Option<String>,
        detach: bool,
    ) -> Result<RemoteOpOutput, String> {
        let _running = self.runs(RunningKind::Change, &path);
        let dir = dir.trim().to_string();
        if dir.is_empty() {
            return Err("worktree needs a target directory".into());
        }
        // Cheap guard before git's own (clearer message than git's).
        if norm_path(&dir) == norm_path(&path) {
            return Err("that is the repository itself — pick a different directory".into());
        }
        let run = ops::worktree::worktree_add(
            self.executor(),
            std::path::Path::new(&path),
            &dir,
            branch.as_deref(),
            base.as_deref(),
            detach,
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_worktree_remove(
        &self,
        path: String,
        dir: String,
        force: bool,
    ) -> Result<RemoteOpOutput, String> {
        let _running = self.runs(RunningKind::Change, &path);
        if norm_path(dir.trim()) == norm_path(&path) {
            return Err("cannot remove the repository's own worktree".into());
        }
        let run =
            ops::worktree::worktree_remove(self.executor(), std::path::Path::new(&path), dir.trim(), force)
                .await
                .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_worktree_prune(&self, path: String) -> Result<RemoteOpOutput, String> {
        let _running = self.runs(RunningKind::Change, &path);
        let run = ops::worktree::worktree_prune(self.executor(), std::path::Path::new(&path))
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_tags(&self, path: String) -> Result<Vec<ops::tag::TagInfo>, String> {
        ops::tag::tags(self.executor(), std::path::Path::new(&path)).await.map_err(|e| e.to_string())
    }

    pub async fn repo_tag_create(
        &self,
        path: String,
        name: String,
        target: Option<String>,
        message: Option<String>,
        force: bool,
    ) -> Result<RemoteOpOutput, String> {
        let _running = self.runs(RunningKind::Change, &path);
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("tag needs a name".into());
        }
        let run = ops::tag::create_tag(
            &self.author()?,
            std::path::Path::new(&path),
            &name,
            target.as_deref(),
            message.as_deref(),
            force,
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_tag_delete(&self, path: String, name: String) -> Result<RemoteOpOutput, String> {
        let _running = self.runs(RunningKind::Change, &path);
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("tag needs a name".into());
        }
        let run = ops::tag::delete_tag(self.executor(), std::path::Path::new(&path), &name)
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    pub async fn repo_push_tags(
        &self,
        path: String,
        remote: Option<String>,
    ) -> Result<RemoteOpOutput, String> {
        // Whose logins it uses is clear now, not when its turn comes.
        let (core, git) = (self.clone(), self.executor().as_now());
        self.to_the_end(async move {
            let _running = core.runs(RunningKind::Remote, &path);
            let _turn = core.remote_turn(&path).await;
            let run = ops::tag::push_tags(&git, std::path::Path::new(&path), remote.as_deref().unwrap_or(""))
                .await
                .map_err(|e| e.to_string())?;
            Ok(remote_out(run))
        })
        .await
    }

    pub async fn repo_reflog(
        &self,
        path: String,
        target: Option<String>,
    ) -> Result<Vec<ops::reflog::ReflogEntry>, String> {
        ops::reflog::reflog(self.executor(), std::path::Path::new(&path), target.as_deref())
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn repo_submodules(&self, path: String) -> Result<Vec<ops::submodule::SubmoduleInfo>, String> {
        ops::submodule::submodules(self.executor(), std::path::Path::new(&path))
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn repo_submodule_update(
        &self,
        path: String,
        submodule: Option<String>,
        init: bool,
        remote: bool,
        force: bool,
    ) -> Result<RemoteOpOutput, String> {
        let _running = self.runs(RunningKind::Remote, &path);
        let run = ops::submodule::submodule_update(
            self.executor(),
            std::path::Path::new(&path),
            submodule.as_deref(),
            init,
            remote,
            force,
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }
}
