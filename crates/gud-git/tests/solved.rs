//! Files that were in conflict and are solved now: which ones they are, marking
//! many at once, and making a conflict again.

use std::path::{Path, PathBuf};
use std::process::Command;

use gud_git::ops::solved::{mark_solved, solved_files, undo_solved, Reason, SolvedFile, Undone};
use gud_git::{conflict_files, ops, resolve_conflict, ConflictFile, GitError, GitExecutor, ResolveStrategy};
use tempfile::TempDir;

fn run(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new("git").args(args).current_dir(dir).output().expect("git");
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned())
}

fn git(dir: &Path, args: &[&str]) -> String {
    let (is_fine, out) = run(dir, args);
    assert!(is_fine, "git {args:?}: {out}");
    out
}

fn write(repo: &Path, name: &str, content: impl AsRef<[u8]>) {
    std::fs::write(repo.join(name), content).unwrap();
}

fn read(repo: &Path, name: &str) -> String {
    String::from_utf8_lossy(&std::fs::read(repo.join(name)).unwrap()).into_owned()
}

fn commit(repo: &Path, message: &str) {
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", message]);
}

fn new_repo(folder: &Path) {
    std::fs::create_dir_all(folder).unwrap();
    git(folder, &["init", "-q", "-b", "main"]);
    for (key, value) in [
        ("user.name", "Test"),
        ("user.email", "t@test.invalid"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
        ("protocol.file.allow", "always"),
    ] {
        git(folder, &["config", key, value]);
    }
}

fn exec() -> GitExecutor {
    GitExecutor::system().with_env("GIT_EDITOR", "true").with_env("GIT_SEQUENCE_EDITOR", "true")
}

const BOTH: &str = "both [1].txt";

/// `other` and `main` have each changed what the other one has changed too.
/// `main` is checked out.
fn two_sides() -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let (sub, repo) = (tmp.path().join("module"), tmp.path().join("repo"));
    new_repo(&sub);
    write(&sub, "s", "0");
    commit(&sub, "zero");
    let mut modules = vec![git(&sub, &["rev-parse", "HEAD"]).trim().to_owned()];
    for side in ["main", "other"] {
        git(&sub, &["checkout", "-q", "-b", &format!("of-{side}"), &modules[0]]);
        write(&sub, "s", side);
        commit(&sub, side);
        modules.push(git(&sub, &["rev-parse", "HEAD"]).trim().to_owned());
    }
    new_repo(&repo);
    git(&repo, &["-c", "protocol.file.allow=always", "submodule", "--quiet", "add", "../module", "sub"]);
    git(&repo.join("sub"), &["checkout", "-q", &modules[0]]);
    write(&repo, BOTH, "a\nb\nc\n");
    write(&repo, "not ours.txt", "x\n");
    write(&repo, "not theirs.txt", "x\n");
    write(&repo, "picture.png", b"\x89\0\x01");
    commit(&repo, "base");
    for side in ["other", "main"] {
        if side == "other" {
            git(&repo, &["checkout", "-q", "-b", "other"]);
        } else {
            git(&repo, &["checkout", "-q", "main"]);
        }
        let is_main = side == "main";
        git(&repo.join("sub"), &["checkout", "-q", &modules[if is_main { 1 } else { 2 }]]);
        write(&repo, BOTH, format!("a\n{side}\nc\n"));
        write(&repo, "new.txt", format!("new in {side}\n"));
        write(&repo, "picture.png", [0x89, 0, side.len() as u8]);
        let (gone, stays) =
            if is_main { ("not ours.txt", "not theirs.txt") } else { ("not theirs.txt", "not ours.txt") };
        std::fs::remove_file(repo.join(gone)).unwrap();
        write(&repo, stays, format!("{side}\n"));
        commit(&repo, side);
    }
    (tmp, repo)
}

async fn in_conflict(repo: &Path) -> Vec<ConflictFile> {
    conflict_files(&exec(), repo).await.unwrap()
}

async fn solved(repo: &Path) -> Vec<SolvedFile> {
    solved_files(&exec(), repo).await.unwrap()
}

async fn paths(repo: &Path) -> Vec<String> {
    solved(repo).await.into_iter().map(|file| file.path).collect()
}

async fn undo(repo: &Path, path: &str) -> Result<Undone, GitError> {
    let file = solved(repo).await.into_iter().find(|file| file.path == path).expect(path);
    undo_solved(&exec(), repo, path, &file.stages, false).await
}

/// What `git status` says of a file.
fn state(repo: &Path, path: &str) -> String {
    let line = git(repo, &["--literal-pathspecs", "status", "--porcelain", "-z", "--", path]);
    line.get(..2).unwrap_or_default().to_owned()
}

