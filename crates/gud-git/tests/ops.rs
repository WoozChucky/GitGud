//! Integration tests for the Phase 1 ops (graph feed, staging/commit,
//! branch/remote) against real fixture repos in temp dirs.
//!
//! Requires the `git` binary on PATH (same as CI). Fixture repos carry
//! repo-local `user.name`/`user.email` so commits work without any global
//! git config (CI-safe).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use gud_git::ops::log::{commits_between, count_between, log, CommitText};
use gud_git::{
    apply_patch_file, branches, checkout, commit, commit_file_sides, commit_file_statuses, commit_message,
    create_branch, delete_branch, diff_text, fetch, fetch_quietly, graph, head_branch, head_commit_oid, pull,
    push, push_head_to, remote_branches, remotes, rename_branch, set_upstream, stage, status, tags, unstage,
    working_file_sides, BranchInfo, CommitOptions, DiffTarget, GitError, GitExecutor, GraphRow, StatusEntry,
};
use tempfile::TempDir;

fn exec() -> GitExecutor {
    GitExecutor::system()
}

async fn main_branch(exec: &GitExecutor, repo: &Path) -> BranchInfo {
    branches(exec, repo).await.unwrap().into_iter().find(|b| b.name == "main").expect("main branch exists")
}

/// Raw git for fixture setup (ops under test always go through the executor).
async fn git(dir: &Path, args: &[&str]) {
    git_at(dir, args, None).await;
}

async fn git_at(dir: &Path, args: &[&str], date: Option<&str>) {
    let mut cmd = tokio::process::Command::new("git");
    cmd.args(args).current_dir(dir);
    if let Some(d) = date {
        cmd.env("GIT_AUTHOR_DATE", d).env("GIT_COMMITTER_DATE", d);
    }
    let out = cmd.output().await.expect("spawn git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
}

/// Raw git that reads `input`; returns what it prints.
async fn git_with_input(dir: &Path, args: &[&str], input: &[u8]) -> String {
    use tokio::io::AsyncWriteExt;
    let mut child = tokio::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn git");
    child.stdin.take().unwrap().write_all(input).await.unwrap();
    let out = child.wait_with_output().await.unwrap();
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// Fixture history (fixed dates keep ordering deterministic):
///
/// ```text
///                 f1 --- f2            (feature, off c3)
///                /             \
/// c1 --- c2 --- c3 --- c4 ----- m      (main; HEAD = merge commit)
///   ^
///   tag v1.0
/// ```
///
/// `c4` exists so the merge is a real merge commit, not a fast-forward.
async fn fixture() -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().to_path_buf();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    git(&repo, &["config", "user.name", "Test Author"]).await;
    git(&repo, &["config", "user.email", "author@test.invalid"]).await;
    git(&repo, &["config", "commit.gpgsign", "false"]).await;

    std::fs::write(repo.join("c1.txt"), "one").unwrap();
    git(&repo, &["add", "-A"]).await;
    git_at(&repo, &["commit", "-q", "-m", "c1"], Some("2024-01-01T00:00:00+00:00")).await;
    git(&repo, &["tag", "v1.0"]).await;
    git_at(&repo, &["commit", "-q", "--allow-empty", "-m", "c2"], Some("2024-01-02T00:00:00+00:00")).await;
    git_at(&repo, &["commit", "-q", "--allow-empty", "-m", "c3"], Some("2024-01-03T00:00:00+00:00")).await;
    git(&repo, &["checkout", "-q", "-b", "feature"]).await;
    git(&repo, &["checkout", "-q", "main"]).await;
    git_at(&repo, &["commit", "-q", "--allow-empty", "-m", "c4"], Some("2024-01-04T00:00:00+00:00")).await;
    git(&repo, &["checkout", "-q", "feature"]).await;
    git_at(&repo, &["commit", "-q", "--allow-empty", "-m", "f1"], Some("2024-01-05T00:00:00+00:00")).await;
    git_at(&repo, &["commit", "-q", "--allow-empty", "-m", "f2"], Some("2024-01-06T00:00:00+00:00")).await;
    git(&repo, &["checkout", "-q", "main"]).await;
    git_at(&repo, &["merge", "-m", "m", "feature"], Some("2024-01-07T00:00:00+00:00")).await;
    (tmp, repo)
}

fn rows_by_subject(feed: &gud_git::GraphFeed) -> HashMap<&str, &GraphRow> {
    feed.rows.iter().map(|r| (r.subject.as_str(), r)).collect()
}

#[tokio::test]
async fn graph_feed_layout_and_refs() {
    let (_tmp, repo) = fixture().await;
    let feed = graph(&exec(), &repo, None, &[]).await.unwrap();

    assert_eq!(feed.head_branch.as_deref(), Some("main"));
    assert!(feed.head_oid.is_some());
    assert_eq!(feed.rows.len(), 7, "c1 c2 c3 c4 f1 f2 m");

    let by_subject = rows_by_subject(&feed);

    // HEAD row is the merge commit, decorated with its branch.
    let m = by_subject["m"];
    assert!(m.is_head);
    assert_eq!(m.parents.len(), 2);
    assert!(m.refs.iter().any(|r| r.kind == "branch" && r.name == "main"));

    // Spine (first-parent chain from HEAD) owns lane 0.
    for s in ["m", "c4", "c3", "c2", "c1"] {
        assert_eq!(by_subject[s].lane, 0, "{s} should be on the spine");
    }
    // The side branch forks right of the spine and stays together.
    let f1 = by_subject["f1"].lane;
    let f2 = by_subject["f2"].lane;
    assert!(f1 > 0 && f2 > 0, "feature must render right of the spine");
    assert_eq!(f1, f2);
    // Lightweight tag decorates the root commit.
    assert!(by_subject["c1"].refs.iter().any(|r| r.kind == "tag" && r.name == "v1.0"));

    // Edge lanes always agree with the row lanes they reference.
    let lane_of: HashMap<&str, u32> = feed.rows.iter().map(|r| (r.oid.as_str(), r.lane)).collect();
    for e in &feed.edges {
        assert_eq!(lane_of[e.from_oid.as_str()], e.from_lane, "edge from {}", e.from_oid);
        assert_eq!(lane_of[e.to_oid.as_str()], e.to_lane, "edge to {}", e.to_oid);
    }
    // Every parent edge is drawn exactly once.
    let total_parents: usize = feed.rows.iter().map(|r| r.parents.len()).sum();
    assert_eq!(feed.edges.len(), total_parents);

    // The merge edge crosses lanes (feature tip → spine).
    let oid_m = m.oid.clone();
    let oid_f2 = by_subject["f2"].oid.clone();
    assert!(
        feed.edges.iter().any(|e| e.from_oid == oid_f2 && e.to_oid == oid_m && e.from_lane != e.to_lane),
        "expected a lane-crossing merge edge f2 → m"
    );
}

#[tokio::test]
async fn graph_limit_leads_lines_off_the_bottom() {
    let (_tmp, repo) = fixture().await;
    let feed = graph(&exec(), &repo, Some(2), &[]).await.unwrap();
    assert_eq!(feed.rows.len(), 2);
    // The merge and one of its parents. The other parent and the grandparent
    // are not loaded, but their lines are known.
    let oids: HashSet<&str> = feed.rows.iter().map(|r| r.oid.as_str()).collect();
    assert!(feed.edges.iter().all(|e| oids.contains(e.to_oid.as_str())));
    assert_eq!(feed.edges.iter().filter(|e| oids.contains(e.from_oid.as_str())).count(), 1);
    assert_eq!(feed.edges.len(), 3);
}

#[tokio::test]
async fn unborn_repo_yields_empty_feed() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().to_path_buf();
    git(&repo, &["init", "-q", "-b", "main"]).await;

    let feed = graph(&exec(), &repo, None, &[]).await.unwrap();
    assert!(feed.rows.is_empty());
    assert!(feed.edges.is_empty());
    assert_eq!(feed.head_branch.as_deref(), Some("main"));
    assert!(feed.head_oid.is_none());
}

