//! What Git is asked for a refresh: each thing once, and the answers are the
//! same as those to every question by itself. With the Git that is installed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use gud_git::ops::{self, branch, cherry, conflicts, rebase, stash, status, tag, worktree};
use gud_git::{CommandWatcher, GitExecutor};
use tempfile::TempDir;

#[derive(Debug, Default)]
struct Count(AtomicUsize);

impl CommandWatcher for Count {
    fn started(&self, _: &str) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
    fn exited(&self, _: &str) {}
    fn ended(&self, _: &str, _: Option<i32>, _: &str) {}
}

fn counted() -> (GitExecutor, impl Fn() -> usize) {
    let count = Arc::new(Count::default());
    let exec = GitExecutor::system().with_watcher(count.clone());
    (exec, move || count.0.swap(0, Ordering::SeqCst))
}

fn try_git(repo: &Path, args: &[&str]) -> (bool, String) {
    let identity = ["-c", "user.name=A", "-c", "user.email=a@test.invalid", "-c", "commit.gpgsign=false"];
    let mut git = Command::new("git");
    git.args(identity).args(args).current_dir(repo).env("GIT_EDITOR", ":");
    let ended = git.output().unwrap();
    (ended.status.success(), String::from_utf8_lossy(&ended.stdout).trim().to_owned())
}

#[track_caller]
fn git(repo: &Path, args: &[&str]) -> String {
    let (worked, said) = try_git(repo, args);
    assert!(worked, "git {args:?}");
    said
}

fn commit(repo: &Path, file: &str, content: &str) {
    std::fs::write(repo.join(file), content).unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", content]);
}

/// A repository with a commit, and the folder of a remote with another branch.
fn repo(tmp: &TempDir) -> PathBuf {
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    commit(&repo, "a.txt", "one");
    git(tmp.path(), &["clone", "-q", "--bare", "repo", "origin.git"]);
    git(&repo, &["remote", "add", "origin", "../origin.git"]);
    git(&repo, &["push", "-q", "-u", "origin", "main", "main:feat/x"]);
    git(&repo, &["remote", "set-head", "origin", "main"]);
    repo
}

/// Everything at once is the same as one after the other.
async fn agrees(what: &str, repo: &Path) {
    let exec = &GitExecutor::system();
    let read = ops::overview(exec, repo).await.unwrap();
    let files = ops::files(exec, repo).await.unwrap();
    let status = status::status(exec, repo).await.unwrap();
    let conflicts = conflicts::conflict_files(exec, repo).await.unwrap();
    assert_eq!((&read.status, &files.status), (&status, &status), "{what}");
    assert_eq!((&read.conflicts, &files.conflicts), (&conflicts, &conflicts), "{what}");
    assert_eq!(read.branches, branch::branches(exec, repo).await.unwrap(), "{what}");
    assert_eq!(read.rebase, Some(rebase::rebase_status(exec, repo).await.unwrap()), "{what}");
    assert_eq!(read.cherry_pick, Some(cherry::cherry_pick_status(exec, repo).await.unwrap()), "{what}");
    assert!(read.complete, "{what}");
    let current = read.branches.iter().find(|branch| branch.is_current).map(|branch| branch.name.clone());
    let (oid, name) = tokio::join!(ops::head_commit_oid(exec, repo), ops::head_branch(exec, repo));
    let (oid, name) = (oid.unwrap(), name.unwrap());
    assert_eq!(current, name.clone().filter(|_| oid.is_some()), "{what}");
    let feed = ops::graph(exec, repo, None, &[]).await.unwrap();
    assert_eq!((feed.head_oid, feed.head_branch), (oid, name), "{what}");

    let lists = ops::lists(exec, repo).await;
    assert_eq!(lists.remotes, branch::remotes(exec, repo).await.unwrap(), "{what}");
    assert_eq!(lists.remote_branches, branch::remote_branches(exec, repo).await.unwrap(), "{what}");
    assert_eq!(lists.tags, tag::tags(exec, repo).await.unwrap(), "{what}");
    assert_eq!(lists.stashes, stash::stash_list(exec, repo).await.unwrap(), "{what}");
    assert_eq!(lists.worktrees, worktree::worktree_list(exec, repo).await.unwrap(), "{what}");
    assert!(lists.complete, "{what}");
}

