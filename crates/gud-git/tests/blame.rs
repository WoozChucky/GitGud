//! Blame + commit-file-list integration tests (Phase 6 part 6b).
//! Fixtures follow the probe-verified shapes: multi-commit attribution,
//! root commits, true merges with distant-line edits (probe §7: adjacent
//! edits conflict), deleted paths, binary content, odd filenames.

use std::path::{Path, PathBuf};

use tempfile::TempDir;

/// Raw git for fixtures + assertions (asserts success, returns stdout).
async fn git(dir: &Path, args: &[&str]) -> String {
    let out =
        tokio::process::Command::new("git").args(args).current_dir(dir).output().await.expect("spawn git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Raw git that may fail (returns the exit status + streams).
async fn git_maybe(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out =
        tokio::process::Command::new("git").args(args).current_dir(dir).output().await.expect("spawn git");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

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

fn base_text() -> String {
    let mut s = String::new();
    for i in 1..=30 {
        s.push_str(&format!("line{i}\n"));
    }
    s
}

fn oid(dir: &Path, rev: &str) -> String {
    let out = std::process::Command::new("git")
        .args(["rev-parse", rev])
        .current_dir(dir)
        .output()
        .expect("spawn git");
    assert!(out.status.success(), "rev-parse {rev} failed");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Repo: root commit adds f.txt (30 lines) + g.txt; second commit rewrites
/// line 5. Blame must attribute line 5 to commit 2, the rest to root.
#[tokio::test]
async fn multi_commit_attribution() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("f.txt"), base_text()).unwrap();
    std::fs::write(repo.join("g.txt"), "g1\n").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "root"]).await;
    let root = oid(&repo, "HEAD");

    let mut lines: Vec<String> = base_text().lines().map(str::to_string).collect();
    lines[4] = "line5-CHANGED".into();
    std::fs::write(repo.join("f.txt"), lines.join("\n") + "\n").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "touch five"]).await;
    let second = oid(&repo, "HEAD");

    let blame = gud_git::blame_file(&gud_git::GitExecutor::system(), &repo, &second, "f.txt").await.unwrap();
    assert_eq!(blame.len(), 30);
    assert_eq!(blame[4].oid, second);
    assert_eq!(blame[4].content, "line5-CHANGED");
    assert_eq!(blame[4].summary, "touch five");
    assert_eq!(blame[4].author, "Test Author");
    assert_eq!(blame[4].author_mail, "author@test.invalid");
    for i in [0usize, 1, 3, 5, 29] {
        assert_eq!(blame[i].oid, root, "line {} should blame root", i + 1);
        assert!(blame[i].boundary, "root lines are boundary commits");
    }
    // Line numbers are 1-based and contiguous.
    for (i, b) in blame.iter().enumerate() {
        assert_eq!(b.line, i + 1);
        assert_eq!(b.src_line, i + 1);
    }
}

/// Root-commit file list: `show --name-only --format= --first-parent`
/// diffs the root against the empty tree (probe §5).
#[tokio::test]
async fn root_commit_file_list() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("f.txt"), base_text()).unwrap();
    std::fs::write(repo.join("g.txt"), "g1\n").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "root"]).await;
    let root = oid(&repo, "HEAD");

    let files = gud_git::commit_file_list(&gud_git::GitExecutor::system(), &repo, &root).await.unwrap();
    assert_eq!(files, vec!["f.txt".to_string(), "g.txt".to_string()]);

    // Blame at the root works and flags every line as boundary.
    let blame = gud_git::blame_file(&gud_git::GitExecutor::system(), &repo, &root, "f.txt").await.unwrap();
    assert_eq!(blame.len(), 30);
    assert!(blame.iter().all(|b| b.boundary));
}