#[tokio::test]
async fn staging_and_commit_roundtrip() {
    let (_tmp, repo) = fixture().await;
    std::fs::write(repo.join("a.txt"), "hello").unwrap();

    // Untracked at first.
    let st = status(&exec(), &repo).await.unwrap();
    assert!(st.entries.iter().any(|e| matches!(e, StatusEntry::Untracked { path } if path == "a.txt")));

    // Stage one file → added in index.
    stage(&exec(), &repo, &["a.txt".to_string()]).await.unwrap();
    let st = status(&exec(), &repo).await.unwrap();
    let staged = st
        .entries
        .iter()
        .find(|e| matches!(e, StatusEntry::Modified { path, .. } if path == "a.txt"))
        .expect("a.txt should be staged");
    if let StatusEntry::Modified { xy, .. } = staged {
        assert!(xy.starts_with('A'), "expected added-in-index, got {xy:?}");
    }

    // Unstage → back to untracked.
    unstage(&exec(), &repo, &["a.txt".to_string()]).await.unwrap();
    let st = status(&exec(), &repo).await.unwrap();
    assert!(st.entries.iter().any(|e| matches!(e, StatusEntry::Untracked { path } if path == "a.txt")));

    // Stage + commit → clean tree, new HEAD row on the spine.
    stage(&exec(), &repo, &[]).await.unwrap(); // empty = stage all
    commit(&exec(), &repo, "add a.txt", &CommitOptions::default()).await.unwrap();
    let st = status(&exec(), &repo).await.unwrap();
    assert!(st.is_clean(), "status after commit: {:?}", st.entries);

    let feed = graph(&exec(), &repo, None, &[]).await.unwrap();
    assert_eq!(feed.rows.len(), 8);
    assert_eq!(feed.rows[0].subject, "add a.txt");
    assert!(feed.rows[0].is_head);
    assert_eq!(feed.rows[0].lane, 0);
}

/// A repository with one commit and something to commit.
async fn something_staged() -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    for (key, value) in [("user.name", "T"), ("user.email", "t@test.invalid"), ("commit.gpgsign", "false")] {
        git(&repo, &["config", key, value]).await;
    }
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "root"]).await;
    std::fs::write(repo.join("a.txt"), "one").unwrap();
    git(&repo, &["add", "-A"]).await;
    (tmp, repo)
}

/// More than Windows lets a command line hold.
fn long_message() -> String {
    let line = "Every word of it has to arrive, also this one: caf\u{e9}.\n";
    let message = format!("A long story\n\n{}", line.repeat(40_000 / line.chars().count() + 1));
    assert!(message.chars().count() > 40_000);
    message
}

#[tokio::test]
async fn a_long_commit_message_arrives_whole() {
    let (_tmp, repo) = something_staged().await;
    let message = long_message();
    commit(&exec(), &repo, &message, &CommitOptions::default()).await.unwrap();
    assert_eq!(commit_message(&exec(), &repo, "HEAD").await.unwrap(), message.trim_end());

    let amended = message.replace("story", "tale");
    let options = CommitOptions { amend: true, message_only: true, ..Default::default() };
    commit(&exec(), &repo, &amended, &options).await.unwrap();
    assert_eq!(commit_message(&exec(), &repo, "HEAD").await.unwrap(), amended.trim_end());
}

/// Whatever the user has set for cleaning up messages, one written in GitGud
/// becomes what `git commit -m` makes of it.
#[tokio::test]
async fn a_message_is_cleaned_up_like_one_on_the_command_line() {
    let (_tmp, repo) = something_staged().await;
    let message = "\n\nsubject  \n\n\n# a line with a hash\n#123 is fixed\n\n\
        # ------------------------ >8 ------------------------\nlast\n\n";
    let raw = async || git_with_input(&repo, &["cat-file", "commit", "HEAD"], b"").await;
    let text = |raw: String| raw.split_once("\n\n").map(|(_, text)| text.to_string()).unwrap();
    for cleanup in ["", "default", "whitespace", "strip", "scissors", "verbatim"] {
        if !cleanup.is_empty() {
            git(&repo, &["config", "commit.cleanup", cleanup]).await;
        }
        git(&repo, &["commit", "-q", "--allow-empty", "-m", message]).await;
        let expected = text(raw().await);
        let options = CommitOptions { allow_empty: true, ..Default::default() };
        commit(&exec(), &repo, message, &options).await.unwrap();
        assert_eq!(text(raw().await), expected, "commit.cleanup = {cleanup:?}");
        assert_eq!(expected.contains("# a line with a hash"), cleanup != "strip", "{cleanup:?}: {expected}");
    }
    // Nothing left of it is still no message.
    git(&repo, &["config", "commit.cleanup", "default"]).await;
    let options = CommitOptions { allow_empty: true, ..Default::default() };
    let refused = commit(&exec(), &repo, " \n", &options).await;
    assert!(
        matches!(&refused, Err(GitError::Failed { stderr, .. }) if stderr.contains("empty commit message"))
    );
}

/// Git runs the hook before it reads the message. What the hook prints and
/// the message are both more than a pipe holds.
#[tokio::test]
async fn a_hook_that_talks_a_lot_does_not_stop_a_long_message() {
    let (tmp, repo) = something_staged().await;
    let hooks = tmp.path().join("hooks");
    std::fs::create_dir(&hooks).unwrap();
    git(&repo, &["config", "core.hooksPath", &hooks.to_string_lossy()]).await;
    let hook = |end: &str| {
        let text = format!(
            "#!/bin/sh\nhead -c 300000 /dev/zero | tr '\\0' x >&2\necho >&2\necho 'the last word' >&2\n{end}\n"
        );
        std::fs::write(hooks.join("pre-commit"), text).unwrap();
    };
    let message = long_message().repeat(8);
    let commit = async || {
        let (exec, options) = (exec(), CommitOptions::default());
        let commit = commit(&exec, &repo, &message, &options);
        tokio::time::timeout(Duration::from_secs(30), commit).await.expect("both wait for each other")
    };

    hook("exit 1");
    let refused = commit().await;
    let Err(GitError::Failed { code: Some(1), stderr }) = &refused else {
        panic!("not what the hook said: {:.300}", format!("{refused:?}"))
    };
    assert!(stderr.contains("the last word"));
    hook("exit 0");
    commit().await.unwrap();
    assert_eq!(commit_message(&exec(), &repo, "HEAD").await.unwrap(), message.trim_end());
}

