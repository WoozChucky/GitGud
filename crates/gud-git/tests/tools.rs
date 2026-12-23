//! External merge/diff tool tests against real git (Phase 6 part 6c). Fixtures
//! are real conflict states (UU/AA merges) and real
//! config keys; assertions cover resolution order, placeholder expansion,
//! stage materialisation (byte-exact, binary-safe) and the Accept
//! resolution. The launch itself is fire-and-forget in the app — here we
//! verify the [`gud_git::LaunchPlan`] it would spawn.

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

/// Like [`git`] but tolerates non-zero exit — `git merge` stops with a
/// conflict (exit 1) on purpose in these fixtures.
async fn git_tolerate(dir: &Path, args: &[&str]) -> String {
    let out =
        tokio::process::Command::new("git").args(args).current_dir(dir).output().await.expect("spawn git");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Init + config a fresh repo.
async fn init_repo(tmp: &TempDir) -> PathBuf {
    let repo = tmp.path().to_path_buf();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    git(&repo, &["config", "user.name", "Test Author"]).await;
    git(&repo, &["config", "user.email", "author@test.invalid"]).await;
    git(&repo, &["config", "commit.gpgsign", "false"]).await;
    repo
}

/// Executor for launch calls, hermetic against the dev machine's global /
/// system gitconfig (GIT_CONFIG_* → NUL): resolution-order tests must see
/// only the fixture's local config. Fixture writes go through the raw
/// [`git`] helper, which targets the repo-local config regardless.
fn exec() -> gud_git::GitExecutor {
    gud_git::GitExecutor::system().with_env("GIT_CONFIG_GLOBAL", "NUL").with_env("GIT_CONFIG_SYSTEM", "NUL")
}

/// Template exercising every placeholder (program = cmd's `echo` builtin;
/// the test never spawns it — it only inspects the plan).
const ALL4: &str = "echo \"$LOCAL\" \"$REMOTE\" \"$BASE\" \"$MERGED\"";

/// UU content conflict: `feature` merged into committed `main`.
async fn uu_conflict(theirs: &[u8]) -> Repo {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("a.txt"), "base content").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "base"]).await;
    git(&repo, &["checkout", "-q", "-b", "feature"]).await;
    std::fs::write(repo.join("a.txt"), theirs).unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "theirs"]).await;
    git(&repo, &["checkout", "-q", "main"]).await;
    std::fs::write(repo.join("a.txt"), "ours content").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "ours"]).await;
    git_tolerate(&repo, &["merge", "feature"]).await;
    (tmp, repo)
}

/// AA add/add conflict: both branches add the same new file.
async fn aa_conflict() -> Repo {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("seed.txt"), "seed").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "seed"]).await;
    git(&repo, &["checkout", "-q", "-b", "feature"]).await;
    std::fs::write(repo.join("c.txt"), "theirs c").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "theirs"]).await;
    git(&repo, &["checkout", "-q", "main"]).await;
    std::fs::write(repo.join("c.txt"), "ours c").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "ours"]).await;
    git_tolerate(&repo, &["merge", "feature"]).await;
    (tmp, repo)
}

/// Remove materialised temp files + their uuid launch dir (politeness;
/// the 24 h prune would get them anyway). Only touches paths under the
/// tools temp root — diff plans carry the real worktree path as `$LOCAL`.
fn cleanup(plan: &gud_git::LaunchPlan) {
    let root = std::env::temp_dir().join("gitgud-tools");
    for arg in &plan.args {
        let p = Path::new(arg);
        if p.starts_with(&root) && p.is_file() {
            let _ = std::fs::remove_file(p);
            if let Some(parent) = p.parent() {
                if parent.starts_with(&root) {
                    let _ = std::fs::remove_dir_all(parent);
                }
            }
        }
    }
}

// ---- merge tool resolution ----

