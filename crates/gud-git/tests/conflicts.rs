//! Conflict resolver tests against real git (Phase 3 part 3).
//! Fixtures cover the shapes the UI must handle: UU (content), AA
//! (add/add, no base), DU/UD (modify/delete), binary, plus the full
//! resolve → continue chain.

use std::path::{Path, PathBuf};

use tempfile::TempDir;

type Repo = (TempDir, PathBuf);

/// Raw git for fixtures + assertions (returns stdout).
async fn git(dir: &Path, args: &[&str]) -> String {
    let out =
        tokio::process::Command::new("git").args(args).current_dir(dir).output().await.expect("spawn git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Init + config a fresh repo (the dev shell pollutes GIT_EDITOR /
/// GIT_SEQUENCE_EDITOR; fixture commits all use `-m`, and the rebase
/// executor pins both editors — part 1 lesson).
async fn init_repo(tmp: &TempDir) -> PathBuf {
    let repo = tmp.path().to_path_buf();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    git(&repo, &["config", "user.name", "Test Author"]).await;
    git(&repo, &["config", "user.email", "author@test.invalid"]).await;
    git(&repo, &["config", "commit.gpgsign", "false"]).await;
    repo
}

/// Executor with both editors pinned to no-ops (hermetic rebase flow).
fn exec() -> gud_git::GitExecutor {
    gud_git::GitExecutor::system().with_env("GIT_EDITOR", "true").with_env("GIT_SEQUENCE_EDITOR", "true")
}

/// Content-conflict fixture: main and feature both change a.txt from the
/// same base, so replaying f2 stops the rebase (UU shape).
async fn conflicting() -> Repo {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;

    std::fs::write(repo.join("a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;
    git(&repo, &["checkout", "-q", "-b", "feature"]).await;
    std::fs::write(repo.join("b.txt"), "b").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "f1"]).await;
    std::fs::write(repo.join("a.txt"), "feature-side").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "f2"]).await;
    git(&repo, &["checkout", "-q", "main"]).await;
    std::fs::write(repo.join("a.txt"), "main-side").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "m1"]).await;
    git(&repo, &["checkout", "-q", "feature"]).await;
    (tmp, repo)
}

async fn unmerged(exec: &gud_git::GitExecutor, repo: &Path) -> Vec<gud_git::ConflictFile> {
    gud_git::conflict_files(exec, repo).await.unwrap()
}

// ---- listing ----

#[tokio::test]
async fn uu_conflict_lists_stages_and_markers() {
    let (_tmp, repo) = conflicting().await;
    let e = exec();
    let run = gud_git::rebase_start(&e, &repo, "main").await.unwrap();
    assert_ne!(run.code, Some(0), "conflict must stop the rebase");

    let files = unmerged(&e, &repo).await;
    assert_eq!(files.len(), 1);
    let f = &files[0];
    assert_eq!(f.path, "a.txt");
    assert_eq!(f.xy, "UU");
    assert!(f.has_base && f.has_ours && f.has_theirs, "content conflict has all stages");
    assert!(!f.binary);
    let wt = f.worktree.as_deref().unwrap();
    assert!(wt.contains("<<<<<<<"), "worktree prefill keeps markers: {wt}");
    assert!(wt.contains("main-side") && wt.contains("feature-side"));
}

#[tokio::test]
async fn add_add_has_no_base_stage() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;

    git(&repo, &["commit", "-q", "--allow-empty", "-m", "c1"]).await;
    git(&repo, &["checkout", "-q", "-b", "feature"]).await;
    std::fs::write(repo.join("x.txt"), "feature-add").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "f1"]).await;
    git(&repo, &["checkout", "-q", "main"]).await;
    std::fs::write(repo.join("x.txt"), "main-add").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "m1"]).await;
    git(&repo, &["checkout", "-q", "feature"]).await;

    let e = exec();
    let run = gud_git::rebase_start(&e, &repo, "main").await.unwrap();
    assert_ne!(run.code, Some(0));
    let files = unmerged(&e, &repo).await;
    assert_eq!(files.len(), 1);
    let f = &files[0];
    assert_eq!(f.xy, "AA");
    assert!(!f.has_base, "add/add has no common ancestor");
    assert!(f.has_ours && f.has_theirs);
}

