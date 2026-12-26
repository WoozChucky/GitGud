//! Hunk-level staging tests (Phase 6 part 6a). Fixtures cover
//! stage/unstage of a middle hunk of three, sequential staging, new-file
//! and deletion unstage (probe-verified `/dev/null` headers), the binary
//! diff shape, and the stale-patch failure mode.

use std::path::{Path, PathBuf};

use tempfile::TempDir;

/// Raw git for fixtures + assertions (asserts success, returns stdout).
async fn git(dir: &Path, args: &[&str]) -> String {
    let out =
        tokio::process::Command::new("git").args(args).current_dir(dir).output().await.expect("spawn git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Init + config a fresh repo with one commit. LF everywhere + autocrlf
/// off: hunk patches are byte-exact.
async fn init_repo(tmp: &TempDir) -> PathBuf {
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    git(&repo, &["config", "user.name", "Test Author"]).await;
    git(&repo, &["config", "user.email", "author@test.invalid"]).await;
    git(&repo, &["config", "commit.gpgsign", "false"]).await;
    git(&repo, &["config", "core.autocrlf", "false"]).await;
    repo
}

/// 30-line LF file ("line1\n…line30\n").
fn base_text() -> String {
    let mut s = String::new();
    for i in 1..=30 {
        s.push_str(&format!("line{i}\n"));
    }
    s
}

/// Repo with one committed 30-line file, then three well-separated
/// worktree edits (lines 5, 15, 25 -> three hunks).
async fn three_hunk_repo(tmp: &TempDir) -> PathBuf {
    let repo = init_repo(tmp).await;
    std::fs::write(repo.join("f.txt"), base_text()).unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "base"]).await;

    let mut lines: Vec<String> = base_text().lines().map(str::to_string).collect();
    lines[4] = "line5-CHANGED".into();
    lines[14] = "line15-CHANGED".into();
    lines[24] = "line25-CHANGED".into();
    std::fs::write(repo.join("f.txt"), lines.join("\n") + "\n").unwrap();
    repo
}

/// Diff text for one target/file, parsed.
async fn diff(repo: &Path, staged: bool) -> gud_git::FileDiff {
    let target = if staged { gud_git::DiffTarget::Staged } else { gud_git::DiffTarget::Unstaged };
    let text =
        gud_git::diff_text(&gud_git::GitExecutor::system(), repo, target, Some("f.txt")).await.unwrap();
    gud_git::parse_file_diff(&text)
}

#[tokio::test]
async fn stage_middle_hunk_of_three() {
    let tmp = TempDir::new().unwrap();
    let repo = three_hunk_repo(&tmp).await;

    let unstaged = diff(&repo, false).await;
    assert_eq!(unstaged.hunks.len(), 3, "fixture must produce 3 hunks");
    let patch = gud_git::patch_for_hunk(&unstaged, 1).unwrap();
    gud_git::stage_hunk(&gud_git::GitExecutor::system(), &repo, &patch).await.unwrap();

    // Only hunk 2's change is in the index now.
    let staged = diff(&repo, true).await;
    assert_eq!(staged.hunks.len(), 1);
    let staged_text = staged.hunks[0].lines.join("\n");
    assert!(staged_text.contains("+line15-CHANGED"), "{staged_text}");
    assert!(!staged_text.contains("line5"), "{staged_text}");
    assert!(!staged_text.contains("line25"), "{staged_text}");

    // The other two hunks remain unstaged.
    let rest = diff(&repo, false).await;
    assert_eq!(rest.hunks.len(), 2);
    let rest_text = rest.hunks.iter().flat_map(|h| &h.lines).cloned().collect::<Vec<_>>().join("\n");
    assert!(rest_text.contains("+line5-CHANGED"), "{rest_text}");
    assert!(rest_text.contains("+line25-CHANGED"), "{rest_text}");
    assert!(!rest_text.contains("line15"), "{rest_text}");
}

#[tokio::test]
async fn unstage_hunk_round_trip() {
    let tmp = TempDir::new().unwrap();
    let repo = three_hunk_repo(&tmp).await;

    let unstaged = diff(&repo, false).await;
    let patch = gud_git::patch_for_hunk(&unstaged, 1).unwrap();
    let exec = gud_git::GitExecutor::system();
    gud_git::stage_hunk(&exec, &repo, &patch).await.unwrap();

    // Unstage via the staged diff's own patch (index-side view).
    let staged = diff(&repo, true).await;
    let back = gud_git::patch_for_hunk(&staged, 0).unwrap();
    gud_git::unstage_hunk(&exec, &repo, &back).await.unwrap();

    let after = diff(&repo, true).await;
    assert!(after.hunks.is_empty(), "staged must be empty: {:?}", after.hunks);
    let unstaged_again = diff(&repo, false).await;
    assert_eq!(unstaged_again.hunks.len(), 3, "all hunks unstaged again");
}