#[tokio::test]
async fn merge_tool_from_config_expands_all_placeholders() {
    let (_tmp, repo) = uu_conflict(b"theirs content").await;
    let e = exec();
    git(&repo, &["config", "merge.tool", "smoketool"]).await;
    git(&repo, &["config", "mergetool.smoketool.cmd", ALL4]).await;

    let plan = gud_git::merge_tool_launch(&e, &repo, None, "a.txt").await.unwrap();
    assert_eq!(plan.program, "echo");
    assert_eq!(plan.label, "smoketool");
    assert_eq!(plan.args.len(), 4);

    // $LOCAL = stage 2 (ours), $REMOTE = stage 3 (theirs), materialised
    // with the repo file's extension.
    let ours = std::fs::read(&plan.args[0]).unwrap();
    assert_eq!(ours, b"ours content");
    assert_eq!(Path::new(&plan.args[0]).file_name().unwrap(), "ours.txt");
    let theirs = std::fs::read(&plan.args[1]).unwrap();
    assert_eq!(theirs, b"theirs content");
    assert_eq!(Path::new(&plan.args[1]).file_name().unwrap(), "theirs.txt");
    // $BASE = stage 1.
    let base = std::fs::read(&plan.args[2]).unwrap();
    assert_eq!(base, b"base content");
    assert_eq!(Path::new(&plan.args[2]).file_name().unwrap(), "base.txt");
    // $MERGED = the real worktree path (markers intact; tool writes here).
    assert_eq!(Path::new(&plan.args[3]), repo.join("a.txt").as_path());
    let worktree = std::fs::read(repo.join("a.txt")).unwrap();
    assert!(String::from_utf8_lossy(&worktree).contains("<<<<<<<"), "fixture must carry markers");
    cleanup(&plan);
}

#[tokio::test]
async fn merge_tool_theirs_side_is_byte_exact_for_binary() {
    // BOM-prefixed + NUL + invalid-UTF-8 content: git cat-file -p must
    // deliver it verbatim (run_bytes contract).
    let binary: &[u8] = &[0xFF, 0xFE, 0x00, 0x41, 0xC3, 0x28];
    let (_tmp, repo) = uu_conflict(binary).await;
    let e = exec();
    git(&repo, &["config", "merge.tool", "smoketool"]).await;
    git(&repo, &["config", "mergetool.smoketool.cmd", ALL4]).await;

    let plan = gud_git::merge_tool_launch(&e, &repo, None, "a.txt").await.unwrap();
    let theirs = std::fs::read(&plan.args[1]).unwrap();
    cleanup(&plan);
    assert_eq!(theirs, binary, "stage blob must round-trip byte-exact");
}

#[tokio::test]
async fn merge_tool_aa_conflict_has_empty_base() {
    let (_tmp, repo) = aa_conflict().await;
    let e = exec();
    git(&repo, &["config", "merge.tool", "smoketool"]).await;
    git(&repo, &["config", "mergetool.smoketool.cmd", ALL4]).await;

    let plan = gud_git::merge_tool_launch(&e, &repo, None, "c.txt").await.unwrap();
    assert_eq!(plan.args.len(), 4);
    // AA shape (probe-verified): stages 2/3 only -> $BASE expands to "".
    assert_eq!(plan.args[2], "", "add/add has no base stage");
    assert_eq!(std::fs::read(&plan.args[0]).unwrap(), b"ours c");
    assert_eq!(std::fs::read(&plan.args[1]).unwrap(), b"theirs c");
    cleanup(&plan);
}

#[tokio::test]
async fn guitool_wins_over_tool() {
    let (_tmp, repo) = uu_conflict(b"theirs content").await;
    let e = exec();
    git(&repo, &["config", "merge.tool", "tool_two"]).await;
    git(&repo, &["config", "mergetool.tool_two.cmd", "echo TOOL $LOCAL"]).await;
    git(&repo, &["config", "merge.guitool", "gui_one"]).await;
    git(&repo, &["config", "mergetool.gui_one.cmd", "echo GUI $LOCAL"]).await;

    let plan = gud_git::merge_tool_launch(&e, &repo, None, "a.txt").await.unwrap();
    cleanup(&plan);
    assert_eq!(plan.label, "gui_one");
    assert_eq!(plan.program, "echo");
    assert_eq!(plan.args[0], "GUI"); // literal $LOCAL expansion of the GUI template
}