#[tokio::test]
async fn branch_lifecycle() {
    let (_tmp, repo) = fixture().await;

    let bs = branches(&exec(), &repo).await.unwrap();
    assert_eq!(bs.len(), 2);
    let names: Vec<&str> = bs.iter().map(|b| b.name.as_str()).collect();
    assert!(names.contains(&"main") && names.contains(&"feature"));
    assert_eq!(bs.iter().filter(|b| b.is_current).count(), 1, "exactly one current branch");
    assert!(bs.iter().find(|b| b.name == "main").unwrap().is_current);

    // Create + delete.
    create_branch(&exec(), &repo, "hotfix", None).await.unwrap();
    assert_eq!(branches(&exec(), &repo).await.unwrap().len(), 3);
    delete_branch(&exec(), &repo, "hotfix", false).await.unwrap();
    assert_eq!(branches(&exec(), &repo).await.unwrap().len(), 2);

    // Checkout switches HEAD (and back).
    checkout(&exec(), &repo, "feature").await.unwrap();
    assert_eq!(head_branch(&exec(), &repo).await.unwrap().as_deref(), Some("feature"));
    checkout(&exec(), &repo, "main").await.unwrap();
    assert_eq!(head_branch(&exec(), &repo).await.unwrap().as_deref(), Some("main"));
}

#[tokio::test]
async fn remote_push_fetch_and_tracking() {
    let (_tmp, repo) = fixture().await;
    let origin_tmp = TempDir::new().unwrap();
    let origin = origin_tmp.path().join("origin.git");
    git(origin_tmp.path(), &["init", "-q", "--bare", "-b", "main", "origin.git"]).await;

    exec().run_ok(&repo, &["remote", "add", "origin", origin.to_str().unwrap()]).await.unwrap();
    let rs = remotes(&exec(), &repo).await.unwrap();
    assert_eq!(rs.len(), 1);
    assert_eq!(rs[0].name, "origin");

    // Push with upstream → tracking info appears, 0/0.
    push(&exec(), &repo, "origin", "main", true).await.unwrap();
    let m = main_branch(&exec(), &repo).await;
    assert_eq!(m.upstream.as_deref(), Some("origin/main"));
    assert_eq!((m.ahead, m.behind), (0, 0));

    // Local commit → ahead 1; fetch/pull stay clean.
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "ahead"]).await;
    assert_eq!(main_branch(&exec(), &repo).await.ahead, 1);
    fetch(&exec(), &repo, "origin").await.unwrap();
    fetch(&exec(), &repo, "").await.unwrap(); // --all --prune
    pull(&exec(), &repo).await.unwrap();
    let m = main_branch(&exec(), &repo).await;
    assert_eq!(m.ahead, 1);
    assert_eq!(m.behind, 0);
}

#[tokio::test]
async fn quiet_fetch_brings_new_commits_and_leaves_fetch_head_alone() {
    let (tmp, repo) = fixture().await;
    let work = tmp.path().join("work");
    git(tmp.path(), &["clone", "-q", repo.to_str().unwrap(), work.to_str().unwrap()]).await;
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "news"]).await;
    fetch_quietly(&exec(), &work, Duration::from_secs(30)).await.unwrap();
    assert_eq!(main_branch(&exec(), &work).await.behind, 1);
    assert!(!work.join(".git/FETCH_HEAD").exists());
}

#[tokio::test]
async fn quiet_fetch_never_asks_and_never_hangs() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (tmp, repo) = fixture().await;
    let server = |answers: bool| async move {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/x.git", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let mut open = Vec::new();
            while let Ok((mut socket, _)) = listener.accept().await {
                if answers {
                    let _ = socket.read(&mut [0u8; 4096]).await;
                    let reply = "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = socket.write_all(reply.as_bytes()).await;
                } else {
                    open.push(socket);
                }
            }
        });
        url
    };
    // Running this would fail with its name in git's output.
    let asking = exec()
        .with_askpass(gud_git::AskpassConfig { bin: "the-prompt".into(), socket_port: None })
        // Git Credential Manager notes every server in the user's settings.
        .with_env("GIT_CONFIG_GLOBAL", tmp.path().join("settings").to_string_lossy());

    git(&repo, &["remote", "add", "origin", &server(true).await]).await;
    let error = fetch_quietly(&asking, &repo, Duration::from_secs(30)).await.unwrap_err().to_string();
    assert!(error.contains("could not read Username"), "{error}");
    assert!(!error.contains("the-prompt"), "{error}");

    git(&repo, &["remote", "set-url", "origin", &server(false).await]).await;
    let started = std::time::Instant::now();
    let error = fetch_quietly(&asking, &repo, Duration::from_secs(1)).await.unwrap_err().to_string();
    assert!(error.contains("no answer"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
}

#[tokio::test]
async fn remote_branches_listing() {
    let (_tmp, repo) = fixture().await;
    let origin_tmp = TempDir::new().unwrap();
    let origin = origin_tmp.path().join("origin.git");
    git(origin_tmp.path(), &["init", "-q", "--bare", "-b", "main", "origin.git"]).await;
    exec().run_ok(&repo, &["remote", "add", "origin", origin.to_str().unwrap()]).await.unwrap();

    // No refs/remotes yet.
    assert!(remote_branches(&exec(), &repo).await.unwrap().is_empty());

    push(&exec(), &repo, "origin", "main", true).await.unwrap();
    push(&exec(), &repo, "origin", "feature", false).await.unwrap();

    let rb = remote_branches(&exec(), &repo).await.unwrap();
    let names: Vec<&str> = rb.iter().map(|r| r.name.as_str()).collect();
    assert!(names.contains(&"main") && names.contains(&"feature"));
    assert!(!names.contains(&"HEAD"), "origin/HEAD alias skipped");
    assert!(rb.iter().all(|r| r.remote == "origin"));
    let m = rb.iter().find(|r| r.name == "main").unwrap();
    assert_eq!(m.subject, "m", "fixture merge commit subject");
    assert_eq!(
        m.oid,
        head_commit_oid(&exec(), &repo).await.unwrap().unwrap(),
        "main tracking ref matches HEAD oid"
    );
}

/// 7d: hidden local branches drop out of the graph walk. The
/// fixture's `feature` commits are reachable from the HEAD merge, so the
/// exclusion is proven with a side branch whose tip is reachable from
/// nothing else: hiding it removes its unique commit, while the HEAD spine,
/// the head marker and the tag decoration survive the re-walk.
#[tokio::test]
async fn graph_excludes_hidden_branch() {
    let (_tmp, repo) = fixture().await;
    // solo branches off HEAD (the merge `m`); s1 is reachable from solo only.
    git(&repo, &["checkout", "-q", "-b", "solo"]).await;
    git_at(&repo, &["commit", "-q", "--allow-empty", "-m", "s1"], Some("2024-01-08T00:00:00+00:00")).await;
    git(&repo, &["checkout", "-q", "main"]).await;

    // An annotated tag labels its commit; refs of other tools stay out.
    git(&repo, &["tag", "-a", "v2.0", "-m", "two", "main"]).await;
    git(&repo, &["checkout", "-q", "--detach"]).await;
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "backup"]).await;
    git(&repo, &["update-ref", "refs/backup/x", "HEAD"]).await;
    git(&repo, &["checkout", "-q", "main"]).await;

    // Baseline: every branch is walked.
    let all = graph(&exec(), &repo, None, &[]).await.unwrap();
    let subjects: Vec<&str> = all.rows.iter().map(|r| r.subject.as_str()).collect();
    assert!(subjects.contains(&"s1"), "baseline walks every ref: {subjects:?}");
    assert_eq!(subjects.len(), 8, "c1 c2 c3 c4 f1 f2 m s1");
    let m = all.rows.iter().find(|r| r.subject == "m").unwrap();
    assert!(m.refs.iter().any(|r| r.name == "v2.0" && r.kind == "tag"), "{:?}", m.refs);

    // Hide solo: its unique commit leaves; everything reachable elsewhere stays.
    let hidden = graph(&exec(), &repo, None, &["solo".to_string()]).await.unwrap();
    let subjects: Vec<&str> = hidden.rows.iter().map(|r| r.subject.as_str()).collect();
    assert!(!subjects.contains(&"s1"), "hidden branch tip gone: {subjects:?}");
    assert_eq!(subjects.len(), 7, "only s1 was solo-only");
    assert!(hidden.rows.iter().any(|r| r.is_head), "HEAD marker survives");
    let c1 = hidden.rows.iter().find(|r| r.subject == "c1").unwrap();
    assert!(
        c1.refs.iter().any(|r| r.name == "v1.0" && r.kind == "tag"),
        "tag decoration survives the re-walk"
    );
}

