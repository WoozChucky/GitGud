use std::path::Path;

async fn git(repo: &Path, args: &[&str]) -> String {
    let output = tokio::process::Command::new("git").args(args).current_dir(repo).output().await.unwrap();
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[tokio::test]
async fn untracked_preview_is_read_only_and_limited_to_untracked_files() {
    let temp = tempfile::TempDir::new().unwrap();
    let repo = temp.path();
    git(repo, &["init", "-q", "-b", "main"]).await;
    git(repo, &["config", "user.name", "Test"]).await;
    git(repo, &["config", "user.email", "test@example.invalid"]).await;
    std::fs::write(repo.join("tracked.txt"), "tracked\n").unwrap();
    git(repo, &["add", "tracked.txt"]).await;
    git(repo, &["-c", "commit.gpgsign=false", "commit", "-qm", "initial"]).await;
    std::fs::write(repo.join("new file.txt"), "first\nsecond\n").unwrap();
    std::fs::write(repo.join("binary.dat"), [0, 1, 2, 3]).unwrap();
    let before = git(repo, &["status", "--porcelain=v2"]).await;
    let exec = gud_git::GitExecutor::system();
    let text = gud_git::ops::diff::untracked_diff_text(&exec, repo, "new file.txt").await.unwrap();
    let diff = gud_git::parse_file_diff(&text);
    assert!(!diff.binary);
    assert_eq!(diff.hunks.len(), 1);
    assert!(diff.hunks[0].lines.iter().any(|line| line == "+first"));
    let binary = gud_git::ops::diff::untracked_diff_text(&exec, repo, "binary.dat").await.unwrap();
    assert!(gud_git::parse_file_diff(&binary).binary);
    assert!(gud_git::ops::diff::untracked_diff_text(&exec, repo, "tracked.txt").await.is_err());
    assert!(gud_git::ops::diff::untracked_diff_text(&exec, repo, "../outside").await.is_err());
    assert_eq!(before, git(repo, &["status", "--porcelain=v2"]).await);
}
