//! Remotes: listing and changing them, fetch, pull and push.

use gud_git::ops;
use serde::Serialize;

use crate::run::RunningKind;
use crate::Core;

/// fetch/pull/push return git's combined output so the UI can show it
/// (remote ops surface in the output pane).
#[derive(Serialize)]
pub struct RemoteOpOutput {
    /// `None` when the process was killed before exiting.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

pub(crate) fn remote_out(run: gud_git::GitRun) -> RemoteOpOutput {
    RemoteOpOutput { code: run.code, stdout: run.stdout, stderr: run.stderr }
}

/// How a look for news ended that nobody asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct BackgroundFetch {
    /// False when another command is talking to the remotes already.
    pub ran: bool,
    /// Something is another now than before it.
    pub has_news: bool,
}

/// How long a background fetch may take, and with it how long a command the
/// user gives meanwhile may have to wait for its turn.
const BACKGROUND_FETCH_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

impl Core {
    pub async fn add_remote(&self, path: String, name: String, url: String) -> Result<(), String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        ops::branch::add_remote(self.executor(), std::path::Path::new(&path), &name, &url)
            .await
            .map(drop)
            .map_err(|e| e.to_string())
    }

    pub async fn set_remote_url(&self, path: String, name: String, url: String) -> Result<(), String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        ops::branch::set_remote_url(self.executor(), std::path::Path::new(&path), &name, &url)
            .await
            .map(drop)
            .map_err(|e| e.to_string())
    }

    pub async fn remove_remote(&self, path: String, name: String) -> Result<(), String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        ops::branch::remove_remote(self.executor(), std::path::Path::new(&path), &name)
            .await
            .map(drop)
            .map_err(|e| e.to_string())
    }

    pub async fn fetch_remote(&self, path: String, remote: Option<String>) -> Result<RemoteOpOutput, String> {
        // Whose logins it uses is clear now, not when its turn comes.
        let (core, git) = (self.clone(), self.executor().as_now());
        self.to_the_end(async move {
            let _running = core.begin(RunningKind::Remote, &path)?;
            let _turn = core.remote_turn(&path).await;
            let run = ops::branch::fetch(&git, std::path::Path::new(&path), remote.as_deref().unwrap_or(""))
                .await
                .map_err(|e| e.to_string())?;
            Ok(remote_out(run))
        })
        .await
    }

    /// Fetches all remotes without ever asking for a password.
    pub async fn fetch_in_background(&self, path: String) -> Result<BackgroundFetch, String> {
        // Whose logins it uses is clear now, not when its turn comes.
        let (core, git) = (self.clone(), self.executor().as_now());
        self.to_the_end(async move {
            let Ok(_turn) = core.remote_turns(&path).try_lock_owned() else {
                return Ok(BackgroundFetch { ran: false, has_news: false });
            };
            let _running = core.begin(RunningKind::BackgroundFetch, &path)?;
            let repo = std::path::Path::new(&path);
            let has_news = ops::branch::fetch_quietly(&git, repo, BACKGROUND_FETCH_LIMIT)
                .await
                .map_err(|e| e.to_string())?;
            Ok(BackgroundFetch { ran: true, has_news })
        })
        .await
    }

    pub async fn pull_repo(&self, path: String) -> Result<RemoteOpOutput, String> {
        // Whose logins it uses is clear now, not when its turn comes.
        let (core, git) = (self.clone(), self.executor().as_now());
        self.to_the_end(async move {
            let _running = core.begin(RunningKind::Remote, &path)?;
            let _turn = core.remote_turn(&path).await;
            let run =
                ops::branch::pull(&git, std::path::Path::new(&path)).await.map_err(|e| e.to_string())?;
            Ok(remote_out(run))
        })
        .await
    }

    pub async fn push_repo(
        &self,
        path: String,
        remote: Option<String>,
        branch: Option<String>,
        set_upstream: Option<bool>,
    ) -> Result<RemoteOpOutput, String> {
        // Whose logins it uses is clear now, not when its turn comes.
        let (core, git) = (self.clone(), self.executor().as_now());
        self.to_the_end(async move {
            let _running = core.begin(RunningKind::Remote, &path)?;
            let _turn = core.remote_turn(&path).await;
            let run = ops::branch::push(
                &git,
                std::path::Path::new(&path),
                remote.as_deref().unwrap_or(""),
                branch.as_deref().unwrap_or(""),
                set_upstream.unwrap_or(false),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(remote_out(run))
        })
        .await
    }

    /// `git push <remote> HEAD:refs/heads/<branch>` — push the checked-out
    /// commit onto a remote branch of any name (branch-drag "Push X to
    /// origin/Y").
    pub async fn repo_push_head_to(
        &self,
        path: String,
        remote: String,
        branch: String,
    ) -> Result<RemoteOpOutput, String> {
        // Whose logins it uses is clear now, not when its turn comes.
        let (core, git) = (self.clone(), self.executor().as_now());
        self.to_the_end(async move {
            let _running = core.begin(RunningKind::Remote, &path)?;
            let _turn = core.remote_turn(&path).await;
            let run = ops::branch::push_head_to(&git, std::path::Path::new(&path), &remote, &branch)
                .await
                .map_err(|e| e.to_string())?;
            Ok(remote_out(run))
        })
        .await
    }
}