/// Git can be set to print what it thinks of a signature before each commit.
#[tokio::test]
async fn graph_reads_signed_commits_when_git_prints_signatures() {
    let (_tmp, repo) = fixture().await;
    git(&repo, &["config", "log.showSignature", "true"]).await;
    let tree = git_with_input(&repo, &["rev-parse", "HEAD^{tree}"], b"").await;
    let head = git_with_input(&repo, &["rev-parse", "HEAD"], b"").await;
    let signed = format!(
        "tree {tree}\nparent {head}\nauthor S <s@test.invalid> 1800000000 +0000\n\
         committer S <s@test.invalid> 1800000000 +0000\n\
         gpgsig -----BEGIN SSH SIGNATURE-----\n AAAA\n -----END SSH SIGNATURE-----\n\nsigned\n"
    );
    let args = ["hash-object", "-t", "commit", "-w", "--stdin"];
    let signed = git_with_input(&repo, &args, signed.as_bytes()).await;
    git(&repo, &["update-ref", "refs/heads/main", &signed]).await;

    for hidden in [vec![], vec!["feature".to_string()]] {
        let feed = graph(&exec(), &repo, None, &hidden).await.unwrap();
        assert_eq!((feed.rows.len(), &feed.rows[0].oid), (8, &signed));
        assert!(feed.rows[0].is_head);
        assert_eq!((feed.rows[0].lane, feed.rows[1].lane), (0, 0));
    }
}

/// `main` with one commit, and the unmerged branches `other` and `solo` with
/// one more each.
async fn unmerged_branches() -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().to_path_buf();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    git(&repo, &["config", "user.name", "Test Author"]).await;
    git(&repo, &["config", "user.email", "author@test.invalid"]).await;
    git(&repo, &["config", "commit.gpgsign", "false"]).await;
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "on main"]).await;
    for branch in ["other", "solo"] {
        git(&repo, &["checkout", "-q", "-b", branch, "main"]).await;
        git(&repo, &["commit", "-q", "--allow-empty", "-m", &format!("on {branch}")]).await;
    }
    git(&repo, &["checkout", "-q", "main"]).await;
    (tmp, repo)
}

fn subjects(feed: &gud_git::GraphFeed) -> Vec<&str> {
    feed.rows.iter().map(|r| r.subject.as_str()).collect()
}

#[tokio::test]
async fn hiding_a_branch_keeps_the_others() {
    let (_tmp, repo) = unmerged_branches().await;
    let feed = graph(&exec(), &repo, None, &["solo".to_string()]).await.unwrap();
    let subjects = subjects(&feed);
    assert!(subjects.contains(&"on other") && !subjects.contains(&"on solo"), "{subjects:?}");
    assert!(subjects.contains(&"on main"), "{subjects:?}");
}

/// Git calls such a branch `heads/<name>`, and so does the sidebar.
#[tokio::test]
async fn branches_named_like_a_tag_are_shown_and_hidden() {
    let (_tmp, repo) = unmerged_branches().await;
    for name in ["other", "solo"] {
        git(&repo, &["tag", name, "main"]).await;
    }
    let listed = branches(&exec(), &repo).await.unwrap();
    let solo = listed.iter().find(|b| b.name.ends_with("solo")).unwrap().name.clone();
    let feed = graph(&exec(), &repo, None, &[solo]).await.unwrap();
    let subjects = subjects(&feed);
    assert!(subjects.contains(&"on other") && !subjects.contains(&"on solo"), "{subjects:?}");
}

/// Together their names are longer than a Windows command line may be.
#[tokio::test]
async fn a_hidden_branch_with_thousands_of_others_still_loads() {
    let (_tmp, repo) = unmerged_branches().await;
    let refs: String =
        (0..3000).map(|n| format!("create refs/heads/feature/number-{n:04} refs/heads/main\n")).collect();
    git_with_input(&repo, &["update-ref", "--stdin"], refs.as_bytes()).await;
    let feed = graph(&exec(), &repo, None, &["solo".to_string()]).await.unwrap();
    let subjects = subjects(&feed);
    assert!(subjects.contains(&"on other") && !subjects.contains(&"on solo"), "{subjects:?}");
    // All of them label the one commit, next to main.
    let main = feed.rows.iter().find(|r| r.subject == "on main").unwrap();
    assert_eq!(main.refs.len(), 3001);
}

/// A commit after `main`. Other tools and old versions of Git wrote text in
/// the encoding of the system without saying so.
async fn badly_encoded_commit(repo: &Path) -> String {
    let tree = git_with_input(repo, &["rev-parse", "main^{tree}"], b"").await;
    let parent = git_with_input(repo, &["rev-parse", "main"], b"").await;
    let mut raw = format!(
        "tree {tree}\nparent {parent}\nauthor A <a@test.invalid> 1700000000 +0000\n\
         committer A <a@test.invalid> 1700000000 +0000\n\ncaf"
    )
    .into_bytes();
    raw.extend(b"\xE9\n");
    git_with_input(repo, &["hash-object", "-t", "commit", "-w", "--literally", "--stdin"], &raw).await
}