const ALL: [(&str, &str); 6] = [
    (BOTH, "UU"),
    ("new.txt", "AA"),
    ("not ours.txt", "DU"),
    ("not theirs.txt", "UD"),
    ("picture.png", "UU"),
    ("sub", "UU"),
];

/// However the operation is called, and whoever has solved it.
#[tokio::test]
async fn every_kind_of_conflict_comes_back() {
    for start in [&["merge", "other"][..], &["cherry-pick", "other"], &["rebase", "other"]] {
        let (_tmp, repo) = two_sides();
        assert!(!run(&repo, start).0, "{start:?}");
        let before = in_conflict(&repo).await;
        let states = |files: &[ConflictFile]| -> Vec<_> {
            files.iter().map(|file| (file.path.clone(), file.xy.clone())).collect()
        };
        let swapped = |xy: &str| match xy {
            "DU" => "UD".to_owned(),
            "UD" => "DU".to_owned(),
            xy => xy.to_owned(),
        };
        // `main` is replayed on `other` there.
        let is_rebase = start[0] == "rebase";
        let wanted: Vec<_> = ALL
            .map(|(path, xy)| (path.to_owned(), if is_rebase { swapped(xy) } else { xy.to_owned() }))
            .into();
        assert_eq!(states(&before), wanted, "{start:?}");
        assert!(solved(&repo).await.is_empty());
        let texts: Vec<_> = ALL[..5].iter().map(|(path, _)| std::fs::read(repo.join(path)).ok()).collect();

        // As in a terminal.
        write(&repo, BOTH, "a\nmain and other\nc\n");
        git(&repo, &["add", "-A"]);
        assert!(in_conflict(&repo).await.is_empty());
        assert_eq!(paths(&repo).await, ALL.map(|(path, _)| path), "{start:?}");

        for (path, _) in ALL {
            let undone = undo(&repo, path).await.unwrap();
            // Of the others one side was taken, or the markers were staged.
            assert_eq!(
                matches!(undone, Undone::Done { kept: Some(_) }),
                path == BOTH || path == "new.txt",
                "{start:?} {path}"
            );
        }
        let after = in_conflict(&repo).await;
        assert_eq!(states(&after), wanted, "{start:?}");
        assert!(after.iter().zip(&before).all(|(new, old)| new.stages == old.stages));
        assert!(solved(&repo).await.is_empty(), "nothing is in both lists");
        for ((path, _), text) in ALL.iter().zip(texts).skip(2) {
            assert_eq!(std::fs::read(repo.join(path)).ok(), text, "{start:?} {path}");
        }
        let text = read(&repo, BOTH);
        assert!(
            text.contains("<<<<<<<") && text.contains("\nmain\n") && text.contains("\nother\n"),
            "{text}"
        );
    }
}

#[tokio::test]
async fn a_revert_is_undone_too() {
    let (_tmp, repo) = two_sides();
    write(&repo, BOTH, "a\nlater\nc\n");
    commit(&repo, "later");
    assert!(!run(&repo, &["revert", "--no-edit", "HEAD~1"]).0);
    write(&repo, BOTH, "mine\n");
    git(&repo, &["--literal-pathspecs", "add", BOTH]);
    let Undone::Done { kept: Some(_) } = undo(&repo, BOTH).await.unwrap() else { panic!("no copy") };
    assert_eq!(state(&repo, BOTH), "UU");
}

#[tokio::test]
async fn what_was_solved_can_be_brought_back() {
    let (tmp, repo) = two_sides();
    assert!(!run(&repo, &["merge", "other"]).0);
    write(&repo, BOTH, "solved\n");
    git(&repo, &["add", "-A"]);
    // And something more that is staged nowhere.
    write(&repo, BOTH, "solved, and then some\n");
    let Undone::Done { kept: Some(id) } = undo(&repo, BOTH).await.unwrap() else { panic!("no copy") };
    let to = tmp.path().join("back");
    ops::kept::bring_back(&exec(), &repo, &id, &to).await.unwrap();
    assert_eq!(read(&to, &format!("folder/{BOTH}")), "solved, and then some\n");
    assert_eq!(read(&to, &format!("index/{BOTH}")), "solved\n");
}