#[tokio::test]
async fn one_answer_for_all_is_the_same_as_each_by_itself() {
    let tmp = TempDir::new().unwrap();
    let empty = tmp.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    git(&empty, &["init", "-q", "-b", "main"]);
    agrees("before the first commit", &empty).await;

    let repo = repo(&tmp);
    agrees("without anything else", &repo).await;
    git(&repo, &["tag", "v1"]);
    git(&repo, &["tag", "-a", "v2", "-m", "Second\n\nwith more"]);
    git(&repo, &["branch", "topic"]);
    agrees("tags and branches", &repo).await;
    git(&repo, &["tag", "topic"]);
    git(&repo, &["checkout", "-q", "heads/topic", "--"]);
    git(&repo, &["checkout", "-q", "topic", "--"]);
    agrees("a tag with the name of a branch", &repo).await;
    git(&repo, &["checkout", "-q", "--detach"]);
    agrees("detached", &repo).await;
    git(&repo, &["checkout", "-q", "main"]);
    for stashed in ["first", "second", "third"] {
        std::fs::write(repo.join("a.txt"), stashed).unwrap();
        git(&repo, &["stash", "push", "-q", "-m", stashed]);
    }
    // What the user has set for `git log` changes nothing.
    git(&repo, &["config", "log.showSignature", "true"]);
    git(&repo, &["config", "log.date", "relative"]);
    agrees("three stashes", &repo).await;
    git(&repo, &["stash", "drop", "-q", "stash@{1}"]);
    let subjects = ops::lists(&GitExecutor::system(), &repo).await.stashes;
    let subjects: Vec<_> = subjects.iter().map(|stash| &*stash.subject).collect();
    assert_eq!(subjects, ["On main: third", "On main: first"], "one in the middle is gone");
    git(&repo, &["worktree", "add", "-q", "-b", "elsewhere", "../linked"]);
    agrees("a second worktree", &repo).await;
    agrees("the second worktree", &tmp.path().join("linked")).await;

    commit(&repo, "a.txt", "ours");
    git(&repo, &["checkout", "-q", "-b", "other", "HEAD~1"]);
    commit(&repo, "a.txt", "theirs");
    assert!(!try_git(&repo, &["cherry-pick", "main"]).0);
    agrees("a cherry-pick with conflicts", &repo).await;
    let read = ops::overview(&GitExecutor::system(), &repo).await.unwrap();
    assert!(read.conflicts.len() == 1 && read.cherry_pick.unwrap().in_progress);
    git(&repo, &["cherry-pick", "--abort"]);
    assert!(!try_git(&repo, &["rebase", "-q", "main"]).0);
    agrees("a rebase with conflicts", &repo).await;
    let read = ops::overview(&GitExecutor::system(), &repo).await.unwrap();
    assert!(read.conflicts.len() == 1 && read.rebase.unwrap().in_progress);
    git(&repo, &["rebase", "--abort"]);
    git(&repo, &["stash", "clear"]);
    agrees("without stashes", &repo).await;
}

#[tokio::test]
async fn refs_in_tables_give_the_same() {
    let tmp = TempDir::new().unwrap();
    let origin = repo(&tmp);
    git(&origin, &["tag", "v1"]);
    git(tmp.path(), &["clone", "-q", "--ref-format=reftable", "origin.git", "tables"]);
    let tables = tmp.path().join("tables");
    agrees("reftable", &tables).await;
    std::fs::write(tables.join("a.txt"), "two").unwrap();
    git(&tables, &["stash", "-q"]);
    agrees("reftable with a stash", &tables).await;
}