#[tokio::test]
async fn one_badly_encoded_commit_does_not_hide_the_graph() {
    let (_tmp, repo) = unmerged_branches().await;
    let oid = badly_encoded_commit(&repo).await;
    git(&repo, &["update-ref", "refs/heads/main", &oid]).await;
    git(&repo, &["branch", "-q", "-D", "other"]).await;

    // Read with a hidden branch, then without any.
    for hidden in [vec!["solo".to_string()], vec![]] {
        if hidden.is_empty() {
            git(&repo, &["branch", "-q", "-D", "solo"]).await;
        }
        let feed = graph(&exec(), &repo, None, &hidden).await.unwrap();
        assert_eq!(feed.rows.len(), 2);
        assert!(feed.rows[0].subject.contains('\u{FFFD}'), "{}", feed.rows[0].subject);
        assert_eq!(feed.rows[1].subject, "on main");
    }
    // The window loads the graph together with the branches, and shows
    // neither when one of them fails.
    let main = main_branch(&exec(), &repo).await;
    assert!(main.subject.contains('\u{FFFD}'), "{}", main.subject);
}

#[tokio::test]
async fn one_badly_encoded_commit_does_not_hide_remote_branches_or_tags() {
    let (_tmp, repo) = unmerged_branches().await;
    let oid = badly_encoded_commit(&repo).await;
    git(&repo, &["update-ref", "refs/remotes/origin/main", &oid]).await;
    git(&repo, &["update-ref", "refs/remotes/origin/other", "other"]).await;
    git(&repo, &["tag", "odd", &oid]).await;
    git(&repo, &["tag", "plain", "main"]).await;

    let remote = remote_branches(&exec(), &repo).await;
    let tags = tags(&exec(), &repo).await;
    let remote: Vec<_> = remote.unwrap().into_iter().map(|b| (b.name, b.subject)).collect();
    let tags: Vec<_> = tags.unwrap().into_iter().map(|t| (t.name, t.subject)).collect();
    let pair = |name: &str, subject: &str| (name.to_string(), subject.to_string());
    assert_eq!(remote, [pair("main", "caf\u{FFFD}"), pair("other", "on other")]);
    assert_eq!(tags, [pair("odd", "caf\u{FFFD}"), pair("plain", "on main")]);
}

#[tokio::test]
async fn remote_branches_and_tags_that_cannot_be_read_are_an_error() {
    let (_tmp, repo) = unmerged_branches().await;
    let lost = git_with_input(&repo, &["rev-parse", "solo"], b"").await;
    git(&repo, &["update-ref", "refs/remotes/origin/solo", &lost]).await;
    git(&repo, &["tag", "lost", &lost]).await;
    let object = repo.join(".git/objects").join(&lost[..2]).join(&lost[2..]);
    std::fs::rename(object, repo.join("lost")).unwrap();
    let remote = remote_branches(&exec(), &repo).await;
    assert!(matches!(remote, Err(GitError::Failed { .. })), "{remote:?}");
    let tags = tags(&exec(), &repo).await;
    assert!(matches!(tags, Err(GitError::Failed { .. })), "{tags:?}");
}

/// Git cannot tell whether HEAD then means the commit or the file.
#[tokio::test]
async fn a_file_named_head_does_not_hide_the_graph() {
    let (_tmp, repo) = unmerged_branches().await;
    std::fs::write(repo.join("HEAD"), "a file").unwrap();
    for (hidden, rows) in [(vec![], 3), (vec!["solo".to_string()], 2)] {
        let feed = graph(&exec(), &repo, Some(10), &hidden).await;
        assert_eq!(feed.unwrap().rows.len(), rows, "hidden: {hidden:?}");
    }
}

#[tokio::test]
async fn names_in_the_graph_are_readable_whatever_encoding_git_prints() {
    let (_tmp, repo) = unmerged_branches().await;
    git(&repo, &["config", "user.name", "Zoë Čapek"]).await;
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "café"]).await;
    git(&repo, &["config", "i18n.logOutputEncoding", "ISO-8859-2"]).await;
    for hidden in [vec![], vec!["solo".to_string()]] {
        let feed = graph(&exec(), &repo, None, &hidden).await.unwrap();
        let head = feed.rows.iter().find(|row| row.is_head).unwrap();
        assert_eq!((head.author_name.as_str(), head.subject.as_str()), ("Zoë Čapek", "café"));
    }
}

#[tokio::test]
async fn one_badly_encoded_commit_does_not_hide_the_log() {
    let (_tmp, repo) = unmerged_branches().await;
    let oid = badly_encoded_commit(&repo).await;
    git(&repo, &["update-ref", "refs/heads/main", &oid]).await;
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "after it"]).await;
    let shown = |subjects: Vec<&str>| {
        assert_eq!(subjects[0], "after it");
        assert!(subjects[1].contains('\u{FFFD}'), "{subjects:?}");
    };
    let entries = log(&exec(), &repo, None).await.unwrap();
    assert_eq!((entries.len(), entries[2].subject.as_str()), (3, "on main"));
    shown(entries.iter().map(|entry| entry.subject.as_str()).collect());
    let texts = commits_between(&exec(), &repo, "main~2", "main", 10).await.unwrap();
    assert_eq!(texts.len(), 2);
    shown(texts.iter().map(|text| text.subject.as_str()).collect());
}

#[tokio::test]
async fn the_log_is_readable_whatever_encoding_git_prints() {
    let (_tmp, repo) = unmerged_branches().await;
    git(&repo, &["config", "user.name", "Zoë Čapek"]).await;
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "café", "-m", "kávé"]).await;
    git(&repo, &["config", "i18n.logOutputEncoding", "ISO-8859-2"]).await;
    // Git prints UTF-8 anyway when a text has a letter the encoding lacks.
    let entry = log(&exec(), &repo, Some(1)).await.unwrap().remove(0);
    assert_eq!((entry.author_name.as_str(), entry.subject.as_str()), ("Zoë Čapek", "café"));
    let texts = commits_between(&exec(), &repo, "main~1", "main", 10).await.unwrap();
    assert_eq!(texts, [CommitText { subject: "café".into(), body: "kávé".into() }]);
}

/// What Git printed before it gave up is not a history.
#[tokio::test]
async fn a_history_that_cannot_be_read_is_an_error() {
    let (_tmp, repo) = unmerged_branches().await;
    let lost = git_with_input(&repo, &["rev-parse", "main"], b"").await;
    git(&repo, &["checkout", "-q", "other"]).await;
    git(&repo, &["branch", "-q", "-D", "main"]).await;
    let object = repo.join(".git/objects").join(&lost[..2]).join(&lost[2..]);
    std::fs::rename(object, repo.join("lost")).unwrap();
    for hidden in [vec![], vec!["solo".to_string()]] {
        let result = graph(&exec(), &repo, None, &hidden).await;
        assert!(matches!(result, Err(GitError::Failed { .. })), "hidden: {hidden:?}, {result:?}");
    }
}