/// A file that was deleted to solve it, and one that was written again after.
#[tokio::test]
async fn a_deleted_file_comes_back_in_conflict() {
    let (_tmp, repo) = two_sides();
    assert!(!run(&repo, &["merge", "other"]).0);
    for path in [BOTH, "new.txt"] {
        resolve_conflict(&exec(), &repo, path, ResolveStrategy::Delete).await.unwrap();
    }
    write(&repo, "new.txt", "written again\n");
    assert_eq!(undo(&repo, BOTH).await.unwrap(), Undone::Done { kept: None });
    assert_eq!(state(&repo, BOTH), "UU");
    assert!(matches!(undo(&repo, "new.txt").await.unwrap(), Undone::Done { kept: Some(_) }));
    assert_eq!(state(&repo, "new.txt"), "AA");
}

#[tokio::test]
async fn what_is_too_large_to_keep_is_asked_about() {
    let (_tmp, repo) = two_sides();
    assert!(!run(&repo, &["merge", "other"]).0);
    let large = "solved ".repeat(3_000_000);
    write(&repo, BOTH, "solved\n");
    git(&repo, &["add", "-A"]);
    write(&repo, BOTH, &large);
    assert_eq!(undo(&repo, BOTH).await.unwrap(), Undone::WouldLose);
    assert_eq!((read(&repo, BOTH) == large, &*state(&repo, BOTH)), (true, "MM"));
    let file = solved(&repo).await.remove(0);
    let undone = undo_solved(&exec(), &repo, BOTH, &file.stages, true).await.unwrap();
    // What is staged is in Git's store whatever its size.
    assert!(matches!(undone, Undone::Done { kept: Some(_) }));
    assert_eq!(state(&repo, BOTH), "UU");
}

/// Git remembers it after the commit too, where there is nothing to undo any more.
#[tokio::test]
async fn what_is_committed_is_not_solved_again() {
    let (_tmp, repo) = two_sides();
    git(&repo, &["checkout", "-q", "-b", "two", "main"]);
    write(&repo, BOTH, "a\nagain\nc\n");
    commit(&repo, "again");
    git(&repo, &["checkout", "-q", "other"]);
    assert!(!run(&repo, &["cherry-pick", "two~1", "two"]).0);
    write(&repo, BOTH, "a\nmine\nc\n");
    git(&repo, &["add", "-A"]);
    assert!(paths(&repo).await.contains(&BOTH.to_owned()));
    let file = solved(&repo).await.remove(0);
    git(&repo, &["commit", "-q", "-m", "own words"]);
    assert!(!paths(&repo).await.contains(&BOTH.to_owned()));
    let undone = undo_solved(&exec(), &repo, BOTH, &file.stages, false).await;
    assert!(matches!(undone, Err(GitError::OtherConflict)), "{undone:?}");
    assert_eq!(read(&repo, BOTH), "a\nmine\nc\n");
}

#[tokio::test]
async fn marks_only_what_somebody_has_solved() {
    let (_tmp, repo) = two_sides();
    write(&repo, "second.txt", "main\n");
    commit(&repo, "second");
    git(&repo, &["checkout", "-q", "other"]);
    git(&repo, &["submodule", "--quiet", "update"]);
    write(&repo, "second.txt", "other\n");
    write(&repo, "third.txt", "other\n");
    write(&repo, "gone.txt", "other\n");
    write(&repo, "old.txt", "caf\u{e9}\n");
    commit(&repo, "more");
    git(&repo, &["checkout", "-q", "main"]);
    git(&repo, &["submodule", "--quiet", "update"]);
    for path in ["third.txt", "gone.txt", "old.txt"] {
        write(&repo, path, "main\n");
    }
    commit(&repo, "third");
    assert!(!run(&repo, &["merge", "other"]).0);
    let seen: Vec<_> = in_conflict(&repo).await.into_iter().map(|file| (file.path, file.stages)).collect();
    write(&repo, BOTH, "solved\n");
    // Git leaves ours where it cannot merge, so nobody has decided anything.
    write(&repo, "third.txt", "main\n");
    std::fs::remove_file(repo.join("gone.txt")).unwrap();
    // Not UTF-8, which has markers all the same.
    write(&repo, "old.txt", b"<<<<<<< ours\ncaf\xe9\n=======\n");
    // Solved elsewhere, and in conflict no more.
    write(&repo, "second.txt", "both\n");
    git(&repo, &["add", "second.txt"]);

    let marked = mark_solved(&exec(), &repo, &seen).await.unwrap();
    assert_eq!(marked.done, [BOTH]);
    let left: Vec<_> = marked.left.iter().map(|(path, why)| (&**path, *why)).collect();
    assert_eq!(
        left,
        [
            ("gone.txt", Reason::Choose),
            ("new.txt", Reason::HasMarkers),
            ("not ours.txt", Reason::Choose),
            ("not theirs.txt", Reason::Choose),
            ("old.txt", Reason::HasMarkers),
            ("picture.png", Reason::Choose),
            ("second.txt", Reason::OtherConflict),
            ("sub", Reason::Choose),
            ("third.txt", Reason::Choose),
        ]
    );
    assert_eq!((&*state(&repo, BOTH), &*state(&repo, "third.txt")), ("M ", "AA"));
    assert_eq!(git(&repo, &["show", &format!(":{BOTH}")]), "solved\n");
}

