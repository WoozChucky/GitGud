//! Differences as text and in hunks, and staging single hunks.

use gud_git::ops;
use serde::Serialize;

use crate::run::RunningKind;
use crate::Core;

/// Structured diff for the Changes tab (Phase 6 part 6a):
/// hunks with per-hunk stage/unstage buttons. `unstaged` | `staged`
/// only — hunk staging is a worktree/index operation.
#[derive(Serialize)]
pub struct HunkView {
    pub header: String,
    pub lines: Vec<String>,
}

#[derive(Serialize)]
pub struct HunkDiffView {
    pub binary: bool,
    pub hunks: Vec<HunkView>,
}

/// Both sides of a picture in Base64; `None` where it is not there.
#[derive(Serialize)]
pub struct ImageSidesView {
    pub old: Option<String>,
    pub new: Option<String>,
}

// Reject a stale hunk selection instead of applying a different hunk that
// inherited its index after a worktree/index change.
fn displayed_hunk_patch(
    diff: &gud_git::FileDiff,
    index: usize,
    expected_header: Option<&str>,
    expected_lines: Option<&[String]>,
) -> Result<String, String> {
    let hunk = diff.hunks.get(index).ok_or_else(|| "The diff changed; refresh and try again.".to_string())?;
    if expected_header.is_some_and(|header| header != hunk.header)
        || expected_lines.is_some_and(|lines| lines != hunk.lines)
    {
        return Err("The diff changed; refresh and try again.".into());
    }
    gud_git::patch_for_hunk(diff, index).ok_or_else(|| "The selected hunk is unavailable.".to_string())
}

impl Core {
    pub async fn repo_diff(
        &self,
        path: String,
        // `unstaged` | `staged` | `commit:<oid>`
        target: String,
        file: Option<String>,
    ) -> Result<String, String> {
        let (exec, repo) = (self.executor().for_reading(), std::path::Path::new(&path));
        let target = match target.strip_prefix("commit:") {
            Some(oid) => gud_git::DiffTarget::Commit(oid),
            None if target == "staged" => gud_git::DiffTarget::Staged,
            None if target == "unstaged" => gud_git::DiffTarget::Unstaged,
            _ => return Err(format!("bad diff target: {target}")),
        };
        gud_git::diff_text(&exec, repo, target, file.as_deref()).await.map_err(|e| e.to_string())
    }

    pub async fn repo_diff_hunks(
        &self,
        path: String,
        target: String,
        file: String,
    ) -> Result<HunkDiffView, String> {
        let (exec, repo) = (self.executor().for_reading(), std::path::Path::new(&path));
        let text = match target.as_str() {
            "staged" => gud_git::diff_text(&exec, repo, gud_git::DiffTarget::Staged, Some(&file)).await,
            "unstaged" => gud_git::diff_text(&exec, repo, gud_git::DiffTarget::Unstaged, Some(&file)).await,
            "untracked" => gud_git::ops::diff::untracked_diff_text(&exec, repo, &file).await,
            _ => return Err(format!("bad diff target for hunk view: {target}")),
        }
        .map_err(|e| e.to_string())?;
        let diff = gud_git::parse_file_diff(&text);
        Ok(HunkDiffView {
            binary: diff.binary,
            hunks: diff
                .hunks
                .iter()
                .map(|h| HunkView { header: h.header.clone(), lines: h.lines.clone() })
                .collect(),
        })
    }

    /// Whole texts of a changed file, which its diff is coloured from.
    pub async fn working_file_sides(
        &self,
        path: String,
        file: String,
        staged: bool,
    ) -> Result<gud_git::CommitFileSides, String> {
        let (exec, repo) = (self.executor().for_reading(), std::path::Path::new(&path));
        gud_git::working_file_sides(&exec, repo, staged, &file).await.map_err(|e| e.to_string())
    }

    /// Both sides of a change to a picture, as bytes. `target` is
    /// `commit:<oid>` | `staged` | `unstaged` | `untracked`.
    pub async fn image_sides(
        &self,
        path: String,
        target: String,
        file: String,
    ) -> Result<gud_git::ImageSides, String> {
        let (exec, repo) = (self.executor().for_reading(), std::path::Path::new(&path));
        let from = match target.strip_prefix("commit:") {
            Some(oid) => gud_git::ImageFrom::Commit(oid),
            None if target == "staged" => gud_git::ImageFrom::Staged,
            None if target == "unstaged" || target == "untracked" => gud_git::ImageFrom::Unstaged,
            _ => return Err(format!("bad image target: {target}")),
        };
        gud_git::image_sides(&exec, repo, from, &file).await.map_err(|e| e.to_string())
    }

    /// [`Self::image_sides`] in Base64, for the web interface.
    pub async fn repo_image_sides(
        &self,
        path: String,
        target: String,
        file: String,
    ) -> Result<ImageSidesView, String> {
        use base64::Engine as _;
        let sides = self.image_sides(path, target, file).await?;
        let code =
            |side: Option<Vec<u8>>| side.map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes));
        Ok(ImageSidesView { old: code(sides.old), new: code(sides.new) })
    }

    pub async fn stage_hunk(
        &self,
        path: String,
        file: String,
        hunk_index: usize,
        expected_header: Option<String>,
        expected_lines: Option<Vec<String>>,
    ) -> Result<(), String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let repo = std::path::Path::new(&path);
        // Re-fetch so the index addresses the CURRENT diff (same
        // model as `git add -p` re-running after each answer).
        let text = gud_git::diff_text(self.executor(), repo, gud_git::DiffTarget::Unstaged, Some(&file))
            .await
            .map_err(|e| e.to_string())?;
        let diff = gud_git::parse_file_diff(&text);
        let patch =
            displayed_hunk_patch(&diff, hunk_index, expected_header.as_deref(), expected_lines.as_deref())?;
        ops::staging::stage_hunk(self.executor(), repo, &patch).await.map_err(|e| e.to_string())
    }

    pub async fn unstage_hunk(
        &self,
        path: String,
        file: String,
        hunk_index: usize,
        expected_header: Option<String>,
        expected_lines: Option<Vec<String>>,
    ) -> Result<(), String> {
        let _running = self.begin(RunningKind::Change, &path)?;
        let repo = std::path::Path::new(&path);
        let text = gud_git::diff_text(self.executor(), repo, gud_git::DiffTarget::Staged, Some(&file))
            .await
            .map_err(|e| e.to_string())?;
        let diff = gud_git::parse_file_diff(&text);
        let patch =
            displayed_hunk_patch(&diff, hunk_index, expected_header.as_deref(), expected_lines.as_deref())?;
        ops::staging::unstage_hunk(self.executor(), repo, &patch).await.map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_changed_or_renumbered_hunks() {
        let diff = gud_git::parse_file_diff("diff --git a/a b/a\n@@ -1 +1 @@\n-old\n+new\n");
        let hunk = &diff.hunks[0];
        assert!(displayed_hunk_patch(&diff, 0, Some(&hunk.header), Some(&hunk.lines)).is_ok());
        assert!(displayed_hunk_patch(&diff, 0, Some("@@ -2 +2 @@"), Some(&hunk.lines)).is_err());
        assert!(displayed_hunk_patch(&diff, 0, Some(&hunk.header), Some(&["+other".into()])).is_err());
        assert!(displayed_hunk_patch(&diff, 1, Some(&hunk.header), Some(&hunk.lines)).is_err());
    }
}