#[tokio::test]
async fn modify_delete_reflects_missing_side() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;

    std::fs::write(repo.join("a.txt"), "base").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;
    git(&repo, &["checkout", "-q", "-b", "feature"]).await;
    std::fs::write(repo.join("a.txt"), "feature-modified").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "f1"]).await;
    git(&repo, &["checkout", "-q", "main"]).await;
    git(&repo, &["rm", "-q", "a.txt"]).await;
    git(&repo, &["commit", "-q", "-m", "m1"]).await;
    git(&repo, &["checkout", "-q", "feature"]).await;

    let e = exec();
    let run = gud_git::rebase_start(&e, &repo, "main").await.unwrap();
    assert_ne!(run.code, Some(0));
    let files = unmerged(&e, &repo).await;
    assert_eq!(files.len(), 1);
    let f = &files[0];
    // Ours = the onto side (main deleted it), theirs = the replayed f1.
    assert!(!f.has_ours, "ours side deleted: {:?}", f.xy);
    assert!(f.has_theirs);
    // git leaves the modified version in the worktree for modify/delete
    // conflicts (visible for review; manual edit stays meaningful).
    assert_eq!(f.worktree.as_deref(), Some("feature-modified"));

    // Restore their version, then the rebase completes.
    let run = gud_git::resolve_conflict(&e, &repo, "a.txt", gud_git::ResolveStrategy::Theirs).await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "feature-modified");
    assert!(unmerged(&e, &repo).await.is_empty(), "resolution clears unmerged state");
    let run = gud_git::rebase_continue(&e, &repo).await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(!gud_git::rebase_status(&e, &repo).await.unwrap().in_progress);
}

#[tokio::test]
async fn delete_strategy_stages_removal() {
    let (_tmp, repo) = conflicting().await;
    let e = exec();
    let run = gud_git::rebase_start(&e, &repo, "main").await.unwrap();
    assert_ne!(run.code, Some(0));

    let run = gud_git::resolve_conflict(&e, &repo, "a.txt", gud_git::ResolveStrategy::Delete).await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(!repo.join("a.txt").exists());
    assert!(unmerged(&e, &repo).await.is_empty());
    // The rebase completes with the file removed.
    let run = gud_git::rebase_continue(&e, &repo).await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(!repo.join("a.txt").exists());
}

#[tokio::test]
async fn binary_conflict_is_flagged_and_resolution_is_byte_exact() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;

    std::fs::write(repo.join("blob.bin"), b"\x00\x01base\xff").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;
    git(&repo, &["checkout", "-q", "-b", "feature"]).await;
    std::fs::write(repo.join("blob.bin"), b"\x00\x02feature\xfe\xfe").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "f1"]).await;
    git(&repo, &["checkout", "-q", "main"]).await;
    std::fs::write(repo.join("blob.bin"), b"\x00\x03main\xfe").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "m1"]).await;
    git(&repo, &["checkout", "-q", "feature"]).await;

    let e = exec();
    let run = gud_git::rebase_start(&e, &repo, "main").await.unwrap();
    assert_ne!(run.code, Some(0));
    let files = unmerged(&e, &repo).await;
    assert_eq!(files.len(), 1);
    let f = &files[0];
    assert!(f.binary || f.worktree.is_none(), "binary side flags the file: {f:?}");

    // Ours is byte-exact regardless of the UTF-8 situation.
    let run = gud_git::resolve_conflict(&e, &repo, "blob.bin", gud_git::ResolveStrategy::Ours).await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(std::fs::read(repo.join("blob.bin")).unwrap(), b"\x00\x03main\xfe");
    assert!(unmerged(&e, &repo).await.is_empty());
}

// ---- resolution mechanics ----

#[tokio::test]
async fn ours_and_theirs_write_the_right_stage() {
    // Ours: rebase stage 2 = the onto side (main-side), NOT the replayed
    // commit — the rebase inversion the UI hint warns about.
    let (_tmp, repo) = conflicting().await;
    let e = exec();
    let run = gud_git::rebase_start(&e, &repo, "main").await.unwrap();
    assert_ne!(run.code, Some(0));

    let run = gud_git::resolve_conflict(&e, &repo, "a.txt", gud_git::ResolveStrategy::Ours).await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "main-side");
    assert!(unmerged(&e, &repo).await.is_empty());

    // Resolution staged: the continue commits exactly this content.
    let run = gud_git::rebase_continue(&e, &repo).await.unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "main-side");
    // Taking "ours" makes the replayed f2 identical to its new parent
    // (main-side == the onto tip's content) — git rebase drops the now
    // empty pick. The rebase still completes; f1/m1 stay.
    let log = git(&repo, &["log", "--pretty=format:%s"]).await;
    assert!(!log.contains("f2"), "empty pick dropped: {log}");
    assert!(log.contains("f1") && log.contains("m1"), "history intact: {log}");
    assert!(!gud_git::rebase_status(&e, &repo).await.unwrap().in_progress);
}

