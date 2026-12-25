//! Staging, committing, and what one commit holds.

use std::future::Future;

use gud_git::{ops, GitExecutor};
use md5::{Digest as _, Md5};

use crate::remotes::{remote_out, RemoteOpOutput};
use crate::run::RunningKind;
use crate::Core;

/// Gravatar URL for a commit author (Phase 7d): MD5 of the
/// trimmed, lowercased email — the Gravatar spec's identifier. `d=404` keeps
/// unregistered authors image-less (the graph keeps its lane node); `s=40`
/// covers the ~22px node at 2x. Empty/whitespace email → empty string (the
/// frontend draws the plain lane node).
pub fn gravatar_url(email: String) -> String {
    let email = email.trim().to_lowercase();
    if email.is_empty() {
        return String::new();
    }
    let digest = Md5::digest(email.as_bytes());
    let mut hex = String::with_capacity(32);
    for b in digest.iter() {
        hex.push_str(&format!("{b:02x}"));
    }
    format!("https://www.gravatar.com/avatar/{hex}?d=404&s=40")
}

impl Core {
    /// The picture that [`gravatar_url`] leads to, as it comes: PNG, JPEG, GIF
    /// or WebP. None when the author has none.
    pub async fn avatar(&self, email: String) -> Result<Option<Vec<u8>>, String> {
        let url = gravatar_url(email);
        if url.is_empty() {
            return Ok(None);
        }
        gud_integrations::pictures::picture(&url).await.map_err(|e| e.to_string())
    }

    /// The picture of a user of a host, from where the host says it is. None
    /// when there is none, or when that is no place in the web.
    pub async fn picture(&self, address: String) -> Result<Option<Vec<u8>>, String> {
        if !address.starts_with("https://") && !address.starts_with("http://") {
            return Ok(None);
        }
        gud_integrations::pictures::picture(&address).await.map_err(|e| e.to_string())
    }

    pub async fn stage_files(&self, path: String, paths: Vec<String>) -> Result<(), String> {
        let _running = self.runs(RunningKind::Change, &path);
        ops::staging::stage(self.executor(), std::path::Path::new(&path), &paths)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub async fn unstage_files(&self, path: String, paths: Vec<String>) -> Result<(), String> {
        let _running = self.runs(RunningKind::Change, &path);
        ops::staging::unstage(self.executor(), std::path::Path::new(&path), &paths)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Throw away unstaged changes: `tracked` files are restored, `untracked`
    /// ones deleted.
    pub async fn discard_files(
        &self,
        path: String,
        tracked: Vec<String>,
        untracked: Vec<String>,
    ) -> Result<(), String> {
        let _running = self.runs(RunningKind::Change, &path);
        ops::discard(self.executor(), std::path::Path::new(&path), &tracked, &untracked)
            .await
            .map_err(|e| e.to_string())
    }

    /// `git apply <file>` onto the working tree (sidebar branch menu's
    /// "Apply patch…"); git's combined output goes to the UI.
    pub async fn apply_patch(&self, path: String, patch_path: String) -> Result<RemoteOpOutput, String> {
        let _running = self.runs(RunningKind::Change, &path);
        let run = ops::staging::apply_patch_file(self.executor(), std::path::Path::new(&path), &patch_path)
            .await
            .map_err(|e| e.to_string())?;
        Ok(remote_out(run))
    }

    /// Under the name of the profile that is active when this is called, also
    /// when another one is chosen before Git begins.
    pub fn commit(
        &self,
        path: String,
        message: String,
        amend: Option<bool>,
        sign_off: Option<bool>,
        message_only: Option<bool>,
        expected_head: Option<String>,
    ) -> impl Future<Output = Result<(), String>> + Send + use<> {
        let (core, author) = (self.clone(), self.author().map(GitExecutor::as_now));
        async move {
            let _running = core.runs(RunningKind::Change, &path);
            let opts = ops::CommitOptions {
                amend: amend.unwrap_or(false),
                sign_off: sign_off.unwrap_or(false),
                allow_empty: false,
                message_only: message_only.unwrap_or(false),
                expected_head,
            };
            ops::staging::commit(&author?, std::path::Path::new(&path), &message, &opts)
                .await
                .map_err(|e| e.to_string())?;
            Ok(())
        }
    }

    /// Files a commit touched, using first-parent semantics for merges.
    pub async fn commit_files(&self, path: String, oid: String) -> Result<Vec<String>, String> {
        let repo = std::path::Path::new(&path);
        gud_git::commit_file_list(self.executor(), repo, &oid).await.map_err(|e| e.to_string())
    }

    /// Both sides of a commit's change to one file, for the Monaco diff view.
    pub async fn commit_file_sides(
        &self,
        path: String,
        oid: String,
        file: String,
    ) -> Result<gud_git::CommitFileSides, String> {
        let (exec, repo) = (self.executor().for_reading(), std::path::Path::new(&path));
        gud_git::commit_file_sides(&exec, repo, &oid, &file).await.map_err(|e| e.to_string())
    }

    /// Full raw commit message (subject, body and trailers).
    pub async fn commit_message(&self, path: String, oid: String) -> Result<String, String> {
        let repo = std::path::Path::new(&path);
        gud_git::commit_message(self.executor(), repo, &oid).await.map_err(|e| e.to_string())
    }

    /// Per-file statuses for the commit-detail summary.
    pub async fn commit_file_statuses(
        &self,
        path: String,
        oid: String,
    ) -> Result<Vec<gud_git::CommitFileStatus>, String> {
        let repo = std::path::Path::new(&path);
        gud_git::commit_file_statuses(self.executor(), repo, &oid).await.map_err(|e| e.to_string())
    }

    /// Per-line blame for one file at one revision (lossy-decoded).
    pub async fn repo_blame(
        &self,
        path: String,
        oid: String,
        file: String,
    ) -> Result<Vec<gud_git::BlameLine>, String> {
        let (exec, repo) = (self.executor().for_reading(), std::path::Path::new(&path));
        gud_git::blame_file(&exec, repo, &oid, &file).await.map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Known MD5 vector: md5("test") is the canonical Gravatar
    /// test hash.
    #[test]
    fn gravatar_url_known_vector() {
        assert_eq!(
            gravatar_url("test".to_string()),
            "https://www.gravatar.com/avatar/098f6bcd4621d373cade4e832627b4f6?d=404&s=40"
        );
    }

    #[test]
    fn gravatar_url_normalizes_and_rejects_empty() {
        // Gravatar spec: hash the trimmed, lowercased email — so case and
        // surrounding whitespace never split one identity into two URLs.
        assert_eq!(
            gravatar_url("  Test@Example.COM  ".to_string()),
            gravatar_url("test@example.com".to_string())
        );
        assert_eq!(gravatar_url("".to_string()), "");
        assert_eq!(gravatar_url("   ".to_string()), "");
    }
}
