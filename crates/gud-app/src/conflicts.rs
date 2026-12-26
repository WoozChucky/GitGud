//! Files in conflict and how they are resolved.

use gud_git::{ops, GitError};

use crate::account::OTHER_CONFLICT;
use crate::run::RunningKind;
use crate::Core;

impl Core {
    /// Unmerged files with stage presence + worktree content (rebase, merge
    /// and cherry-pick conflicts alike).
    pub async fn repo_conflicts(&self, path: String) -> Result<Vec<ops::ConflictFile>, String> {
        ops::conflict_files(self.executor(), std::path::Path::new(&path)).await.map_err(|e| e.to_string())
    }

    /// One of these files as text to be solved, with the names of its sides, or
    /// why there are only whole sides to take. With `start_again`, Git divides it
    /// anew whatever is in the folder. Changes nothing.
    pub async fn repo_to_merge(
        &self,
        path: String,
        file: String,
        start_again: bool,
    ) -> Result<ops::MergeText, String> {
        let exec = self.executor().for_reading();
        ops::to_merge(&exec, std::path::Path::new(&path), &file, start_again).await.map_err(|e| e.to_string())
    }

    /// Apply a conflict resolution to one file and stage it, clearing the
    /// unmerged state. `strategy`: ours | theirs | manual (with `content`) |
    /// keep (with `content` too, but nothing is staged and the conflict stays) |
    /// delete | accept (stage the worktree content as-is — the merge tool already
    /// wrote the resolution there). A non-zero git exit (e.g. "no ours side") is
    /// surfaced as Err. With `stages`, those of the conflict that was solved,
    /// nothing is done to another one: that is [`OTHER_CONFLICT`].
    pub async fn repo_resolve_conflict(
        &self,
        path: String,
        file: String,
        strategy: String,
        content: Option<String>,
        stages: Option<ops::Stages>,
    ) -> Result<(), String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let strategy = match strategy.as_str() {
            "ours" => ops::ResolveStrategy::Ours,
            "theirs" => ops::ResolveStrategy::Theirs,
            "manual" => ops::ResolveStrategy::Manual(content.ok_or("manual strategy needs content")?),
            "keep" => ops::ResolveStrategy::Keep(content.ok_or("keep strategy needs content")?),
            "delete" => ops::ResolveStrategy::Delete,
            "accept" => ops::ResolveStrategy::Accept,
            other => return Err(format!("unknown resolve strategy: {other}")),
        };
        let repo = std::path::Path::new(&path);
        let run = match &stages {
            Some(stages) => ops::resolve_this_conflict(self.executor(), repo, &file, strategy, stages).await,
            None => ops::resolve_conflict(self.executor(), repo, &file, strategy).await,
        };
        let run = run.map_err(told)?;
        if run.code != Some(0) {
            return Err(GitError::Failed { code: run.code, stderr: run.stderr }.to_string());
        }
        Ok(())
    }

    /// The files that were in conflict and are solved, but in no commit yet,
    /// whoever has solved them.
    pub async fn repo_solved(&self, path: String) -> Result<Vec<ops::SolvedFile>, String> {
        let exec = self.executor().for_reading();
        ops::solved_files(&exec, std::path::Path::new(&path)).await.map_err(|e| e.to_string())
    }

    /// Stages what somebody has solved of these files, all at once, and says why
    /// the others were left out.
    pub async fn repo_mark_solved(
        &self,
        path: String,
        files: Vec<(String, ops::Stages)>,
    ) -> Result<ops::Marked, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        ops::mark_solved(self.executor(), std::path::Path::new(&path), &files).await.map_err(told)
    }

    /// Makes the conflict with these versions again. What was there instead is kept
    /// in a copy before; when it is too large for one, that is the answer, and only
    /// `even_if_lost` goes on without.
    pub async fn repo_undo_solved(
        &self,
        path: String,
        file: String,
        stages: ops::Stages,
        even_if_lost: bool,
    ) -> Result<ops::Undone, String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let repo = std::path::Path::new(&path);
        ops::undo_solved(self.executor(), repo, &file, &stages, even_if_lost).await.map_err(told)
    }
}

fn told(error: GitError) -> String {
    match error {
        GitError::OtherConflict => OTHER_CONFLICT.into(),
        error => error.to_string(),
    }
}