#[tokio::test]
async fn the_graph_of_a_repository_without_commits_is_empty() {
    let tmp = TempDir::new().unwrap();
    git(tmp.path(), &["init", "-q", "-b", "main"]).await;
    for hidden in [vec![], vec!["main".to_string()], vec!["solo".to_string()]] {
        let feed = graph(&exec(), tmp.path(), None, &hidden).await.unwrap();
        assert!(feed.rows.is_empty() && feed.edges.is_empty(), "hidden: {hidden:?}");
        assert!(feed.head_oid.is_none());
    }
}

#[tokio::test]
async fn diff_targets_and_path_filter() {
    let (_tmp, repo) = fixture().await;
    std::fs::write(repo.join("c1.txt"), "changed").unwrap();

    // Worktree vs index sees the edit; index vs HEAD does not (yet).
    let d = diff_text(&exec(), &repo, DiffTarget::Unstaged, None).await.unwrap();
    assert!(d.contains("-one"), "unstaged diff should show the old line:\n{d}");
    assert!(d.contains("+changed"));
    let d = diff_text(&exec(), &repo, DiffTarget::Staged, None).await.unwrap();
    assert!(d.trim().is_empty(), "nothing staged yet: {d}");

    stage(&exec(), &repo, &["c1.txt".to_string()]).await.unwrap();
    let d = diff_text(&exec(), &repo, DiffTarget::Staged, None).await.unwrap();
    assert!(d.contains("+changed"), "staged diff should show the edit:\n{d}");

    commit(&exec(), &repo, "change c1", &CommitOptions::default()).await.unwrap();
    let head = head_commit_oid(&exec(), &repo).await.unwrap().expect("HEAD exists");
    let d = diff_text(&exec(), &repo, DiffTarget::Commit(&head), None).await.unwrap();
    assert!(d.contains("change c1"), "commit diff carries the subject:\n{d}");
    assert!(d.contains("+changed"));

    // Amending replaces the last commit: its change and the staged one.
    std::fs::write(repo.join("c1.txt"), "changed again").unwrap();
    stage(&exec(), &repo, &["c1.txt".to_string()]).await.unwrap();
    let d = diff_text(&exec(), &repo, DiffTarget::Amended, None).await.unwrap();
    assert!(d.contains("-one") && d.contains("+changed again"), "{d}");

    // Path filter limits output to the one file.
    let d = diff_text(&exec(), &repo, DiffTarget::Commit(&head), Some("c1.txt")).await.unwrap();
    assert!(d.contains("c1.txt"));
}

/// Pictures come as bytes, through Git LFS pointers whose objects are there.
#[tokio::test]
async fn image_sides_are_bytes_also_behind_lfs_pointers() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().to_path_buf();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    git(&repo, &["config", "user.name", "Test Author"]).await;
    git(&repo, &["config", "user.email", "author@test.invalid"]).await;
    git(&repo, &["config", "commit.gpgsign", "false"]).await;
    let picture = [0x89, b'P', b'N', b'G', 0, 1, 2, 0xff];
    std::fs::write(repo.join("a.png"), picture).unwrap();
    let oid = "ab".repeat(32);
    let pointer = format!("version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize 8\n");
    std::fs::write(repo.join("lfs.png"), &pointer).unwrap();
    std::fs::write(repo.join("gone.png"), pointer.replace(&oid, &"cd".repeat(32))).unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "pictures"]).await;
    let objects = repo.join(".git/lfs/objects/ab/ab");
    std::fs::create_dir_all(&objects).unwrap();
    std::fs::write(objects.join(&oid), b"real picture").unwrap();
    let side = |file: &'static str| {
        let repo = repo.clone();
        async move {
            gud_git::image_sides(&exec(), &repo, gud_git::ImageFrom::Commit("HEAD"), file).await.unwrap()
        }
    };
    assert_eq!(side("a.png").await, gud_git::ImageSides { old: None, new: Some(picture.to_vec()) });
    assert_eq!(side("lfs.png").await.new.as_deref(), Some(&b"real picture"[..]));
    assert_eq!(side("gone.png").await.new, None, "nothing is downloaded");
    std::fs::write(repo.join("a.png"), b"changed").unwrap();
    let sides = gud_git::image_sides(&exec(), &repo, gud_git::ImageFrom::Unstaged, "a.png").await.unwrap();
    assert_eq!((sides.old.as_deref(), sides.new.as_deref()), (Some(&picture[..]), Some(&b"changed"[..])));
    assert!(gud_git::image_sides(&exec(), &repo, gud_git::ImageFrom::Staged, "../x.png").await.is_err());
}

/// `commit_file_sides` (Phase 7 part 7e): both sides of one
/// commit's change to one file, across the four shapes — modified (both
/// sides), added (empty old), deleted (empty new), root commit (empty old).
#[tokio::test]
async fn commit_file_sides_covers_all_four_shapes() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().to_path_buf();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    git(&repo, &["config", "user.name", "Test Author"]).await;
    git(&repo, &["config", "user.email", "author@test.invalid"]).await;
    git(&repo, &["config", "commit.gpgsign", "false"]).await;

    // Root commit: keep.txt + mod.txt (v1).
    std::fs::write(repo.join("keep.txt"), "keep v1\n").unwrap();
    std::fs::write(repo.join("mod.txt"), "mod v1\n").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "root"]).await;
    let root = head_commit_oid(&exec(), &repo).await.unwrap().expect("HEAD");

    // Root-commit file: no parent -> old empty, new = content.
    let s = commit_file_sides(&exec(), &repo, &root, "keep.txt").await.unwrap();
    assert_eq!(s.old, "", "root commit has no parent side");
    assert_eq!(s.new, "keep v1\n");

    // Second commit: modify mod.txt, add new.txt, delete keep.txt.
    std::fs::write(repo.join("mod.txt"), "mod v2\n").unwrap();
    std::fs::write(repo.join("new.txt"), "new v1\n").unwrap();
    std::fs::remove_file(repo.join("keep.txt")).unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "second"]).await;
    let second = head_commit_oid(&exec(), &repo).await.unwrap().expect("HEAD");

    // Modified: old v1 -> new v2.
    let s = commit_file_sides(&exec(), &repo, &second, "mod.txt").await.unwrap();
    assert_eq!(s.old, "mod v1\n");
    assert_eq!(s.new, "mod v2\n");

    // Added: empty old, new = content.
    let s = commit_file_sides(&exec(), &repo, &second, "new.txt").await.unwrap();
    assert_eq!(s.old, "", "added file has no old side");
    assert_eq!(s.new, "new v1\n");

    // Deleted: old = content, empty new.
    let s = commit_file_sides(&exec(), &repo, &second, "keep.txt").await.unwrap();
    assert_eq!(s.old, "keep v1\n");
    assert_eq!(s.new, "", "deleted file has no new side");
}