#[tokio::test]
async fn manual_resolution_roundtrip() {
    let (_tmp, repo) = conflicting().await;
    let e = exec();
    let run = gud_git::rebase_start(&e, &repo, "main").await.unwrap();
    assert_ne!(run.code, Some(0));

    let merged = "hand merged\nsecond line\n";
    let run =
        gud_git::resolve_conflict(&e, &repo, "a.txt", gud_git::ResolveStrategy::Manual(merged.to_string()))
            .await
            .unwrap();
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), merged);
    assert!(unmerged(&e, &repo).await.is_empty());
}

/// Half of it is solved: the file is written, and for Git nothing has changed.
#[tokio::test]
async fn a_file_is_kept_without_ending_its_conflict() {
    let (_tmp, repo) = &conflicting().await;
    let e = exec();
    gud_git::rebase_start(&e, repo, "main").await.unwrap();
    let keep = |text: &str| gud_git::ResolveStrategy::Keep(text.into());
    let before = git(repo, &["ls-files", "-s"]).await;
    gud_git::resolve_conflict(&e, repo, "a.txt", keep("half\n")).await.unwrap();
    assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "half\n");
    assert_eq!(git(repo, &["ls-files", "-s"]).await, before);
    // Its markers have no place in a file that is solved.
    git(repo, &["add", "a.txt"]).await;
    let refused = gud_git::resolve_conflict(&e, repo, "a.txt", keep("<<<<<<< a\n")).await;
    assert!(refused.unwrap_err().to_string().contains("not in conflict"));
    assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "half\n");
}

#[tokio::test]
async fn resolving_a_bogus_path_fails_cleanly() {
    let (_tmp, repo) = conflicting().await;
    let e = exec();
    let run = gud_git::rebase_start(&e, &repo, "main").await.unwrap();
    assert_ne!(run.code, Some(0));
    // A path that is not unmerged: git's own error, returned as a run —
    // no panic, no hang. (The missing-side shape is covered by the
    // modify/delete fixture above.)
    let run = gud_git::resolve_conflict(&e, &repo, "nope.txt", gud_git::ResolveStrategy::Ours).await.unwrap();
    assert_ne!(run.code, Some(0), "bogus path must fail cleanly");
}

// ---- names with brackets ----

/// A stopped merge: `file` is in conflict, `i.tsx`, `b.txt` and `old.txt` are
/// committed and unchanged.
async fn stopped_merge(file: &str) -> Repo {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    for (name, text) in [(file, "base\n"), ("i.tsx", "committed\n"), ("b.txt", "b\n"), ("old.txt", "old\n")] {
        std::fs::write(repo.join(name), text).unwrap();
    }
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "base"]).await;
    git(&repo, &["checkout", "-q", "-b", "side"]).await;
    std::fs::write(repo.join(file), "side\n").unwrap();
    git(&repo, &["commit", "-q", "-a", "-m", "side"]).await;
    git(&repo, &["checkout", "-q", "main"]).await;
    std::fs::write(repo.join(file), "main\n").unwrap();
    git(&repo, &["commit", "-q", "-a", "-m", "main"]).await;
    let run = gud_git::merge_commit(&exec(), &repo, "side", false).await.unwrap();
    assert_ne!(run.code, Some(0), "the merge must stop");
    (tmp, repo)
}

#[tokio::test]
async fn resolving_a_file_with_brackets_leaves_others_alone() {
    use gud_git::ResolveStrategy::{Accept, Delete, Manual, Ours, Theirs};
    for (strategy, expected) in [
        (Ours, Some("main\n")),
        (Theirs, Some("side\n")),
        (Manual("by hand\n".into()), Some("by hand\n")),
        (Accept, None),
        (Delete, None),
    ] {
        let name = format!("{strategy:?}");
        let (_tmp, repo) = stopped_merge("[id].tsx").await;
        std::fs::write(repo.join("i.tsx"), "mine").unwrap();

        let run = gud_git::resolve_conflict(&exec(), &repo, "[id].tsx", strategy).await.unwrap();
        assert_eq!(run.code, Some(0), "{name}: {}", run.stderr);

        assert!(unmerged(&exec(), &repo).await.is_empty(), "{name}: the conflict is resolved");
        if let Some(expected) = expected {
            let text = std::fs::read_to_string(repo.join("[id].tsx")).unwrap().replace("\r\n", "\n");
            assert_eq!(text, expected, "{name}");
        }
        let other = std::fs::read_to_string(repo.join("i.tsx"));
        assert_eq!(other.ok().as_deref(), Some("mine"), "{name}: the other file keeps its work");
        let staged = git(&repo, &["diff", "--cached", "--name-only", "--", ":(literal)i.tsx"]).await;
        assert_eq!(staged, "", "{name}: the other file is not staged");
    }
}