#[tokio::test]
async fn nothing_is_asked_twice() {
    let tmp = TempDir::new().unwrap();
    let repo = repo(&tmp);
    let (exec, asked) = counted();
    ops::files(&exec, &repo).await.unwrap();
    assert_eq!(asked(), 1, "status");
    ops::overview(&exec, &repo).await.unwrap();
    assert_eq!(asked(), 3, "status, branches, where the Git folder is");
    ops::lists(&exec, &repo).await;
    assert_eq!(asked(), 3, "refs, remotes, worktrees");
    std::fs::write(repo.join("a.txt"), "two").unwrap();
    git(&repo, &["stash", "-q"]);
    ops::lists(&exec, &repo).await;
    assert_eq!(asked(), 4, "and the stashes");
    ops::graph(&exec, &repo, None, &[]).await.unwrap();
    assert_eq!(asked(), 3, "HEAD, refs, commits");
    ops::commit_details(&exec, &repo, "HEAD").await.unwrap();
    assert_eq!(asked(), 1);
}

#[tokio::test]
async fn an_answer_is_only_kept_as_long_as_was_asked_for() {
    let tmp = TempDir::new().unwrap();
    let repo = repo(&tmp);
    let (exec, asked) = counted();
    let head = |exec: GitExecutor| {
        let repo = repo.clone();
        async move { ops::head_commit_oid(&exec, &repo).await.unwrap() }
    };
    let once = exec.once();
    let first = head(once.clone()).await;
    commit(&repo, "a.txt", "two");
    assert_eq!(head(once.clone()).await, first);
    assert_eq!(asked(), 1);
    assert_ne!(head(exec.once()).await, first, "another copy asks anew");
    assert_ne!(head(exec.clone()).await, first);
    // The same question elsewhere is another one.
    let other = tmp.path().join("origin.git");
    let (once, question) = (exec.once(), ["rev-parse", "--absolute-git-dir"]);
    let here = once.run_ok(&repo, &question).await.unwrap().stdout;
    assert_ne!(once.run_ok(&other, &question).await.unwrap().stdout, here);
    // One that could not even start is no answer.
    let gone = GitExecutor::with_bin(tmp.path().join("git.exe")).once();
    assert!(gone.run(&repo, &["version"]).await.is_err() && gone.run(&repo, &["version"]).await.is_err());
}

/// One ref that names nothing hides no more than its own list.
#[tokio::test]
async fn a_broken_ref_only_costs_its_own_list() {
    let tmp = TempDir::new().unwrap();
    let repo = repo(&tmp);
    let exec = &GitExecutor::system();
    git(&repo, &["tag", "v1"]);
    std::fs::write(repo.join("a.txt"), "two").unwrap();
    git(&repo, &["stash", "-q"]);
    let whole = ops::lists(exec, &repo).await;
    assert!(whole.complete);
    assert_eq!((whole.remote_branches.len(), whole.tags.len(), whole.stashes.len()), (2, 1, 1));

    for (broken, wanted) in [
        ("refs/tags/v0", ops::RepoLists { tags: vec![], ..whole.clone() }),
        ("refs/remotes/origin/a", ops::RepoLists { remote_branches: vec![], ..whole.clone() }),
    ] {
        let file = repo.join(".git").join(broken);
        std::fs::write(&file, "1234567890123456789012345678901234567890\n").unwrap();
        let read = ops::lists(exec, &repo).await;
        assert_eq!(read, ops::RepoLists { complete: false, ..wanted }, "{broken}");
        std::fs::remove_file(file).unwrap();
    }
    assert_eq!(ops::lists(exec, &repo).await, whole);
}

/// A Git in which one command does not work. It is no wrapper that is known, so
/// what it does also counts for plain reads.
#[cfg(windows)]
fn failing(tmp: &TempDir, command: &str) -> GitExecutor {
    let bin = tmp.path().join("git.cmd");
    let script = "@if \"%~1\"==\"%FAILS%\" exit /b 1\r\n@git.exe %*\r\n";
    std::fs::write(&bin, script).unwrap();
    GitExecutor::with_bin(bin).with_env("FAILS", command)
}