#[tokio::test]
async fn commits_between_are_those_only_the_branch_has() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().to_path_buf();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    for (key, value) in [("user.name", "T"), ("user.email", "t@test.invalid"), ("commit.gpgsign", "false")] {
        git(&repo, &["config", key, value]).await;
    }
    let commit = |message: &'static str| {
        let repo = repo.clone();
        async move { git(&repo, &["commit", "-q", "--allow-empty", "-m", message]).await }
    };
    commit("root").await;
    git(&repo, &["checkout", "-q", "-b", "fix"]).await;
    commit("one\n\nWhy\n\nMore").await;
    commit("two").await;
    let found = commits_between(&exec(), &repo, "main", "fix", 10).await.unwrap();
    assert_eq!(
        found.iter().map(|c| (c.subject.as_str(), c.body.as_str())).collect::<Vec<_>>(),
        [("two", ""), ("one", "Why\n\nMore")]
    );
    assert_eq!(commits_between(&exec(), &repo, "main", "fix", 1).await.unwrap().len(), 1);
    assert!(commits_between(&exec(), &repo, "fix", "main", 10).await.unwrap().is_empty());
    git(&repo, &["checkout", "-q", "-b", "merged", "main"]).await;
    git(&repo, &["merge", "-q", "--no-ff", "-m", "Merge fix", "fix"]).await;
    assert!(commits_between(&exec(), &repo, "fix", "merged", 10).await.unwrap().is_empty());
    assert_eq!(count_between(&exec(), &repo, "fix", "merged").await.unwrap(), 1);
    assert_eq!(count_between(&exec(), &repo, "fix", "main").await.unwrap(), 0);
    assert!(count_between(&exec(), &repo, "--all", "fix").await.is_err());
    assert!(commits_between(&exec(), &repo, "gone", "fix", 10).await.is_err());
    assert!(commits_between(&exec(), &repo, "--output=x", "fix", 10).await.is_err());
}

#[tokio::test]
async fn working_file_sides_are_the_two_texts_a_diff_compares() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    for (key, value) in [
        ("user.name", "T"),
        ("user.email", "t@test.invalid"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        git(&repo, &["config", key, value]).await;
    }
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "root"]).await;
    std::fs::write(repo.join("a.txt"), "two\n").unwrap();
    git(&repo, &["add", "-A"]).await;
    std::fs::write(repo.join("a.txt"), "three\n").unwrap();
    std::fs::write(repo.join("new.txt"), "new\n").unwrap();
    std::fs::write(tmp.path().join("secret.txt"), "outside\n").unwrap();

    let staged = working_file_sides(&exec(), &repo, true, "a.txt").await.unwrap();
    assert_eq!((staged.old.as_str(), staged.new.as_str()), ("one\n", "two\n"));
    let unstaged = working_file_sides(&exec(), &repo, false, "a.txt").await.unwrap();
    assert_eq!((unstaged.old.as_str(), unstaged.new.as_str()), ("two\n", "three\n"));
    let untracked = working_file_sides(&exec(), &repo, false, "new.txt").await.unwrap();
    assert_eq!((untracked.old.as_str(), untracked.new.as_str()), ("", "new\n"));
    std::fs::remove_file(repo.join("a.txt")).unwrap();
    assert_eq!(working_file_sides(&exec(), &repo, false, "a.txt").await.unwrap().new, "");
    for outside in ["../secret.txt", "", "/etc/passwd"] {
        assert!(working_file_sides(&exec(), &repo, false, outside).await.is_err(), "{outside}");
    }
}

/// `commit_message` + `commit_file_statuses` (Phase 7 part 7e): the detail
/// panel's message + `N modified + M added` line. Covers
/// subject+body messages, root commits (show diffs the empty tree), the
/// M/A/D status letters, and rename detection (R keeps the new path).
#[tokio::test]
async fn commit_message_and_statuses_drive_the_detail_panel() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().to_path_buf();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    git(&repo, &["config", "user.name", "Test Author"]).await;
    git(&repo, &["config", "user.email", "author@test.invalid"]).await;
    git(&repo, &["config", "commit.gpgsign", "false"]).await;

    // Root commit: two files; message with subject + body.
    std::fs::write(repo.join("keep.txt"), "keep v1\n").unwrap();
    std::fs::write(repo.join("mod.txt"), "mod v1\n").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "root subject", "-m", "root body"]).await;
    let root = head_commit_oid(&exec(), &repo).await.unwrap().expect("HEAD");

    // Full message: subject line + blank + body (git joins -m with a blank
    // line); trailing newline trimmed.
    let msg = commit_message(&exec(), &repo, &root).await.unwrap();
    assert_eq!(msg, "root subject\n\nroot body");

    // Root-commit statuses: everything is Added (empty-tree diff).
    let mut st = commit_file_statuses(&exec(), &repo, &root).await.unwrap();
    st.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(
        st.iter().map(|f| (f.path.as_str(), f.status.as_str())).collect::<Vec<_>>(),
        vec![("keep.txt", "A"), ("mod.txt", "A")],
    );

    // Second commit: modify mod.txt, add new.txt, rename keep.txt -> moved.txt.
    std::fs::write(repo.join("mod.txt"), "mod v2\n").unwrap();
    std::fs::write(repo.join("new.txt"), "new v1\n").unwrap();
    git(&repo, &["mv", "keep.txt", "moved.txt"]).await;
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "second"]).await;
    let second = head_commit_oid(&exec(), &repo).await.unwrap().expect("HEAD");

    let mut st = commit_file_statuses(&exec(), &repo, &second).await.unwrap();
    st.sort_by(|a, b| a.path.cmp(&b.path));
    // Rename keeps the NEW path (matches commit_file_list's one-row view);
    // an identical-content rename is R100.
    assert_eq!(
        st.iter().map(|f| (f.path.as_str(), f.status.as_str())).collect::<Vec<_>>(),
        vec![("mod.txt", "M"), ("moved.txt", "R"), ("new.txt", "A")],
    );
    let msg = commit_message(&exec(), &repo, &second).await.unwrap();
    assert_eq!(msg, "second");
}