#[tokio::test]
async fn sequential_hunk_staging() {
    let tmp = TempDir::new().unwrap();
    let repo = three_hunk_repo(&tmp).await;
    let exec = gud_git::GitExecutor::system();

    // Stage the first remaining hunk, re-fetch, stage the next first one.
    for expected_changes in ["line5", "line15"] {
        let d = diff(&repo, false).await;
        let patch = gud_git::patch_for_hunk(&d, 0).unwrap();
        assert!(patch.contains(&format!("+{expected_changes}-CHANGED")), "{patch}");
        gud_git::stage_hunk(&exec, &repo, &patch).await.unwrap();
    }

    let staged = diff(&repo, true).await;
    let staged_text = staged.hunks.iter().flat_map(|h| &h.lines).cloned().collect::<Vec<_>>().join("\n");
    assert!(staged_text.contains("+line5-CHANGED"), "{staged_text}");
    assert!(staged_text.contains("+line15-CHANGED"), "{staged_text}");
    let rest = diff(&repo, false).await;
    assert_eq!(rest.hunks.len(), 1, "one hunk left");
    assert!(rest.hunks[0].lines.join("\n").contains("+line25-CHANGED"));
}

#[tokio::test]
async fn double_stage_same_patch_fails() {
    let tmp = TempDir::new().unwrap();
    let repo = three_hunk_repo(&tmp).await;
    let exec = gud_git::GitExecutor::system();

    let d = diff(&repo, false).await;
    let patch = gud_git::patch_for_hunk(&d, 0).unwrap();
    gud_git::stage_hunk(&exec, &repo, &patch).await.unwrap();
    // The index already carries that change; re-applying must error with
    // git's stderr (the app surfaces it as a toast).
    let err = gud_git::stage_hunk(&exec, &repo, &patch).await.unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("does not apply"), "unexpected error: {msg}");
}

#[tokio::test]
async fn new_file_hunk_unstage_makes_it_untracked() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("newfile.txt"), "n1\nn2\nn3\n").unwrap();
    gud_git::stage(&gud_git::GitExecutor::system(), &repo, &["newfile.txt".to_string()]).await.unwrap();

    let text = gud_git::diff_text(
        &gud_git::GitExecutor::system(),
        &repo,
        gud_git::DiffTarget::Staged,
        Some("newfile.txt"),
    )
    .await
    .unwrap();
    let d = gud_git::parse_file_diff(&text);
    assert_eq!(d.hunks.len(), 1, "new file = one all-add hunk");
    assert!(d.header_lines.contains(&"new file mode 100644".to_string()));
    let patch = gud_git::patch_for_hunk(&d, 0).unwrap();
    gud_git::unstage_hunk(&gud_git::GitExecutor::system(), &repo, &patch).await.unwrap();

    let status = git(&repo, &["status", "--porcelain", "--", "newfile.txt"]).await;
    assert_eq!(status.trim(), "?? newfile.txt", "back to untracked");
}

#[tokio::test]
async fn deletion_hunk_unstage_restores_index() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("gone.txt"), "g1\ng2\n").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "add gone"]).await;
    git(&repo, &["rm", "-q", "gone.txt"]).await;

    let text = gud_git::diff_text(
        &gud_git::GitExecutor::system(),
        &repo,
        gud_git::DiffTarget::Staged,
        Some("gone.txt"),
    )
    .await
    .unwrap();
    let d = gud_git::parse_file_diff(&text);
    assert_eq!(d.hunks.len(), 1, "deletion = one hunk");
    assert!(d.header_lines.contains(&"deleted file mode 100644".to_string()));
    let patch = gud_git::patch_for_hunk(&d, 0).unwrap();
    gud_git::unstage_hunk(&gud_git::GitExecutor::system(), &repo, &patch).await.unwrap();

    let staged = gud_git::diff_text(
        &gud_git::GitExecutor::system(),
        &repo,
        gud_git::DiffTarget::Staged,
        Some("gone.txt"),
    )
    .await
    .unwrap();
    assert!(staged.is_empty(), "deletion unstaged: {staged}");
    // File is back in the index; worktree still lacks it -> " D".
    // (trim_end only: the leading space IS the index-side status column.)
    let status = git(&repo, &["status", "--porcelain", "--", "gone.txt"]).await;
    assert_eq!(status.trim_end(), " D gone.txt");
}

#[tokio::test]
async fn binary_diff_has_no_hunks() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    // NUL at byte 0 trips git's binary heuristic (probe-verified).
    let mut bytes = vec![0u8; 64];
    for (i, b) in bytes.iter_mut().enumerate().skip(1) {
        *b = (i * 7) as u8;
    }
    std::fs::write(repo.join("bin.dat"), &bytes).unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "addbin"]).await;
    bytes[10] = 0xFF;
    std::fs::write(repo.join("bin.dat"), &bytes).unwrap();

    let text = gud_git::diff_text(
        &gud_git::GitExecutor::system(),
        &repo,
        gud_git::DiffTarget::Unstaged,
        Some("bin.dat"),
    )
    .await
    .unwrap();
    let d = gud_git::parse_file_diff(&text);
    assert!(d.binary, "binary flag set: {text}");
    assert!(d.hunks.is_empty());
    assert!(gud_git::patch_for_hunk(&d, 0).is_none());
}