#[cfg(windows)]
#[tokio::test]
async fn what_could_not_be_read_is_told() {
    let tmp = TempDir::new().unwrap();
    let repo = repo(&tmp);
    std::fs::write(repo.join("a.txt"), "two").unwrap();
    git(&repo, &["stash", "-q"]);
    let whole = ops::lists(&failing(&tmp, "nothing"), &repo).await;
    assert_eq!(whole, ops::lists(&GitExecutor::system(), &repo).await);
    for (command, left) in [
        ("remote", ops::RepoLists { remotes: vec![], ..whole.clone() }),
        ("worktree", ops::RepoLists { worktrees: vec![], ..whole.clone() }),
        ("log", ops::RepoLists { stashes: vec![], ..whole.clone() }),
        ("for-each-ref", ops::RepoLists { remote_branches: vec![], tags: vec![], ..whole.clone() }),
    ] {
        let read = ops::lists(&failing(&tmp, command), &repo).await;
        assert_eq!(read, ops::RepoLists { complete: false, ..left }, "{command}");
    }

    git(&repo, &["checkout", "-q", "-b", "other", "HEAD"]);
    commit(&repo, "a.txt", "theirs");
    git(&repo, &["checkout", "-q", "main"]);
    commit(&repo, "a.txt", "ours");
    assert!(!try_git(&repo, &["cherry-pick", "other"]).0);
    let whole = ops::overview(&failing(&tmp, "nothing"), &repo).await.unwrap();
    assert!(whole.complete && whole.conflicts.len() == 1);
    let read = ops::overview(&failing(&tmp, "ls-files"), &repo).await.unwrap();
    assert_eq!(read, ops::Overview { conflicts: vec![], complete: false, ..whole.clone() });
    let read = ops::overview(&failing(&tmp, "rev-parse"), &repo).await.unwrap();
    assert_eq!(read, ops::Overview { rebase: None, cherry_pick: None, complete: false, ..whole });
    assert!(ops::overview(&failing(&tmp, "status"), &repo).await.is_err());
}

