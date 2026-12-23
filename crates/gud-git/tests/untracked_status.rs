use std::path::Path;

use gud_git::ops::{stage, status, StatusEntry};
use gud_git::GitExecutor;

async fn git(repo: &Path, args: &[&str]) {
    let output = tokio::process::Command::new("git").args(args).current_dir(repo).output().await.unwrap();
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
}

#[tokio::test]
async fn untracked_directories_are_listed_as_individual_files() {
    let temp = tempfile::TempDir::new().unwrap();
    let repo = temp.path();
    git(repo, &["init", "-q", "-b", "main"]).await;
    // Explicit enumeration must work even when the user's Git config hides untracked files.
    git(repo, &["config", "status.showUntrackedFiles", "no"]).await;
    std::fs::create_dir_all(repo.join("new dir/nested")).unwrap();
    std::fs::write(repo.join(".gitignore"), "*.ignored\n").unwrap();
    std::fs::write(repo.join("new dir/one.txt"), "one\n").unwrap();
    std::fs::write(repo.join("new dir/nested/two.txt"), "two\n").unwrap();
    std::fs::write(repo.join("new dir/skip.ignored"), "ignored\n").unwrap();
    git(repo, &["add", ".gitignore"]).await;

    let exec = GitExecutor::system();
    let report = status(&exec, repo).await.unwrap();
    let paths: Vec<&str> = report
        .entries
        .iter()
        .filter_map(|entry| match entry {
            StatusEntry::Untracked { path } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(paths, ["new dir/nested/two.txt", "new dir/one.txt"]);

    stage(&exec, repo, &["new dir/one.txt".to_string()]).await.unwrap();
    let report = status(&exec, repo).await.unwrap();
    assert!(report.entries.iter().any(|entry| matches!(entry, StatusEntry::Modified { xy, path } if xy.starts_with('A') && path == "new dir/one.txt")));
    assert!(report
        .entries
        .iter()
        .any(|entry| matches!(entry, StatusEntry::Untracked { path } if path == "new dir/nested/two.txt")));
}