#[tokio::test]
async fn diff_of_a_file_with_brackets_shows_only_that_file() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let exec = gud_git::GitExecutor::system();
    let file = Some("[id].tsx");
    for text in ["one\n", "two\n"] {
        std::fs::write(repo.join("[id].tsx"), text).unwrap();
        std::fs::write(repo.join("i.tsx"), text).unwrap();
        git(&repo, &["add", "-A"]).await;
        git(&repo, &["commit", "-q", "-m", text.trim()]).await;
    }
    let only_that_file = |text: String, what: &str| {
        assert_eq!(text.matches("diff --git").count(), 1, "{what}: {text}");
        assert!(text.contains("+++ b/[id].tsx"), "{what}: {text}");
    };

    let range = gud_git::DiffTarget::Range("HEAD^", "HEAD");
    only_that_file(gud_git::diff_text(&exec, &repo, range, file).await.unwrap(), "range");
    let commit = gud_git::DiffTarget::Commit("HEAD");
    only_that_file(gud_git::diff_text(&exec, &repo, commit, file).await.unwrap(), "commit");

    std::fs::write(repo.join("[id].tsx"), "three\n").unwrap();
    std::fs::write(repo.join("i.tsx"), "three\n").unwrap();
    let unstaged = gud_git::DiffTarget::Unstaged;
    only_that_file(gud_git::diff_text(&exec, &repo, unstaged, file).await.unwrap(), "unstaged");
    git(&repo, &["add", "-A"]).await;
    let staged = gud_git::DiffTarget::Staged;
    only_that_file(gud_git::diff_text(&exec, &repo, staged, file).await.unwrap(), "staged");
    let amended = gud_git::DiffTarget::Amended;
    only_that_file(gud_git::diff_text(&exec, &repo, amended, file).await.unwrap(), "amended");
}

/// Settings that change what `git diff` prints.
const DIFF_SETTINGS: [(&str, &str); 4] = [
    ("diff.noprefix", "true"),
    ("diff.mnemonicPrefix", "true"),
    ("diff.external", "false"), // a program that fails
    ("diff.context", "0"),
];

#[tokio::test]
async fn hunks_can_be_staged_whatever_the_configuration() {
    let exec = gud_git::GitExecutor::system();
    let mut problems = Vec::new();
    for (key, value) in DIFF_SETTINGS {
        let tmp = TempDir::new().unwrap();
        let repo = three_hunk_repo(&tmp).await;
        git(&repo, &["config", key, value]).await;
        let stage_first = async {
            let text = gud_git::diff_text(&exec, &repo, gud_git::DiffTarget::Unstaged, Some("f.txt")).await?;
            let patch = gud_git::patch_for_hunk(&gud_git::parse_file_diff(&text), 0).unwrap_or_default();
            gud_git::stage_hunk(&exec, &repo, &patch).await
        };
        if let Err(error) = stage_first.await {
            problems.push(format!("{key}: {error}"));
            continue;
        }
        let staged = git(&repo, &["diff", "--cached", "--no-ext-diff"]).await;
        assert!(staged.contains("+line5-CHANGED"), "{key}: {staged}");
        assert!(!staged.contains("line15-CHANGED"), "{key}: {staged}");
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

#[tokio::test]
async fn diffs_look_the_same_whatever_the_configuration() {
    let exec = gud_git::GitExecutor::system();
    let tmp = TempDir::new().unwrap();
    let repo = three_hunk_repo(&tmp).await;
    git(&repo, &["commit", "-q", "-a", "-m", "change"]).await;
    std::fs::write(repo.join("f.txt"), "staged\n".to_string() + &base_text()).unwrap();
    git(&repo, &["add", "-A"]).await;
    std::fs::write(repo.join("f.txt"), "other\n").unwrap();
    std::fs::write(repo.join("new.txt"), "new\n").unwrap();

    let all = || async {
        use gud_git::DiffTarget::{Amended, Commit, Range, Staged, Unstaged};
        let mut texts = Vec::new();
        for target in [Unstaged, Staged, Amended, Commit("HEAD"), Range("HEAD^", "HEAD")] {
            texts.push(gud_git::diff_text(&exec, &repo, target, None).await.map_err(|e| e.to_string()));
        }
        texts.push(
            gud_git::ops::diff::untracked_diff_text(&exec, &repo, "new.txt").await.map_err(|e| e.to_string()),
        );
        texts
    };
    let expected = all().await;
    for text in &expected {
        assert!(text.as_ref().is_ok_and(|text| text.contains("@@")), "{text:?}");
    }
    for (key, value) in DIFF_SETTINGS {
        git(&repo, &["config", key, value]).await;
        assert_eq!(all().await, expected, "{key}");
        git(&repo, &["config", "--unset", key]).await;
    }
}