/// In a partial clone a ref can name what is not there, which Git then fetches.
#[tokio::test]
async fn a_look_at_the_refs_never_asks_for_a_password() {
    let tmp = TempDir::new().unwrap();
    let origin = repo(&tmp);
    git(&origin, &["config", "uploadpack.allowFilter", "true"]);
    git(&origin, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
    let url = format!("file:///{}", origin.to_string_lossy().replace('\\', "/").trim_start_matches('/'));
    git(tmp.path(), &["clone", "-q", "--no-checkout", "--filter=tree:0", &url, "part"]);
    let part = tmp.path().join("part");
    let read = git(&part, &["cat-file", "-p", "HEAD"]);
    let tree = read.lines().next().unwrap().strip_prefix("tree ").unwrap();
    std::fs::write(part.join(".git/refs/tags/tree"), format!("{tree}\n")).unwrap();

    // One that cannot be reached: ssh is started, and what it is told is noted.
    git(&part, &["config", "remote.origin.url", "ssh://a.invalid/x"]);
    let ssh = "f() { echo \"[$GIT_ASKPASS][$SSH_ASKPASS][$GCM_INTERACTIVE] $*\" >> .git/asked; exit 1; }; f";
    git(&part, &["config", "core.sshCommand", ssh]);
    let exec = &GitExecutor::system()
        .with_askpass(gud_git::AskpassConfig { bin: "askpass".into(), socket_port: None });
    let lists = ops::lists(exec, &part).await;
    assert_eq!((lists.complete, lists.tags.len(), lists.remote_branches.len()), (false, 0, 1), "{lists:?}");
    let asked = std::fs::read_to_string(part.join(".git/asked")).unwrap();
    assert!(asked.lines().count() >= 1, "{asked}");
    assert!(asked.lines().all(|line| line.starts_with("[][][never] ")), "{asked}");
    assert!(asked.lines().last().unwrap().contains("BatchMode=yes"), "{asked}");

    git(&part, &["config", "remote.origin.url", &url]);
    let lists = ops::lists(exec, &part).await;
    assert!(lists.complete && lists.tags.len() == 1, "Git has fetched it");
}

/// Neither starts the program that checks a signature, whatever the settings
/// say. What it says would stand between the answers.
#[tokio::test]
async fn a_signature_is_in_nobodys_way() {
    let tmp = TempDir::new().unwrap();
    let repo = repo(&tmp);
    let exec = &GitExecutor::system();
    let gpg = tmp.path().join("gpg.sh");
    std::fs::write(&gpg, "#!/bin/sh\necho checked >> .git/checked\necho 'gpg: Good' >&2\n").unwrap();
    git(&repo, &["config", "gpg.program", &gpg.to_string_lossy().replace('\\', "/")]);
    git(&repo, &["config", "log.showSignature", "true"]);
    std::fs::write(repo.join("a.txt"), "two").unwrap();
    git(&repo, &["stash", "-q"]);
    // The same commit and stash with a signature.
    let signed = |of: &str| {
        let read = git(&repo, &["cat-file", "commit", of]) + "\n";
        let (head, message) = read.split_once("\n\n").unwrap();
        let sign = "gpgsig -----BEGIN PGP SIGNATURE-----\n \n abc\n -----END PGP SIGNATURE-----";
        std::fs::write(repo.join(".git/new"), format!("{head}\n{sign}\n\n{message}")).unwrap();
        git(&repo, &["hash-object", "-t", "commit", "-w", ".git/new"])
    };
    let (commit, stash) = (signed("HEAD"), signed("stash@{0}"));
    git(&repo, &["stash", "clear"]);
    git(&repo, &["stash", "store", "-m", "signed", &stash]);
    let checked = repo.join(".git/checked");
    assert!(git(&repo, &["show", &commit]).contains("gpg: Good") && checked.exists(), "Git would check it");
    std::fs::remove_file(&checked).unwrap();

    let read = ops::commit_details(exec, &repo, &commit).await.unwrap();
    assert_eq!((&*read.message, read.files.len()), ("one", 1));
    let stashes = ops::lists(exec, &repo).await.stashes;
    let stashes: Vec<_> = stashes.iter().map(|stash| (&*stash.index, &*stash.oid)).collect();
    assert_eq!(stashes, [("stash@{0}", &*stash)]);
    assert!(!checked.exists(), "nobody asked for that");
}

/// Only Git on other systems can add such a name, but its commits come here.
#[tokio::test]
async fn a_name_in_another_encoding_hides_nothing() {
    use std::io::Write;
    let tmp = TempDir::new().unwrap();
    let repo = repo(&tmp);
    let mut import = Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(&repo)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let start = b"commit refs/heads/old\ncommitter A <a@b> 1700000000 +0000\ndata 7\nMessage\n";
    let files = b"M 100644 inline caf\xe9.txt\ndata 1\nx\nM 100644 inline b.txt\ndata 1\ny\n";
    import.stdin.take().unwrap().write_all(&[&start[..], &files[..]].concat()).unwrap();
    assert!(import.wait().unwrap().success());
    let read = ops::commit_details(&GitExecutor::system(), &repo, "old").await.unwrap();
    assert_eq!(read.message, "Message");
    let files: Vec<_> = read.files.iter().map(|file| (&*file.status, &*file.path)).collect();
    assert_eq!(files, [("A", "b.txt"), ("A", "caf\u{fffd}.txt")]);
}

#[tokio::test]
async fn message_and_files_of_a_commit_come_together() {
    let tmp = TempDir::new().unwrap();
    let repo = repo(&tmp);
    let exec = &GitExecutor::system();
    commit(&repo, "moved.txt", &"a line\n".repeat(20));
    git(&repo, &["mv", "moved.txt", "caf\u{e9} \u{65e5}.txt"]);
    std::fs::write(repo.join("a.txt"), "changed").unwrap();
    let message = "Subject\n\nA body with\ttabs and\n\nM\ta line like a file\n\nSigned-off-by: A <a@b>";
    git(&repo, &["commit", "-q", "-a", "-m", message]);
    git(&repo, &["checkout", "-q", "-b", "side", "HEAD~1"]);
    commit(&repo, "side.txt", "side");
    git(&repo, &["checkout", "-q", "main"]);
    git(&repo, &["merge", "-q", "--no-ff", "-m", "Merge", "side"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "Nothing"]);
    git(&repo, &["config", "log.showSignature", "true"]);
    for oid in git(&repo, &["rev-list", "--all"]).lines() {
        let read = ops::commit_details(exec, &repo, oid).await.unwrap();
        assert_eq!(read.message, ops::commit_message(exec, &repo, oid).await.unwrap());
        assert_eq!(read.files, ops::commit_file_statuses(exec, &repo, oid).await.unwrap());
        let paths: Vec<_> = read.files.into_iter().map(|file| file.path).collect();
        assert_eq!(paths, ops::commit_file_list(exec, &repo, oid).await.unwrap());
    }
    let moved = ops::commit_details(exec, &repo, "HEAD~2").await.unwrap();
    let files: Vec<_> = moved.files.iter().map(|file| (&*file.status, &*file.path)).collect();
    assert_eq!(moved.message, message);
    assert_eq!(files, [("M", "a.txt"), ("R", "caf\u{e9} \u{65e5}.txt")]);
    assert!(ops::commit_details(exec, &repo, "no-such").await.is_err());
}

#[tokio::test]
async fn a_quiet_fetch_tells_whether_it_brought_anything() {
    let tmp = TempDir::new().unwrap();
    let repo = repo(&tmp);
    let exec = &GitExecutor::system();
    let look = || async { branch::fetch_quietly(exec, &repo, Duration::from_secs(60)).await.unwrap() };
    let refs = || git(&repo, &["for-each-ref"]);
    git(tmp.path(), &["clone", "-q", "origin.git", "theirs"]);
    git(tmp.path(), &["clone", "-q", "--bare", "origin.git", "fork.git"]);
    let theirs = tmp.path().join("theirs");
    look().await; // the first one may still find something
    let mut before = refs();
    assert!(!look().await, "nothing is new");
    for (what, news) in [
        ("a commit", vec![vec!["commit", "--allow-empty", "-q", "-m", "new"], vec!["push", "-q"]]),
        ("a branch", vec![vec!["push", "-q", "origin", "HEAD:more"]]),
        ("a tag", vec![vec!["tag", "v9"], vec!["push", "-q", "--tags"]]),
        ("a branch less", vec![vec!["push", "-q", "origin", ":more"]]),
        (
            "another history",
            vec![vec!["commit", "--amend", "--allow-empty", "-q", "-m", "other"], vec!["push", "-q", "-f"]],
        ),
    ] {
        news.iter().for_each(|args| drop(git(&theirs, args)));
        assert!(look().await, "{what}");
        assert_ne!(refs(), before, "{what}");
        before = refs();
        assert!(!look().await, "no more than {what}");
        assert_eq!(refs(), before);
    }
    git(&repo, &["remote", "add", "fork", "../fork.git"]);
    git(&repo, &["config", "fetch.parallel", "4"]);
    git(&repo, &["config", "fetch.output", "compact"]);
    assert!(look().await, "from another remote");
    assert!(!look().await);
}

/// The one that is found first on Windows, and the one it starts.
#[cfg(windows)]
#[tokio::test]
async fn git_without_its_wrapper_is_the_same_git_with_the_same_settings() {
    let tmp = TempDir::new().unwrap();
    let repo = repo(&tmp);
    let place = PathBuf::from(git(&repo, &["--exec-path"]));
    let wrapper = place.ancestors().nth(3).unwrap().join("cmd").join("git.exe");
    assert!(wrapper.is_file(), "Git for Windows has it here: {}", wrapper.display());
    let exec = GitExecutor::with_bin(&wrapper);
    let plain = exec.plain();
    assert_eq!(plain.bin().file_name().unwrap(), "git.exe");
    assert_ne!(plain.bin(), wrapper);
    assert_eq!(plain.plain().bin(), plain.bin());
    assert_eq!(exec.bin(), wrapper, "for all that may start something it stays");

    // Also where nobody has set HOME, as when it is started from Explorer.
    let home = tmp.path().join("home");
    std::fs::create_dir(&home).unwrap();
    std::fs::write(home.join(".gitconfig"), "[include]\n\tpath = ~/more\n[a]\n\tb = home\n").unwrap();
    std::fs::write(home.join("more"), "[a]\n\tc = included\n").unwrap();
    for args in [
        &["config", "--list", "--show-origin", "--show-scope"][..],
        &["version", "--build-options"],
        &["--exec-path"],
        &["for-each-ref"],
    ] {
        let said = [&wrapper, plain.bin()].map(|bin| {
            let mut git = Command::new(bin);
            git.args(args).current_dir(&repo).env("USERPROFILE", &home);
            for name in ["HOME", "HOMEDRIVE", "HOMEPATH", "MSYSTEM", "GIT_CONFIG_GLOBAL", "XDG_CONFIG_HOME"] {
                git.env_remove(name);
            }
            let ended = git.output().unwrap();
            assert!(ended.status.success(), "{args:?}");
            String::from_utf8(ended.stdout).unwrap()
        });
        assert_eq!(said[0], said[1], "{args:?}");
        assert!(args[0] != "config" || said[0].contains("a.b=home") && said[0].contains("a.c=included"));
    }
    // What is no git, or is not there any more, has no other one.
    let other = GitExecutor::with_bin("cmd");
    assert_eq!(other.plain().bin(), Path::new("cmd"));
}

/// Hooks, aliases and filters get the environment they always had.
#[cfg(windows)]
#[tokio::test]
async fn what_starts_something_else_still_gets_all_that_git_sets_up() {
    let tmp = TempDir::new().unwrap();
    let repo = repo(&tmp);
    let place = PathBuf::from(git(&repo, &["--exec-path"]));
    let exec = GitExecutor::with_bin(place.ancestors().nth(3).unwrap().join("cmd").join("git.exe"));
    let note = |name: &str| {
        format!("#!/bin/sh\nprintf '%s' \"$MSYSTEM\" > \"{name}\"; command -v sed >> \"{name}\"\n")
    };
    let hooks = tmp.path().join("hooks");
    std::fs::create_dir(&hooks).unwrap();
    std::fs::write(hooks.join("pre-commit"), note("hook.log")).unwrap();
    let hooks = hooks.to_string_lossy().replace('\\', "/");
    git(&repo, &["config", "core.hooksPath", &hooks]);
    git(&repo, &["config", "filter.f.clean", "sh -c 'printf \"$MSYSTEM\" > filter.log; cat'"]);
    git(&repo, &["config", "alias.also", "!printf \"$MSYSTEM\""]);
    std::fs::write(repo.join(".gitattributes"), "*.f filter=f\n").unwrap();
    std::fs::write(repo.join("x.f"), "x").unwrap();
    exec.run_ok(&repo, &["add", "-A"]).await.unwrap();
    let identity = ["-c", "user.name=A", "-c", "user.email=a@b", "-c", "commit.gpgsign=false"];
    exec.run_ok(&repo, &[&identity[..], &["commit", "-q", "-m", "x"]].concat()).await.unwrap();
    let log = |name: &str| std::fs::read_to_string(repo.join(name)).unwrap();
    assert!(log("hook.log").contains("MINGW") && log("hook.log").contains("sed"), "{}", log("hook.log"));
    assert!(log("filter.log").contains("MINGW"));
    // A look at the files needs the filter as well.
    std::fs::remove_file(repo.join("filter.log")).unwrap();
    std::fs::write(repo.join("x.f"), "y").unwrap();
    ops::files(&exec, &repo).await.unwrap();
    assert!(log("filter.log").contains("MINGW"));
    assert!(exec.run_ok(&repo, &["also"]).await.unwrap().stdout.contains("MINGW"));
}