#[tokio::test]
async fn named_tool_without_cmd_is_an_actionable_error() {
    let (_tmp, repo) = uu_conflict(b"theirs content").await;
    let e = exec();
    git(&repo, &["config", "merge.tool", "ghost"]).await;

    let err = gud_git::merge_tool_launch(&e, &repo, None, "a.txt").await.unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("mergetool.ghost.cmd"), "guidance missing: {msg}");
}

#[tokio::test]
async fn no_config_at_all_is_an_actionable_error() {
    let (_tmp, repo) = uu_conflict(b"theirs content").await;
    // Hermetic exec: no ambient merge.tool/guitool from the dev machine.
    let e = exec();
    let err = gud_git::merge_tool_launch(&e, &repo, None, "a.txt").await.unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("no merge tool configured"), "guidance missing: {msg}");
    assert!(msg.contains("Settings"), "must point at the UI: {msg}");
}

#[tokio::test]
async fn override_name_uses_its_cmd_and_beats_config() {
    let (_tmp, repo) = uu_conflict(b"theirs content").await;
    let e = exec();
    git(&repo, &["config", "merge.tool", "tool_two"]).await;
    git(&repo, &["config", "mergetool.tool_two.cmd", "echo TOOL $LOCAL"]).await;
    git(&repo, &["config", "mergetool.pickme.cmd", "echo PICK $LOCAL"]).await;

    let plan = gud_git::merge_tool_launch(&e, &repo, Some("pickme"), "a.txt").await.unwrap();
    cleanup(&plan);
    assert_eq!(plan.label, "pickme");
    assert_eq!(plan.args[0], "PICK");
}

#[tokio::test]
async fn override_name_without_cmd_is_an_error() {
    let (_tmp, repo) = uu_conflict(b"theirs content").await;
    let e = exec();
    let err = gud_git::merge_tool_launch(&e, &repo, Some("no_such"), "a.txt").await.unwrap_err();
    assert!(err.to_string().contains("mergetool.no_such.cmd"));
}

#[tokio::test]
async fn override_program_path_uses_convention_template() {
    let (_tmp, repo) = uu_conflict(b"theirs content").await;
    let e = exec();
    // A spaced program path must survive tokenizing (quotes in the
    // convention template).
    let prog = r"C:\Program Files\fake tool.exe";
    let plan = gud_git::merge_tool_launch(&e, &repo, Some(prog), "a.txt").await.unwrap();
    assert_eq!(plan.program, prog);
    assert_eq!(plan.label, prog);
    assert_eq!(plan.args.len(), 4);
    assert_eq!(std::fs::read(&plan.args[0]).unwrap(), b"ours content");
    assert_eq!(Path::new(&plan.args[3]), repo.join("a.txt").as_path());
    cleanup(&plan);
}

// ---- config plumbing ----

#[tokio::test]
async fn config_get_round_trips_and_missing_is_none() {
    let (_tmp, repo) = uu_conflict(b"theirs content").await;
    let e = exec();
    assert_eq!(gud_git::config_get(&e, &repo, "merge.tool").await.unwrap(), None);
    git(&repo, &["config", "merge.tool", "kdiff3"]).await;
    assert_eq!(gud_git::config_get(&e, &repo, "merge.tool").await.unwrap(), Some("kdiff3".to_string()));
    // Values with spaces + $ signs round-trip verbatim.
    let value = r#"cmd /C "tool.exe" $LOCAL $MERGED"#;
    git(&repo, &["config", "mergetool.x.cmd", value]).await;
    assert_eq!(gud_git::config_get(&e, &repo, "mergetool.x.cmd").await.unwrap(), Some(value.to_string()));
}

// ---- diff tool machinery (6d wires the UI) ----