/// True merge (distant-line edits per probe §7): file list = first-parent
/// diff (what the merge brought in), blame attributes each line to the
/// commit that last touched it across both parents.
#[tokio::test]
async fn merge_first_parent_list_and_blame() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("f.txt"), base_text()).unwrap();
    std::fs::write(repo.join("other.txt"), "o1\n").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "base"]).await;

    // Side: line 1 + a new file.
    git(&repo, &["checkout", "-q", "-b", "side"]).await;
    let mut lines: Vec<String> = base_text().lines().map(str::to_string).collect();
    lines[0] = "side1".into();
    std::fs::write(repo.join("f.txt"), lines.join("\n") + "\n").unwrap();
    std::fs::write(repo.join("side-only.txt"), "s1\n").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "side edit"]).await;
    let side = oid(&repo, "HEAD");

    // Main: line 30 (far from line 1 — adjacent edits would conflict).
    git(&repo, &["checkout", "-q", "main"]).await;
    let mut lines: Vec<String> = base_text().lines().map(str::to_string).collect();
    lines[29] = "main30".into();
    std::fs::write(repo.join("f.txt"), lines.join("\n") + "\n").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "main edit"]).await;

    git(&repo, &["merge", "--no-ff", "-m", "merge side", "side"]).await;
    let merge = oid(&repo, "HEAD");

    // First-parent semantics: f.txt (changed on both sides) + the file
    // the side brought in. Plain diff-tree would be empty here (probe).
    let files = gud_git::commit_file_list(&gud_git::GitExecutor::system(), &repo, &merge).await.unwrap();
    assert_eq!(files, vec!["f.txt".to_string(), "side-only.txt".to_string()]);

    // Blame at the merge: line 1 from side, line 30 from main tip, the
    // untouched middle from base (first parent of main's edit).
    let blame = gud_git::blame_file(&gud_git::GitExecutor::system(), &repo, &merge, "f.txt").await.unwrap();
    assert_eq!(blame.len(), 30);
    assert_eq!(blame[0].oid, side);
    assert_eq!(blame[0].content, "side1");
    let main_tip = oid(&repo, "HEAD~1");
    let base = oid(&repo, "HEAD~1~1");
    assert_eq!(blame[29].oid, main_tip);
    assert_eq!(blame[29].content, "main30");
    assert_eq!(blame[10].oid, base);
    assert_eq!(blame[10].content, "line11");
}

/// A path absent from the rev (file deleted by that commit) fails with
/// git's exit-128 error surfaced as `GitError::Failed`.
#[tokio::test]
async fn deleted_path_errors() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("f.txt"), base_text()).unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "add f"]).await;
    std::fs::remove_file(repo.join("f.txt")).unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "delete f"]).await;
    let deleter = oid(&repo, "HEAD");

    // Sanity: the raw command fails the same way (probe §2).
    let (code, _, stderr) = git_maybe(&repo, &["blame", "--line-porcelain", &deleter, "--", "f.txt"]).await;
    assert_eq!(code, 128);
    assert!(stderr.contains("no such path"));

    let err =
        gud_git::blame_file(&gud_git::GitExecutor::system(), &repo, &deleter, "f.txt").await.unwrap_err();
    match err {
        gud_git::GitError::Failed { code: Some(128), stderr } => {
            assert!(stderr.contains("no such path"), "stderr: {stderr}");
        }
        other => panic!("expected Failed(128), got {other:?}"),
    }
}

/// Binary files blame fine; non-UTF-8 bytes arrive lossy (U+FFFD) instead
/// of failing the strict decode.
#[tokio::test]
async fn binary_file_blames_lossy() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    // 0xFF and 0xFE are invalid UTF-8 on their own.
    let bytes: Vec<u8> = vec![0x89, 0x50, 0xFF, 0x00, 0xFE, 0x0A];
    std::fs::write(repo.join("bin.dat"), &bytes).unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "add binary"]).await;
    let head = oid(&repo, "HEAD");

    let blame = gud_git::blame_file(&gud_git::GitExecutor::system(), &repo, &head, "bin.dat").await.unwrap();
    assert!(!blame.is_empty());
    // The invalid bytes became replacement chars; the run did not fail.
    assert!(blame.iter().any(|b| b.content.contains('\u{FFFD}')));
}

/// Odd filenames survive quotepath=false: spaces and non-ASCII stay raw,
/// no C-quotes (probe §5/F).
#[tokio::test]
async fn odd_filenames_unquoted() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("sp ace.txt"), "x\n").unwrap();
    std::fs::write(repo.join("ñame.txt"), "y\n").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "odd names"]).await;
    let head = oid(&repo, "HEAD");

    let files = gud_git::commit_file_list(&gud_git::GitExecutor::system(), &repo, &head).await.unwrap();
    assert!(files.contains(&"sp ace.txt".to_string()), "{files:?}");
    assert!(files.contains(&"ñame.txt".to_string()), "{files:?}");
    assert!(files.iter().all(|f| !f.starts_with('"')), "{files:?}");

    // And blame addresses them directly.
    let blame =
        gud_git::blame_file(&gud_git::GitExecutor::system(), &repo, &head, "sp ace.txt").await.unwrap();
    assert_eq!(blame.len(), 1);
    assert_eq!(blame[0].content, "x");
}

/// Empty commits list nothing (no diff at all).
#[tokio::test]
async fn empty_commit_lists_nothing() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("f.txt"), base_text()).unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "real"]).await;
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "empty"]).await;
    let empty = oid(&repo, "HEAD");

    let files = gud_git::commit_file_list(&gud_git::GitExecutor::system(), &repo, &empty).await.unwrap();
    assert!(files.is_empty(), "{files:?}");
}