/// Git writes its markers in the encoding of the file.
#[tokio::test]
async fn markers_are_seen_in_every_encoding() {
    for (encoding, bytes) in [
        ("UTF-16LE-BOM", (|unit| unit.to_le_bytes()) as fn(u16) -> [u8; 2]),
        ("UTF-16BE", |unit| unit.to_be_bytes()),
    ] {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        new_repo(&repo);
        let bom = if encoding.ends_with("BOM") { "\u{feff}" } else { "" };
        let wide = |text: &str| format!("{bom}{text}").encode_utf16().flat_map(bytes).collect::<Vec<u8>>();
        write(&repo, ".gitattributes", format!("*.rc text working-tree-encoding={encoding} eol=crlf\n"));
        // In the first line, behind the mark of the encoding, and in a later one.
        let side = |who: &str| [("first.rc", format!("{who}\r\n")), ("later.rc", format!("a\r\n{who}\r\n"))];
        let commit_side = |who: &str| {
            for (path, text) in side(who) {
                write(&repo, path, wide(&text));
            }
            commit(&repo, who);
        };
        commit_side("base");
        git(&repo, &["checkout", "-q", "-b", "other"]);
        commit_side("theirs");
        git(&repo, &["checkout", "-q", "main"]);
        commit_side("ours");
        assert!(!run(&repo, &["merge", "other"]).0);
        let files = in_conflict(&repo).await;
        assert!(files.iter().all(|file| file.has_markers), "{encoding}: {files:?}");
        let seen: Vec<_> = files.into_iter().map(|file| (file.path, file.stages)).collect();
        let marked = mark_solved(&exec(), &repo, &seen).await.unwrap();
        let left = ["first.rc", "later.rc"].map(|path| (path.to_owned(), Reason::HasMarkers));
        assert_eq!((marked.done, marked.left), (vec![], left.to_vec()), "{encoding}");

        write(&repo, "later.rc", wide("a\r\nboth\r\n"));
        assert_eq!(mark_solved(&exec(), &repo, &seen).await.unwrap().done, ["later.rc"]);
        assert_eq!(git(&repo, &["show", ":later.rc"]), "a\nboth\n");
    }
}

/// Windows cannot say whether a file is a program.
#[tokio::test]
async fn a_program_stays_one() {
    let (_tmp, repo) = two_sides();
    git(&repo, &["config", "core.fileMode", "false"]);
    git(&repo, &["checkout", "-q", "other"]);
    git(&repo, &["--literal-pathspecs", "update-index", "--chmod=+x", BOTH]);
    git(&repo, &["commit", "-q", "-m", "program"]);
    git(&repo, &["checkout", "-q", "main"]);
    assert!(!run(&repo, &["merge", "other"]).0);
    let seen: Vec<_> = in_conflict(&repo).await.into_iter().map(|file| (file.path, file.stages)).collect();
    write(&repo, BOTH, "solved\n");
    assert_eq!(mark_solved(&exec(), &repo, &seen).await.unwrap().done, [BOTH]);
    let listed = git(&repo, &["--literal-pathspecs", "ls-files", "-s", BOTH]);
    assert!(listed.starts_with("100755 "), "{listed}");
}

/// `git add` would take the commit that is checked out there, whatever was chosen.
#[tokio::test]
async fn a_side_of_a_submodule_is_its_commit() {
    let (_tmp, repo) = two_sides();
    assert!(!run(&repo, &["merge", "other"]).0);
    let file = in_conflict(&repo).await.into_iter().find(|file| file.path == "sub").unwrap();
    for (strategy, wanted) in [
        (ResolveStrategy::Theirs, file.stages.theirs.clone()),
        (ResolveStrategy::Ours, file.stages.ours.clone()),
    ] {
        let run = resolve_conflict(&exec(), &repo, "sub", strategy).await.unwrap();
        assert_eq!(run.code, Some(0));
        let staged = git(&repo, &["ls-files", "-s", "sub"]);
        assert_eq!(staged.split(' ').nth(1), wanted.as_deref());
        assert_eq!(undo(&repo, "sub").await.unwrap(), Undone::Done { kept: None });
    }
}
