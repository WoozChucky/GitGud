//! The history as the native interface reads it, next to the feed that the web
//! interface and the CLI get, on real repositories in temporary folders.
//!
//! The repositories are written with `git fast-import`: thousands of commits
//! take no time, and their ids are the same everywhere.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;

use gud_git::ops::graph::{stream, stream_if_changed, GraphRow, HistoryState, Streamed};
use gud_git::{graph, GitError, GitExecutor, GraphFeed};
use gud_graph::model::{Line, RefKind};
use gud_graph::{GraphModel, Oid};
use tempfile::TempDir;

fn exec() -> GitExecutor {
    GitExecutor::system()
}

fn git(dir: &Path, args: &[&str]) -> String {
    git_with(dir, args, b"")
}

fn git_with(dir: &Path, args: &[&str], input: &[u8]) -> String {
    let mut child = Command::new("git")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn git");
    child.stdin.take().unwrap().write_all(input).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn oid_of(dir: &Path, name: &str) -> Oid {
    Oid::from_hex(&git(dir, &["rev-parse", name])).unwrap()
}

/// Commits for `git fast-import`, oldest first, named by number.
#[derive(Default)]
struct Import {
    text: Vec<u8>,
    commits: usize,
}

impl Import {
    /// A commit on `branch` (a full name) after others; returns its number.
    fn commit(&mut self, branch: &str, parents: &[usize], subject: &[u8]) -> usize {
        self.commits += 1;
        let (mark, time) = (self.commits, 1_700_000_000 + self.commits);
        let mut text = String::new();
        if parents.is_empty() {
            writeln!(text, "reset {branch}\n").unwrap();
        }
        writeln!(text, "commit {branch}\nmark :{mark}").unwrap();
        writeln!(text, "author Zoë <zoe@test.invalid> {time} +0100").unwrap();
        writeln!(text, "committer C <c@test.invalid> {time} +0000\ndata {}", subject.len()).unwrap();
        self.text.extend(text.as_bytes());
        self.text.extend(subject);
        self.text.push(b'\n');
        for (nth, parent) in parents.iter().enumerate() {
            let word = if nth == 0 { "from" } else { "merge" };
            self.text.extend(format!("{word} :{parent}\n").as_bytes());
        }
        self.commits
    }

    /// `count` commits, each on top of the last.
    fn line(&mut self, branch: &str, from: Option<usize>, count: usize) -> usize {
        let mut last = from;
        for _ in 0..count {
            let subject = format!("Commit {}", self.commits + 1);
            last = Some(self.commit(branch, &Vec::from_iter(last), subject.as_bytes()));
        }
        last.unwrap()
    }

    fn label(&mut self, name: &str, commit: usize) {
        self.text.extend(format!("reset {name}\nfrom :{commit}\n\n").as_bytes());
    }

    /// The repository, with `main` checked out.
    fn repository(&self, options: &[&str]) -> TempDir {
        let dir = TempDir::new().unwrap();
        git(dir.path(), &[&["init", "-q", "-b", "main"], options].concat());
        git_with(dir.path(), &["fast-import", "--quiet"], &self.text);
        dir
    }
}

async fn models(
    repo: &Path,
    hidden: &[String],
    limit: Option<usize>,
) -> (Result<Streamed, GitError>, Vec<Arc<GraphModel>>) {
    let mut models = Vec::new();
    let never = std::future::pending();
    let result = stream(&exec(), repo, hidden, limit, never, |model| models.push(model)).await;
    (result, models)
}

async fn last_model(repo: &Path, hidden: &[String], limit: Option<usize>) -> Arc<GraphModel> {
    let (result, models) = models(repo, hidden, limit).await;
    assert_eq!(result.unwrap(), Streamed::Finished);
    models.into_iter().next_back().unwrap()
}

/// Everything the feed says is in the model as well, and the other way round.
fn assert_same(model: &GraphModel, feed: &GraphFeed) {
    assert_eq!(model.head_branch.as_deref(), feed.head_branch.as_deref());
    assert_eq!(model.head_oid.map(|oid| oid.to_string()), feed.head_oid);
    assert_eq!(model.head_row, feed.rows.iter().position(|row| row.is_head).map(|row| row as u32));
    assert_eq!(model.len() as usize, feed.rows.len());
    let text = |oids: Vec<Oid>| oids.iter().map(Oid::to_string).collect::<Vec<_>>();
    for (at, row) in (0..).zip(&feed.rows) {
        let commit = model.commit(at).unwrap();
        assert_eq!((commit.oid.to_string(), commit.lane), (row.oid.clone(), row.lane), "row {at}");
        assert_eq!((commit.subject, commit.time), (row.subject.as_str(), row.author_time));
        assert_eq!((&*commit.author.name, &*commit.author.email), (&*row.author_name, &*row.author_email));
        assert_eq!(text(model.parents(at)), row.parents);
        assert_eq!(model.row_of(&commit.oid), Some(at));
        let mut refs: Vec<_> = model.refs(at).into_iter().flat_map(|refs| refs.shown()).collect();
        refs.sort();
        let kind = |kind| match kind {
            RefKind::Branch => "branch",
            RefKind::Remote => "remote",
            RefKind::Tag => "tag",
        };
        let refs: Vec<_> = refs.into_iter().map(|r| (&*r.name, kind(r.kind))).collect();
        assert_eq!(refs, row.refs.iter().map(|r| (&*r.name, &*r.kind)).collect::<Vec<_>>(), "row {at}");
    }
    let rows: HashMap<_, _> = feed.rows.iter().zip(0..).map(|(row, at)| (row.oid.as_str(), at)).collect();
    let edges = feed.edges.iter().map(|edge| {
        let parent = rows.get(edge.from_oid.as_str()).copied().unwrap_or(Line::NOT_LOADED);
        (rows[edge.to_oid.as_str()], parent, edge.lane)
    });
    let lines = model.lines(0..model.len()).map(|line| (line.child, line.parent, line.lane));
    assert!(lines.eq(edges), "lines");
}

/// Two merged branches, one of them an octopus, an unmerged one, a tag that
/// names a tag object, and `origin/main` two ahead.
fn busy() -> TempDir {
    let mut import = Import::default();
    let root = import.line("refs/heads/main", None, 3);
    let a = import.line("refs/heads/a", Some(root), 2);
    let b = import.line("refs/heads/b", Some(root), 1);
    let main = import.line("refs/heads/main", Some(root), 2);
    let octopus = import.commit("refs/heads/main", &[main, a, b], b"Merge a and b");
    import.commit("refs/heads/topic", &[a], b"Not merged");
    let head = import.commit("refs/heads/main", &[octopus], "Größe, 日本, \u{1f600}".as_bytes());
    let ahead = import.line("refs/remotes/origin/main", Some(head), 2);
    import.label("refs/remotes/origin/topic", b);
    import.label("refs/remotes/fork/main", ahead - 1);
    import.label("refs/tags/v1", root);
    let dir = import.repository(&[]);
    git(
        dir.path(),
        &["-c", "user.name=T", "-c", "user.email=t@test.invalid", "tag", "-a", "v2", "-m", "two"],
    );
    dir
}

/// What the web interface and `gud graph --json` get, byte for byte.
#[tokio::test]
async fn the_feed_is_what_it_always_was() {
    let repo = busy();
    let mut json = String::new();
    for (limit, hidden) in [(None, vec![]), (Some(5), vec![]), (None, vec!["topic".to_string()])] {
        let feed = graph(&exec(), repo.path(), limit, &hidden).await.unwrap();
        json += &(serde_json::to_string(&feed).unwrap() + "\n");
    }
    git(repo.path(), &["update-ref", "--no-deref", "HEAD", "main~2"]);
    let feed = graph(&exec(), repo.path(), Some(2), &[]).await.unwrap();
    json += &(serde_json::to_string(&feed).unwrap() + "\n");
    let expected = include_str!("reference/graph-feed.jsonl");
    for (now, before) in json.lines().zip(expected.lines()) {
        assert_eq!(now, before);
    }
    assert_eq!(json.lines().count(), expected.lines().count());
}

#[tokio::test]
async fn the_model_has_what_the_feed_has() {
    let repo = busy();
    for hidden in [vec![], vec!["topic".to_string()], vec!["main".to_string(), "a".to_string()]] {
        let feed = graph(&exec(), repo.path(), None, &hidden).await.unwrap();
        let model = last_model(repo.path(), &hidden, None).await;
        assert_same(&model, &feed);
        assert!(model.complete);
        let head = model.refs(model.head_row.unwrap()).unwrap();
        assert_eq!(head.current().map(|r| &*r.name), Some("main"));
    }
    // Two commits not pulled yet continue the main line.
    let model = last_model(repo.path(), &[], None).await;
    let origin = oid_of(repo.path(), "origin/main");
    assert_eq!(model.lane(model.row_of(&origin).unwrap()), Some(0));
    // Detached.
    git(repo.path(), &["checkout", "-q", "--detach", "topic"]);
    let feed = graph(&exec(), repo.path(), None, &[]).await.unwrap();
    let model = last_model(repo.path(), &[], None).await;
    assert_same(&model, &feed);
}

/// The other branches of HEAD's name have commits of their own, or lack some.
#[tokio::test]
async fn a_remote_branch_that_is_not_only_ahead_does_not_take_the_main_line() {
    let mut import = Import::default();
    let root = import.line("refs/heads/main", None, 3);
    let main = import.line("refs/heads/main", Some(root), 2);
    let side = import.line("refs/remotes/origin/main", Some(root), 2);
    import.label("refs/remotes/behind/main", root);
    // It has HEAD, but not in its first line.
    import.commit("refs/remotes/merged/main", &[side, main], b"Merge the other way");
    let repo = import.repository(&[]);
    let model = last_model(repo.path(), &[], None).await;
    assert_eq!(model.lane(model.head_row.unwrap()), Some(0));
    assert!((0..model.head_row.unwrap()).all(|row| model.lane(row) != Some(0)));
    assert_same(&model, &graph(&exec(), repo.path(), None, &[]).await.unwrap());
}

/// An unmerged branch merges the upper of two remote branches that are ahead on
/// the same line: only that one can start the main line.
#[tokio::test]
async fn two_remote_branches_ahead_on_one_line_are_one_main_line() {
    let mut import = Import::default();
    let head = import.line("refs/heads/main", None, 2);
    let upper = import.line("refs/remotes/origin/main", Some(head), 2);
    import.label("refs/remotes/fork/main", upper - 1);
    let topic = import.line("refs/heads/topic", Some(head), 1);
    import.commit("refs/heads/topic", &[topic, upper], b"Merge what is not pulled yet");
    let repo = import.repository(&[]);
    let model = last_model(repo.path(), &[], None).await;
    assert_eq!(model.lines(0..1).map(|line| line.lane).collect::<Vec<_>>(), [1, 0]);
    assert_same(&model, &graph(&exec(), repo.path(), None, &[]).await.unwrap());
}

/// Every fork can be a remote. Asking Git about each would take seconds before
/// the first commit is there.
#[tokio::test]
async fn fifty_remotes_need_no_more_runs_of_git_than_one() {
    let mut runs = Vec::new();
    for remotes in [1, 50] {
        let mut import = Import::default();
        let head = import.line("refs/heads/main", None, 60);
        for n in 0..remotes {
            // Split off, each somewhere else.
            import.line(&format!("refs/remotes/fork{n}/main"), Some(head - 1 - n), 2);
        }
        let ahead = import.line("refs/remotes/origin/main", Some(head), 3);
        import.label("refs/remotes/late/main", 5);
        import.label("refs/remotes/near/main", ahead - 1);
        let repo = import.repository(&[]);

        // Git writes a line there for each start.
        let trace = repo.path().join("trace");
        let traced = exec().with_env("GIT_TRACE2_EVENT", trace.to_string_lossy());
        let mut last = None;
        let never = std::future::pending();
        stream(&traced, repo.path(), &[], None, never, |model| last = Some(model)).await.unwrap();
        let trace = std::fs::read_to_string(trace).unwrap();
        runs.push(trace.matches(r#""event":"start""#).count());

        let model = last.unwrap();
        assert_eq!(model.lane(model.row_of(&oid_of(repo.path(), "origin/main")).unwrap()), Some(0));
        assert_same(&model, &graph(&exec(), repo.path(), None, &[]).await.unwrap());
    }
    // HEAD with its branch, all refs, the main line and the history.
    assert_eq!(runs, [4, 4]);
}

/// A fork that was left behind long ago: Git goes down the whole history to
/// find the main line, and once more to list the commits.
fn old_fork(commits: usize) -> TempDir {
    let mut import = Import::default();
    let root = import.line("refs/heads/main", None, 5);
    import.line("refs/heads/main", Some(root), commits);
    import.line("refs/remotes/fork/main", Some(root), 1);
    import.repository(&[])
}

/// What Git wrote about its runs, those of `git log` only: the event and which
/// run it was.
fn log_events(trace: &Path) -> Vec<(String, String)> {
    let text = std::fs::read_to_string(trace).unwrap_or_default();
    let events = text.lines().filter_map(|line| {
        let event: serde_json::Value = serde_json::from_str(line).ok()?;
        let logs = event["argv"][1] == "log";
        Some((event["event"].as_str()?.to_string(), event["sid"].as_str()?.to_string(), logs))
    });
    let events: Vec<_> = events.collect();
    let logs: Vec<_> = events.iter().filter(|event| event.2).map(|event| event.1.clone()).collect();
    events.into_iter().filter(|(_, run, _)| logs.contains(run)).map(|(event, run, _)| (event, run)).collect()
}

fn count(events: &[(String, String)], name: &str) -> usize {
    events.iter().filter(|(event, _)| event == name).count()
}

/// Runs git, but a `git log` only once there is another. One that stays alone
/// for half a minute gives up and says so.
#[cfg(windows)]
const ONLY_IN_PAIRS: &str = r#"@echo off
if not "%~1"=="log" goto git
mkdir "%~dp0one" 2>nul || mkdir "%~dp0two"
for /l %%n in (1,1,30) do (
  if exist "%~dp0two" goto git
  ping -n 2 127.0.0.1 <nul >nul
)
mkdir "%~dp0alone"
exit /b 1
:git
git %*
"#;

/// The search for the main line and the history: neither waits for the other.
#[cfg(windows)]
#[tokio::test]
async fn an_old_fork_does_not_make_the_history_wait() {
    let repo = old_fork(600);
    let dir = TempDir::new().unwrap();
    let pairs = dir.path().join("git-pairs.bat");
    std::fs::write(&pairs, ONLY_IN_PAIRS.replace('\n', "\r\n")).unwrap();
    let mut last = None;
    let never = std::future::pending();
    let on_model = |model| last = Some(model);
    let result = stream(&GitExecutor::with_bin(pairs), repo.path(), &[], None, never, on_model).await;
    assert!(!dir.path().join("alone").exists(), "one after the other: {result:?}");
    assert!(dir.path().join("two").exists(), "no two runs of git log");
    assert_eq!(result.unwrap(), Streamed::Finished);
    assert_same(&last.unwrap(), &graph(&exec(), repo.path(), None, &[]).await.unwrap());
}

#[tokio::test]
async fn cancelling_stops_the_search_for_the_main_line_too() {
    // Stopping takes Windows a quarter of a second. On a busy computer Git may
    // be done by then, but not every time.
    let repo = old_fork(200_000);
    for attempt in 0..5 {
        let trace = repo.path().join(format!("trace{attempt}"));
        let traced = exec().with_env("GIT_TRACE2_EVENT", trace.to_string_lossy());
        let both_run = async {
            while count(&log_events(&trace), "start") < 2 {
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
        };
        let result = stream(&traced, repo.path(), &[], None, both_run, |_| ()).await;
        assert_eq!(result.unwrap(), Streamed::Cancelled);
        // A run that goes on would write that it has ended.
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        if count(&log_events(&trace), "exit") == 0 {
            return;
        }
        eprintln!("attempt {attempt}: Git was not stopped");
    }
    panic!("Git goes on after cancelling");
}

#[tokio::test]
async fn a_long_history_comes_in_parts_that_never_move() {
    let mut import = Import::default();
    let root = import.line("refs/heads/main", None, 1500);
    let topic = import.line("refs/heads/topic", Some(root), 2000);
    let main = import.line("refs/heads/main", Some(root), 2000);
    import.commit("refs/heads/main", &[main, topic], b"Merge");
    let repo = import.repository(&[]);
    let (result, models) = models(repo.path(), &[], None).await;
    assert_eq!(result.unwrap(), Streamed::Finished);
    assert_eq!(models[0].len(), 512, "the first ones are shown at once");
    assert!(!models[0].complete && models.last().unwrap().complete);
    let all = models.last().unwrap();
    assert_same(all, &graph(&exec(), repo.path(), None, &[]).await.unwrap());
    for part in &models {
        assert!((0..part.len()).all(|row| part.oid(row) == all.oid(row) && part.lane(row) == all.lane(row)));
    }
}

#[tokio::test]
async fn a_limit_says_whether_there_is_more() {
    let mut import = Import::default();
    import.line("refs/heads/main", None, 700);
    let repo = import.repository(&[]);
    for (limit, rows, complete) in [(600, 600, false), (699, 699, false), (700, 700, true), (900, 700, true)]
    {
        let model = last_model(repo.path(), &[], Some(limit)).await;
        assert_eq!((model.len(), model.complete), (rows, complete), "{limit}");
        assert_same(&model, &graph(&exec(), repo.path(), Some(limit), &[]).await.unwrap());
    }
}

/// The feed moves the lanes when HEAD is finally loaded; the model must not.
#[tokio::test]
async fn head_far_down_has_lane_zero_before_it_is_read() {
    let mut import = Import::default();
    let root = import.line("refs/heads/main", None, 2);
    import.line("refs/heads/topic", Some(root - 1), 3000);
    let repo = import.repository(&[]);
    let (_, models) = models(repo.path(), &[], None).await;
    assert_eq!((models[0].head_row, models[0].lane(0)), (None, Some(1)));
    let all = models.last().unwrap();
    assert_eq!((all.head_row, all.lane(3000), all.lane(0)), (Some(3000), Some(0), Some(1)));
}

#[tokio::test]
async fn ids_can_be_sha_256() {
    let mut import = Import::default();
    let root = import.line("refs/heads/main", None, 2);
    let side = import.line("refs/heads/side", Some(root), 1);
    import.commit("refs/heads/main", &[root, side], b"Merge");
    let repo = import.repository(&["--object-format=sha256"]);
    let model = last_model(repo.path(), &[], None).await;
    assert_eq!(model.oid(0).unwrap().to_string().len(), 64);
    assert_same(&model, &graph(&exec(), repo.path(), None, &[]).await.unwrap());
}

#[tokio::test]
async fn a_shallow_clone_ends_where_it_was_cut() {
    let mut import = Import::default();
    import.line("refs/heads/main", None, 50);
    let origin = import.repository(&[]);
    let dir = TempDir::new().unwrap();
    let url = format!("file://{}", origin.path().display().to_string().replace('\\', "/"));
    git(dir.path(), &["clone", "-q", "--depth", "7", &url, "clone"]);
    let clone = dir.path().join("clone");
    let model = last_model(&clone, &[], None).await;
    assert_eq!((model.len(), model.complete), (7, true));
    assert!(model.parents(6).is_empty());
    assert_same(&model, &graph(&exec(), &clone, None, &[]).await.unwrap());
}

#[tokio::test]
async fn strange_text_hides_nothing() {
    let mut import = Import::default();
    let main = "refs/heads/main";
    let latin = import.commit(main, &[], b"caf\xE9");
    let control = import.commit(main, &[latin], b"a\x1fb\x1ec\td");
    let empty = import.commit(main, &[control], b"");
    import.commit(main, &[empty], &b"x".repeat(200_000));
    let repo = import.repository(&[]);
    git(repo.path(), &["config", "i18n.logOutputEncoding", "ISO-8859-2"]);
    let model = last_model(repo.path(), &[], None).await;
    let subjects: Vec<_> = (0..model.len()).map(|row| model.commit(row).unwrap().subject).collect();
    assert_eq!(subjects[1..], ["", "a b c d", "caf\u{FFFD}"]);
    assert_eq!(subjects[0].len(), 200_000);
    assert_eq!(&*model.commit(0).unwrap().author.name, "Zoë");
}

/// Git can be set to print what it thinks of a signature before each commit.
#[tokio::test]
async fn signatures_do_not_stand_between_the_commits() {
    let mut import = Import::default();
    import.line("refs/heads/main", None, 2);
    import.line("refs/remotes/origin/main", Some(2), 1);
    let repo = import.repository(&[]);
    let dir = repo.path();
    git(dir, &["config", "log.showSignature", "true"]);
    // The same commits, signed.
    for name in ["refs/heads/main", "refs/remotes/origin/main"] {
        let parent = if name == "refs/heads/main" { "main~1" } else { "main" };
        let (tree, parent) = (git(dir, &["rev-parse", "main^{tree}"]), git(dir, &["rev-parse", parent]));
        let commit = format!(
            "tree {tree}\nparent {parent}\nauthor A <a@test.invalid> 1700000009 +0000\n\
             committer A <a@test.invalid> 1700000009 +0000\n\
             gpgsig -----BEGIN SSH SIGNATURE-----\n AAAA\n -----END SSH SIGNATURE-----\n\nSigned\n"
        );
        let signed = git_with(dir, &["hash-object", "-t", "commit", "-w", "--stdin"], commit.as_bytes());
        git(dir, &["update-ref", name, &signed]);
    }
    let model = last_model(dir, &[], None).await;
    assert_eq!((model.len(), model.head_row), (3, Some(1)));
    assert_eq!(model.lane(0), Some(0), "origin/main is ahead");
    assert_same(&model, &graph(&exec(), dir, None, &[]).await.unwrap());
}

#[tokio::test]
async fn no_commit_yet_is_a_complete_history() {
    let dir = TempDir::new().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    let model = last_model(dir.path(), &[], None).await;
    assert!(model.is_empty() && model.complete && model.head_oid.is_none());
    assert_eq!(model.head_branch.as_deref(), Some("main"));
}

#[tokio::test]
async fn a_repository_that_is_gone_is_an_error() {
    let dir = TempDir::new().unwrap();
    for folder in [dir.path().to_path_buf(), dir.path().join("gone")] {
        let (result, models) = models(&folder, &[], None).await;
        assert!(result.is_err() && models.is_empty(), "{result:?}");
    }
}

/// What was read is shown, and what went wrong is said.
#[tokio::test]
async fn a_history_that_ends_in_an_error_is_shown_up_to_there() {
    let mut import = Import::default();
    import.line("refs/heads/main", None, 6);
    let repo = import.repository(&[]);
    let lost = git(repo.path(), &["rev-parse", "main~4"]);
    // With this file Git knows the order without reading the commits.
    git(repo.path(), &["commit-graph", "write", "--reachable"]);
    std::fs::remove_file(repo.path().join(".git/objects").join(&lost[..2]).join(&lost[2..])).unwrap();
    let (result, models) = models(repo.path(), &[], None).await;
    assert!(matches!(&result, Err(GitError::Failed { stderr, .. }) if stderr.contains(&lost)), "{result:?}");
    let model = models.last().unwrap();
    assert_eq!((models.len(), model.len(), model.complete), (1, 4, false));
    assert_eq!(model.parents(3)[0].to_string(), lost);
}

#[tokio::test]
async fn cancelling_stops_git() {
    let mut import = Import::default();
    import.line("refs/heads/main", None, 40_000);
    let repo = import.repository(&[]);
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let (stop, rows) = (RefCell::new(Some(stop)), RefCell::new(0));
    let cancel = async { drop(stopped.await) };
    let on_model = |model: Arc<GraphModel>| {
        *rows.borrow_mut() = model.len();
        if let Some(stop) = stop.take() {
            stop.send(()).unwrap();
        }
    };
    let result = stream(&exec(), repo.path(), &[], None, cancel, on_model).await;
    assert_eq!(result.unwrap(), Streamed::Cancelled);
    assert!(rows.into_inner() < 2000, "the rest is not read");
    // Before anything was asked.
    let none = |_: Arc<GraphModel>| panic!("nothing was read");
    let result = stream(&exec(), repo.path(), &[], None, std::future::ready(()), none).await;
    assert_eq!(result.unwrap(), Streamed::Cancelled);
}

/// Reads the history unless it is still the `known` one: what stands for it
/// now, and how many models came.
async fn read_again(
    repo: &Path,
    hidden: &[String],
    limit: Option<usize>,
    known: Option<HistoryState>,
) -> (HistoryState, usize) {
    let (mut state, mut models) = (known, 0);
    let never = std::future::pending();
    let on_model = |now, _| {
        state = Some(now);
        models += 1;
    };
    let read = stream_if_changed(&exec(), repo, hidden, limit, known, never, on_model).await.unwrap();
    assert_eq!(read, if models == 0 { Streamed::Unchanged } else { Streamed::Finished });
    (state.unwrap(), models)
}

#[tokio::test]
async fn an_unchanged_history_is_not_read_again() {
    let repo = busy();
    let path = repo.path();
    let (state, models) = read_again(path, &[], None, None).await;
    assert_eq!(models, 1);
    // What only touches files is no other history.
    std::fs::write(path.join("new.txt"), "new").unwrap();
    git(path, &["add", "new.txt"]);
    assert_eq!(read_again(path, &[], None, Some(state)).await, (state, 0));

    // Whatever changes it, once each.
    let mut known = state;
    let changes: [&[&str]; 6] = [
        &["branch", "another"],
        &["tag", "another"],
        &["update-ref", "refs/remotes/origin/another", "HEAD"],
        &["branch", "-D", "another"],
        &["symbolic-ref", "HEAD", "refs/heads/unborn"],
        &["update-ref", "refs/heads/unborn", "main~1"],
    ];
    for change in changes {
        git(path, change);
        let (now, models) = read_again(path, &[], None, Some(known)).await;
        assert!(now != known && models > 0, "{change:?}");
        assert_eq!(read_again(path, &[], None, Some(now)).await, (now, 0), "{change:?}");
        known = now;
    }
}

#[tokio::test]
async fn what_was_asked_for_belongs_to_the_state_of_a_history() {
    let repo = busy();
    let path = repo.path();
    let hidden = ["refs/tags/a".to_string(), "refs/tags/b".to_string()];
    let (state, _) = read_again(path, &[], None, None).await;
    assert_eq!(read_again(path, &[], Some(2), Some(state)).await.1, 1);
    let (some, models) = read_again(path, &hidden, None, Some(state)).await;
    assert_eq!(models, 1);
    let turned = [hidden[1].clone(), hidden[0].clone()];
    assert_eq!(read_again(path, &turned, None, Some(some)).await, (some, 0), "their order says nothing");
}

#[tokio::test]
async fn more_of_a_shallow_history_is_another_one() {
    let mut import = Import::default();
    import.line("refs/heads/main", None, 6);
    let origin = import.repository(&[]);
    let dir = TempDir::new().unwrap();
    let url = format!("file://{}", origin.path().to_string_lossy().replace('\\', "/"));
    git(dir.path(), &["clone", "-q", "--depth", "2", &url, "clone"]);
    // From a worktree too, which has it from there.
    git(&dir.path().join("clone"), &["worktree", "add", "-q", "--detach", "../worktree"]);
    let clone = dir.path().join("worktree");
    let (state, _) = read_again(&clone, &[], None, None).await;
    assert_eq!(read_again(&clone, &[], None, Some(state)).await, (state, 0));
    git(&clone, &["fetch", "-q", "--unshallow"]);
    let (now, models) = read_again(&clone, &[], None, Some(state)).await;
    assert!(now != state && models == 1, "no ref has moved, but there are more commits");
}

#[tokio::test]
async fn a_replaced_commit_is_another_history() {
    let mut import = Import::default();
    import.line("refs/heads/main", None, 4);
    let repo = import.repository(&[]);
    let (state, _) = read_again(repo.path(), &[], None, None).await;
    git(repo.path(), &["replace", "main~1", "main~3"]);
    let (now, models) = read_again(repo.path(), &[], None, Some(state)).await;
    assert!(now != state && models == 1);
    let model = last_model(repo.path(), &[], None).await;
    assert_eq!(model.refs(0).unwrap().all().len(), 1, "and it gets no chip");
}

#[tokio::test]
async fn a_row_is_the_same_whichever_way_it_was_read() {
    let repo = busy();
    let feed = graph(&exec(), repo.path(), None, &[]).await.unwrap();
    let model = last_model(repo.path(), &[], None).await;
    let rows: Vec<GraphRow> = (0..).map_while(|row| GraphRow::of(&model, row)).collect();
    let shown = |rows: &[GraphRow]| {
        // The order of the refs is that of Git here, and by kind there.
        let mut rows = serde_json::to_value(rows).unwrap();
        for row in rows.as_array_mut().unwrap() {
            row["refs"].as_array_mut().unwrap().sort_by_key(|info| info.to_string());
        }
        rows
    };
    assert_eq!(shown(&rows), shown(&feed.rows));
}