/// 7j: the graph feed decorates remote-tracking branches as
/// `remote` chips (the name keeps the `origin/` prefix) and skips the
/// symbolic `refs/remotes/*/HEAD` pointer.
#[tokio::test]
async fn graph_feed_includes_remote_chips_without_remote_head() {
    let (_tmp, repo) = fixture().await;
    let origin_tmp = TempDir::new().unwrap();
    let origin = origin_tmp.path().join("origin.git");
    git(origin_tmp.path(), &["init", "-q", "--bare", "-b", "main", "origin.git"]).await;
    exec().run_ok(&repo, &["remote", "add", "origin", origin.to_str().unwrap()]).await.unwrap();
    push(&exec(), &repo, "origin", "main", true).await.unwrap();
    push(&exec(), &repo, "origin", "feature", false).await.unwrap();
    // Fabricate the symbolic pointer explicitly: the feed must not surface it.
    git(&repo, &["update-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]).await;

    let feed = graph(&exec(), &repo, None, &[]).await.unwrap();
    let all_refs: Vec<(&str, &str)> =
        feed.rows.iter().flat_map(|r| r.refs.iter()).map(|x| (x.name.as_str(), x.kind.as_str())).collect();
    assert!(all_refs.contains(&("origin/main", "remote")), "{all_refs:?}");
    assert!(all_refs.contains(&("origin/feature", "remote")), "{all_refs:?}");
    assert!(
        !all_refs.iter().any(|(n, _)| n.ends_with("/HEAD")),
        "symbolic origin/HEAD must be skipped: {all_refs:?}"
    );
    // Local chips are unaffected.
    assert!(all_refs.contains(&("main", "branch")), "{all_refs:?}");
    assert!(all_refs.contains(&("v1.0", "tag")), "{all_refs:?}");
}

/// 7j: `push_head_to` publishes the checked-out commit onto a
/// remote branch of any name (`HEAD:refs/heads/<branch>`) without creating
/// a local branch.
#[tokio::test]
async fn push_head_to_publishes_head_under_any_name() {
    let (_tmp, repo) = fixture().await;
    let origin_tmp = TempDir::new().unwrap();
    let origin = origin_tmp.path().join("origin.git");
    git(origin_tmp.path(), &["init", "-q", "--bare", "-b", "main", "origin.git"]).await;
    exec().run_ok(&repo, &["remote", "add", "origin", origin.to_str().unwrap()]).await.unwrap();
    push(&exec(), &repo, "origin", "main", true).await.unwrap();

    let head = head_commit_oid(&exec(), &repo).await.unwrap().expect("HEAD exists");
    push_head_to(&exec(), &repo, "origin", "release").await.unwrap();

    let ls = exec().run_ok(&repo, &["ls-remote", "origin", "refs/heads/release"]).await.unwrap();
    let remote_oid = ls.stdout.split('\t').next().unwrap_or("").trim().to_string();
    assert_eq!(remote_oid, head, "remote release branch must carry HEAD");
    // No local branch was created by the push.
    let local = branches(&exec(), &repo).await.unwrap();
    let names: Vec<&str> = local.iter().map(|b| b.name.as_str()).collect();
    assert!(!names.contains(&"release"), "{names:?}");
}

/// 7k: `rename_branch` moves the ref; renaming the checked-out
/// branch moves HEAD with it.
#[tokio::test]
async fn rename_branch_moves_ref_and_head() {
    let (_tmp, repo) = fixture().await;

    // Non-current branch: only the ref moves.
    rename_branch(&exec(), &repo, "feature", "feature2").await.unwrap();
    let names: Vec<String> = branches(&exec(), &repo).await.unwrap().iter().map(|b| b.name.clone()).collect();
    assert!(names.contains(&"feature2".to_string()) && !names.contains(&"feature".to_string()));

    // Current branch: HEAD follows the new name.
    rename_branch(&exec(), &repo, "main", "trunk").await.unwrap();
    assert_eq!(
        head_branch(&exec(), &repo).await.unwrap().as_deref(),
        Some("trunk"),
        "HEAD must follow a renamed current branch"
    );
}

/// 7k: `set_upstream` records tracking without pushing.
#[tokio::test]
async fn set_upstream_records_tracking_without_pushing() {
    let (_tmp, repo) = fixture().await;
    let origin_tmp = TempDir::new().unwrap();
    let origin = origin_tmp.path().join("origin.git");
    git(origin_tmp.path(), &["init", "-q", "--bare", "-b", "main", "origin.git"]).await;
    exec().run_ok(&repo, &["remote", "add", "origin", origin.to_str().unwrap()]).await.unwrap();
    // Publish without -u: the remote ref exists but nothing tracks yet.
    push(&exec(), &repo, "origin", "feature", false).await.unwrap();
    let f = || async {
        branches(&exec(), &repo)
            .await
            .unwrap()
            .into_iter()
            .find(|b| b.name == "feature")
            .expect("feature exists")
    };
    assert_eq!(f().await.upstream, None);

    set_upstream(&exec(), &repo, "feature", "origin/feature").await.unwrap();
    assert_eq!(f().await.upstream.as_deref(), Some("origin/feature"));
}

/// 7k: `apply_patch_file` applies a patch to the
/// working tree; a bad patch fails with git's own error and applies nothing.
#[tokio::test]
async fn apply_patch_file_touches_the_worktree() {
    let (_tmp, repo) = fixture().await;
    let patch = repo.join("p.patch");
    std::fs::write(&patch, "--- a/new.txt\n+++ b/new.txt\n@@ -0,0 +1 @@\n+hello\n").unwrap();

    let run = apply_patch_file(&exec(), &repo, patch.to_str().unwrap()).await.unwrap();
    assert_eq!(run.code, Some(0));
    // Line endings follow the machine's autocrlf setting (Windows git
    // defaults convert), so compare content, not bytes.
    assert_eq!(std::fs::read_to_string(repo.join("new.txt")).unwrap().trim_end(), "hello");

    // Garbage input: the op returns git's run (the UI surfaces the reject
    // list), so the failure shows up as a non-zero code, not an Err.
    let bad = repo.join("bad.patch");
    std::fs::write(&bad, "not a patch\n").unwrap();
    let run = apply_patch_file(&exec(), &repo, bad.to_str().unwrap()).await.unwrap();
    assert_eq!(run.code, Some(128));
    assert!(!run.stderr.trim().is_empty(), "git's error must surface");
}

/// 7k: the range diff carries only the branch side —
/// the merge-base form, so commits the base gained after the fork stay out.
#[tokio::test]
async fn range_diff_carries_only_branch_side() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().to_path_buf();
    git(&repo, &["init", "-q", "-b", "main"]).await;
    git(&repo, &["config", "user.name", "Test Author"]).await;
    git(&repo, &["config", "user.email", "author@test.invalid"]).await;
    git(&repo, &["config", "commit.gpgsign", "false"]).await;
    std::fs::write(repo.join("base.txt"), "base\n").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "base"]).await;
    git(&repo, &["checkout", "-q", "-b", "feat"]).await;
    std::fs::write(repo.join("feat.txt"), "feature-side\n").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "f1"]).await;
    git(&repo, &["checkout", "-q", "main"]).await;
    std::fs::write(repo.join("main.txt"), "main-side\n").unwrap();
    git(&repo, &["add", "-A"]).await;
    git(&repo, &["commit", "-q", "-m", "c2"]).await;

    let d = diff_text(&exec(), &repo, DiffTarget::Range("main", "feat"), None).await.unwrap();
    assert!(d.contains("feature-side"), "branch side must appear: {d}");
    assert!(!d.contains("main-side"), "base-side commits must not: {d}");
}