// ---- staging next to a conflict ----

async fn stage(repo: &Path, paths: &[&str]) -> Result<gud_git::GitRun, gud_git::GitError> {
    gud_git::stage(&exec(), repo, &paths.iter().map(|path| path.to_string()).collect::<Vec<_>>()).await
}

async fn unstage(repo: &Path, paths: &[&str]) -> Result<gud_git::GitRun, gud_git::GitError> {
    gud_git::unstage(&exec(), repo, &paths.iter().map(|path| path.to_string()).collect::<Vec<_>>()).await
}

/// What is staged, sorted, without the files in conflict.
async fn staged(repo: &Path) -> Vec<String> {
    let args = ["diff", "--cached", "--name-only", "--no-renames", "--diff-filter=u"];
    git(repo, &args).await.lines().map(str::to_string).collect()
}

#[tokio::test]
async fn staging_a_conflicted_file_is_refused() {
    let (_tmp, repo) = stopped_merge("a.txt").await;
    std::fs::write(repo.join("b.txt"), "changed\n").unwrap();
    for paths in [&["a.txt"][..], &["b.txt", "a.txt"]] {
        let result = stage(&repo, paths).await;
        assert!(matches!(result, Err(gud_git::GitError::InvalidArg(_))), "{result:?}");
        assert!(git(&repo, &["ls-files", "-u"]).await.contains("a.txt"));
    }
    assert!(staged(&repo).await.is_empty(), "a refused call stages nothing");
    stage(&repo, &["b.txt"]).await.unwrap();
    assert_eq!(staged(&repo).await, ["b.txt"]);
}

#[tokio::test]
async fn unstaging_a_conflicted_file_is_refused() {
    let (_tmp, repo) = stopped_merge("a.txt").await;
    std::fs::write(repo.join("b.txt"), "changed\n").unwrap();
    git(&repo, &["add", "b.txt"]).await;
    for paths in [&["a.txt"][..], &["b.txt", "a.txt"]] {
        let result = unstage(&repo, paths).await;
        assert!(matches!(result, Err(gud_git::GitError::InvalidArg(_))), "{result:?}");
        assert!(git(&repo, &["ls-files", "-u"]).await.contains("a.txt"));
    }
    assert_eq!(staged(&repo).await, ["b.txt"], "a refused call unstages nothing");
    unstage(&repo, &["b.txt"]).await.unwrap();
    assert!(staged(&repo).await.is_empty());
}

#[tokio::test]
async fn a_folder_with_a_conflict_is_refused() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::create_dir(repo.join("dir")).unwrap();
    for (branch, text) in [("main", "base"), ("side", "side"), ("main", "main")] {
        if branch == "side" {
            git(&repo, &["checkout", "-q", "-b", "side"]).await;
        } else if text == "main" {
            git(&repo, &["checkout", "-q", "main"]).await;
        }
        std::fs::write(repo.join("dir/a.txt"), text).unwrap();
        git(&repo, &["add", "-A"]).await;
        git(&repo, &["commit", "-q", "-m", text]).await;
    }
    gud_git::merge_commit(&exec(), &repo, "side", false).await.unwrap();
    for path in ["dir", "dir/"] {
        assert!(matches!(stage(&repo, &[path]).await, Err(gud_git::GitError::InvalidArg(_))), "{path}");
        assert!(matches!(unstage(&repo, &[path]).await, Err(gud_git::GitError::InvalidArg(_))), "{path}");
        assert!(git(&repo, &["ls-files", "-u"]).await.contains("dir/a.txt"));
    }
}