#[tokio::test]
async fn diff_tool_worktree_vs_index() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("a.txt"), "head v").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;
    std::fs::write(repo.join("a.txt"), "worktree v").unwrap(); // index still "head v"

    let e = exec();
    git(&repo, &["config", "diff.tool", "smokediff"]).await;
    git(&repo, &["config", "difftool.smokediff.cmd", "echo \"$LOCAL\" \"$REMOTE\""]).await;

    let plan = gud_git::diff_tool_launch(&e, &repo, None, "a.txt", gud_git::DiffMode::WorktreeVsIndex)
        .await
        .unwrap();
    assert_eq!(plan.label, "smokediff");
    assert_eq!(plan.args.len(), 2);
    // $LOCAL = the worktree path as-is; $REMOTE = index blob temp.
    assert_eq!(Path::new(&plan.args[0]), repo.join("a.txt").as_path());
    assert_eq!(std::fs::read(&plan.args[1]).unwrap(), b"head v");
    cleanup(&plan);
}

#[tokio::test]
async fn diff_tool_head_vs_index_materialises_both_sides() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("a.txt"), "head v").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;
    std::fs::write(repo.join("a.txt"), "staged v").unwrap();
    git(&repo, &["add", "-A"]).await;

    let e = exec();
    git(&repo, &["config", "diff.tool", "smokediff"]).await;
    git(&repo, &["config", "difftool.smokediff.cmd", "echo \"$LOCAL\" \"$REMOTE\""]).await;

    let plan =
        gud_git::diff_tool_launch(&e, &repo, None, "a.txt", gud_git::DiffMode::HeadVsIndex).await.unwrap();
    assert_eq!(std::fs::read(&plan.args[0]).unwrap(), b"staged v"); // index side
    assert_eq!(std::fs::read(&plan.args[1]).unwrap(), b"head v"); // HEAD side
    cleanup(&plan);
}

#[tokio::test]
async fn diff_tool_missing_head_side_is_empty_arg() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    std::fs::write(repo.join("seed.txt"), "seed").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c1"]).await;
    std::fs::write(repo.join("new.txt"), "new content").unwrap();
    git(&repo, &["add", "-A"]).await; // in index, absent from HEAD

    let e = exec();
    git(&repo, &["config", "diff.tool", "smokediff"]).await;
    git(&repo, &["config", "difftool.smokediff.cmd", "echo \"$LOCAL\" \"$REMOTE\""]).await;

    let plan =
        gud_git::diff_tool_launch(&e, &repo, None, "new.txt", gud_git::DiffMode::HeadVsIndex).await.unwrap();
    assert_eq!(std::fs::read(&plan.args[0]).unwrap(), b"new content");
    assert_eq!(plan.args[1], "", "new file has no HEAD side");
    cleanup(&plan);
}

#[tokio::test]
async fn diff_tool_no_config_is_an_actionable_error() {
    let tmp = TempDir::new().unwrap();
    let repo = init_repo(&tmp).await;
    let e = exec();
    let err = gud_git::diff_tool_launch(&e, &repo, None, "a.txt", gud_git::DiffMode::WorktreeVsIndex)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("no diff tool configured"));
}

// ---- markers + Accept resolution (the tool loop's other half) ----

#[tokio::test]
async fn conflict_files_report_markers_until_resolved() {
    let (_tmp, repo) = uu_conflict(b"theirs content").await;
    let e = exec();

    let files = gud_git::conflict_files(&e, &repo).await.unwrap();
    assert_eq!(files.len(), 1);
    assert!(files[0].has_markers, "fresh merge carries markers");

    // Simulate the tool writing a resolution into the worktree.
    std::fs::write(repo.join("a.txt"), b"resolved by tool\n").unwrap();
    let files = gud_git::conflict_files(&e, &repo).await.unwrap();
    assert!(!files[0].has_markers, "resolved content has no markers");
    assert_eq!(files[0].xy, "UU", "still unmerged until staged");

    // Accept stages the worktree content as-is.
    let run = gud_git::resolve_conflict(&e, &repo, "a.txt", gud_git::ResolveStrategy::Accept).await.unwrap();
    assert_eq!(run.code, Some(0));
    assert!(gud_git::conflict_files(&e, &repo).await.unwrap().is_empty());
    let staged = git(&repo, &["cat-file", "-p", ":a.txt"]).await;
    assert_eq!(staged.trim_end(), "resolved by tool");
}