#[tokio::test]
async fn stage_all_leaves_conflicts_alone() {
    let (_tmp, repo) = stopped_merge("a.txt").await;
    // Nothing but the conflict: nothing to do, and no reason to fail.
    stage(&repo, &[]).await.unwrap();
    assert!(git(&repo, &["ls-files", "-u"]).await.contains("a.txt"));

    std::fs::write(repo.join("b.txt"), "changed\n").unwrap();
    std::fs::write(repo.join("[b].txt"), "new\n").unwrap();
    std::fs::create_dir(repo.join("new dir")).unwrap();
    std::fs::write(repo.join("new dir/n.txt"), "new\n").unwrap();
    std::fs::remove_file(repo.join("old.txt")).unwrap();
    // Already staged as deleted: there is no such file to add any more.
    git(&repo, &["rm", "-q", "i.tsx"]).await;
    stage(&repo, &[]).await.unwrap();

    assert!(git(&repo, &["ls-files", "-u"]).await.contains("a.txt"));
    assert_eq!(git(&repo, &["diff", "--name-only", "--", "b.txt"]).await, "");
    assert_eq!(staged(&repo).await, ["[b].txt", "b.txt", "i.tsx", "new dir/n.txt", "old.txt"]);
    assert_eq!(git(&repo, &["ls-files", "-o"]).await, "", "nothing is left untracked");
}

#[tokio::test]
async fn stage_all_next_to_a_conflict_respects_ignored_files() {
    let (_tmp, repo) = stopped_merge("a.txt").await;
    std::fs::write(repo.join(".gitignore"), "ignored/\n*.log\n").unwrap();
    std::fs::create_dir(repo.join("ignored")).unwrap();
    std::fs::write(repo.join("ignored/tracked.txt"), "t\n").unwrap();
    git(&repo, &["add", "-f", ".gitignore", "ignored/tracked.txt"]).await;
    // A tracked file in an ignored folder is deleted, and another tracked file
    // gives way to a folder that has an ignored file in it.
    std::fs::remove_file(repo.join("ignored/tracked.txt")).unwrap();
    std::fs::remove_file(repo.join("old.txt")).unwrap();
    std::fs::create_dir(repo.join("old.txt")).unwrap();
    std::fs::write(repo.join("old.txt/new.txt"), "new\n").unwrap();
    std::fs::write(repo.join("old.txt/secret.log"), "secret\n").unwrap();
    stage(&repo, &[]).await.unwrap();

    assert!(git(&repo, &["ls-files", "-u"]).await.contains("a.txt"));
    assert_eq!(staged(&repo).await, [".gitignore", "old.txt", "old.txt/new.txt"]);
    assert_eq!(git(&repo, &["ls-files", "ignored"]).await, "", "the deleted file is staged as deleted");
}

#[tokio::test]
async fn unstage_all_leaves_conflicts_alone() {
    let (_tmp, repo) = stopped_merge("a.txt").await;
    unstage(&repo, &[]).await.unwrap();
    assert!(git(&repo, &["ls-files", "-u"]).await.contains("a.txt"));

    std::fs::write(repo.join("b.txt"), "changed\n").unwrap();
    std::fs::write(repo.join("[b].txt"), "new\n").unwrap();
    git(&repo, &["add", "b.txt", "[b].txt"]).await;
    git(&repo, &["mv", "old.txt", "renamed.txt"]).await;
    git(&repo, &["rm", "-q", "i.tsx"]).await;
    unstage(&repo, &[]).await.unwrap();

    assert!(git(&repo, &["ls-files", "-u"]).await.contains("a.txt"));
    assert_eq!(git(&repo, &["diff", "--cached", "--name-only", "--", "b.txt"]).await, "");
    assert!(staged(&repo).await.is_empty(), "{:?}", staged(&repo).await);
    assert_eq!(std::fs::read_to_string(repo.join("b.txt")).unwrap(), "changed\n");
}

#[tokio::test]
async fn staging_works_before_the_first_commit() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    std::fs::write(repo.join(" b.txt"), "b\n").unwrap();
    stage(&repo, &[" b.txt"]).await.unwrap();
    assert_eq!(git(&repo, &["ls-files"]).await, " b.txt\n");
    stage(&repo, &[]).await.unwrap();
    assert_eq!(git(&repo, &["ls-files"]).await, " b.txt\na.txt\n");
}

#[tokio::test]
async fn unstaging_works_before_the_first_commit() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    std::fs::write(repo.join("b.txt"), "b\n").unwrap();
    git(&repo, &["add", "-A"]).await;
    unstage(&repo, &["a.txt"]).await.unwrap();
    assert_eq!(git(&repo, &["ls-files"]).await, "b.txt\n");
    unstage(&repo, &[]).await.unwrap();
    assert_eq!(git(&repo, &["ls-files"]).await, "");
}
