//! Files in conflict as text, from real merges: read for certain, or refused
//! with the reason.

use std::path::{Path, PathBuf};
use std::process::Command;

use gud_git::ops::NotAsText::{self, *};
use gud_git::ops::{resolve_this_conflict, Stages};
use gud_git::{GitError, GitExecutor, MergeText, ReadFrom, ResolveStrategy, StoppedKind, ToMerge};
use gud_merge::{Merge, Side};
use tempfile::TempDir;

fn run(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new("git").args(args).current_dir(dir).env("GIT_EDITOR", ":").output().unwrap();
    let words = [&out.stdout[..], &out.stderr].concat();
    (out.status.success(), String::from_utf8_lossy(&words).into_owned())
}

fn git(dir: &Path, args: &[&str]) -> String {
    let (worked, words) = run(dir, args);
    assert!(worked, "git {args:?}: {words}");
    words.trim_end().to_owned()
}

fn write(repo: &Path, file: &str, bytes: impl AsRef<[u8]>) {
    let file = repo.join(file);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, bytes).unwrap();
}

fn commit(repo: &Path) {
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "--allow-empty", "-m", "x"]);
}

struct Repo {
    _tmp: TempDir,
    path: PathBuf,
}

impl Repo {
    fn new(attributes: &str) -> Self {
        let tmp = TempDir::new().unwrap();
        // Everything has to work in such a folder too.
        let path = tmp.path().join("repo [1] é");
        std::fs::create_dir(&path).unwrap();
        git(&path, &["init", "-q", "-b", "main"]);
        for (key, value) in [
            ("user.name", "Test"),
            ("user.email", "test@test.invalid"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
            ("core.safecrlf", "false"),
        ] {
            git(&path, &["config", key, value]);
        }
        write(&path, ".gitattributes", attributes);
        commit(&path);
        Self { _tmp: tmp, path }
    }

    /// Commits each version of the file and merges the last two. The last one is
    /// on `side`. No base is a file that both have added.
    fn merge(&self, file: &str, base: Option<&[u8]>, ours: &[u8], theirs: &[u8]) {
        let repo = &self.path;
        if let Some(base) = base {
            write(repo, file, base);
        }
        commit(repo);
        git(repo, &["checkout", "-q", "-b", "side"]);
        write(repo, file, theirs);
        commit(repo);
        git(repo, &["checkout", "-q", "main"]);
        write(repo, file, ours);
        commit(repo);
        let (worked, words) = run(repo, &["merge", "side"]);
        assert!(!worked && words.to_lowercase().contains("conflict"), "{words}");
    }

    fn text(&self, file: &str) -> String {
        std::fs::read_to_string(self.path.join(file)).unwrap()
    }
}

fn exec() -> GitExecutor {
    GitExecutor::system()
}

async fn save(repo: &Path, file: &str, strategy: ResolveStrategy) {
    let run = gud_git::resolve_conflict(&exec(), repo, file, strategy).await.unwrap();
    assert_eq!(run.code, Some(0), "{run:?}");
}

async fn ask(repo: &Path, file: &str, start_again: bool) -> MergeText {
    gud_git::to_merge(&exec(), repo, file, start_again).await.unwrap()
}

async fn open(repo: &Path, file: &str) -> ToMerge {
    match ask(repo, file, false).await {
        MergeText::Text(text) => *text,
        MergeText::NotAsText(reason) => panic!("{reason:?}"),
    }
}

fn merge(text: &ToMerge) -> Merge {
    let merge = Merge::read(&text.marked, text.marker).unwrap();
    merge.with_last(text.ours_last.as_deref(), text.theirs_last.as_deref())
}

async fn refused(repo: &Repo, file: &str, expected: NotAsText) {
    assert_eq!(ask(&repo.path, file, false).await, MergeText::NotAsText(expected.clone()));
    assert_eq!(ask(&repo.path, file, true).await, MergeText::NotAsText(expected));
}

const VERSIONS_UNCHANGED: fn(String) -> ReadFrom =
    |file| ReadFrom::Versions { file_was_changed: false, file: Some(file) };

/// Taking one side and saving it gives exactly the version that Git has.
#[tokio::test]
async fn a_side_is_saved_byte_for_byte() {
    let cases: [(&str, &str, &str, &str); 9] = [
        ("plain", "base\n", "ours\n", "theirs\n"),
        ("windows", "base\r\n", "ours\r\n", "theirs\r\nmore\r\n"),
        ("no end", "base", "ours", "theirs\n"),
        ("no end on windows", "base\r\nx", "ours\r\nx", "theirs\r\ny"),
        ("only the end", "a\nb\n", "a\nb", "a\nc\n"),
        ("mark", "\u{feff}base\n", "\u{feff}ours\n", "theirs\n"),
        ("empty side", "base\n", "", "theirs\n"),
        ("other line ends", "a\nb\n", "a\r\nb\r\n", "a\nc\n"),
        ("it has markers", "=======\nbase\n", "=======\nours\n>>>>>>> x\n", "theirs\n"),
    ];
    for autocrlf in ["false", "true"] {
        let repo = Repo::new("");
        let path = &repo.path;
        git(path, &["config", "core.autocrlf", autocrlf]);
        let file = |name: &str| format!("ein ordner/[{name}] ü 日本.txt");
        let write_all = |version: usize| {
            for (name, base, ours, theirs) in cases {
                write(path, &file(name), [base, ours, theirs][version]);
            }
            commit(path);
        };
        write_all(0);
        git(path, &["checkout", "-q", "-b", "side"]);
        write_all(2);
        git(path, &["checkout", "-q", "main"]);
        write_all(1);
        for (side, stage, start_again) in
            [(Side::Ours, 2, false), (Side::Theirs, 3, false), (Side::Ours, 2, true), (Side::Theirs, 3, true)]
        {
            assert!(!run(path, &["merge", "side"]).0);
            for (name, ..) in cases {
                let (file, what) =
                    (file(name), format!("{name}, {autocrlf}, {side:?}, again: {start_again}"));
                let text = match ask(path, &file, start_again).await {
                    MergeText::Text(text) => text,
                    // To Git, both have the same line ends then.
                    MergeText::NotAsText(NoConflict) if name == "other line ends" && autocrlf == "true" => {
                        continue
                    }
                    MergeText::NotAsText(reason) => panic!("{what}: {reason:?}"),
                };
                let expected = git(path, &["rev-parse", &format!(":{stage}:{file}")]);
                let mut merge = merge(&text);
                assert!(merge.open() > 0, "{what}");
                assert_eq!(merge.file(), text.marked);
                merge.take_all(side);
                let solved = ResolveStrategy::Manual(merge.file());
                let run = gud_git::resolve_conflict(&exec(), path, &file, solved).await.unwrap();
                assert_eq!(run.code, Some(0), "{what}: {}", run.stderr);
                let staged = git(path, &["rev-parse", &format!(":0:{file}")]);
                assert_eq!(staged, expected, "{what}: {:?}", merge.file());
            }
            git(path, &["merge", "--abort"]);
        }
    }
}

#[tokio::test]
async fn the_file_in_the_folder_is_where_it_starts() {
    let repo = Repo::new("");
    let base = b"1\n2\n3\n4\n5\n6\n7\n8\n9\n";
    repo.merge("a.txt", Some(base), b"o\n2\n3\n4\n5\n6\n7\n8\no\n", b"t\n2\n3\n4\n5\n6\n7\n8\nt\n");
    let text = open(&repo.path, "a.txt").await;
    assert_eq!((text.from.clone(), text.marker, text.kind), (ReadFrom::Folder, 7, Some(StoppedKind::Merge)));
    assert_eq!((text.ours.branch.as_deref(), text.theirs.branch.as_deref()), (Some("main"), Some("side")));
    assert_eq!(merge(&text).open(), 2);

    // Half solved by hand, somewhere else.
    let half = text.marked.replacen("<<<<<<< HEAD\no\n=======\nt\n>>>>>>> side\n", "by hand\n", 1);
    write(&repo.path, "a.txt", &half);
    let text = open(&repo.path, "a.txt").await;
    assert_eq!((text.from.clone(), merge(&text).open()), (ReadFrom::Folder, 1));
    assert!(merge(&text).result().starts_with("by hand\n2\n"));

    // To start again is about the versions, and says that this would be lost.
    let MergeText::Text(again) = ask(&repo.path, "a.txt", true).await else { panic!() };
    assert_eq!(again.from, ReadFrom::Versions { file_was_changed: true, file: Some(half.clone()) });
    assert_eq!(merge(&again).open(), 2);
    assert_eq!(repo.text("a.txt"), half, "asking changes nothing");

    // A marker went by mistake.
    let broken = half.replace("=======\n", "");
    for file in [broken, "all solved by hand\n".into()] {
        write(&repo.path, "a.txt", &file);
        let text = open(&repo.path, "a.txt").await;
        assert_eq!(text.from, ReadFrom::Versions { file_was_changed: true, file: Some(file) });
        assert_eq!(merge(&text).open(), 2);
    }
    for remove in [false, true] {
        if remove {
            std::fs::remove_file(repo.path.join("a.txt")).unwrap();
        } else {
            write(&repo.path, "a.txt", b"\xff\x00");
        }
        let text = open(&repo.path, "a.txt").await;
        assert_eq!(text.from, ReadFrom::Versions { file_was_changed: true, file: None });
    }
}

#[tokio::test]
async fn a_file_with_marker_lines_of_its_own_is_read_from_its_versions() {
    let repo = Repo::new("");
    let ours = "Conflicts\n=======\n\n<<<<<<< HEAD\n=======\n>>>>>>> x\n\nours\n";
    let versions = [ours.replace("ours", "base"), ours.into(), ours.replace("ours", "theirs")];
    repo.merge("a.md", Some(versions[0].as_bytes()), versions[1].as_bytes(), versions[2].as_bytes());
    let text = open(&repo.path, "a.md").await;
    assert_eq!((&text.from, text.marker), (&VERSIONS_UNCHANGED(repo.text("a.md")), 8));
    let mut solving = merge(&text);
    assert_eq!((solving.open(), solving.conflicts()[0].ours[0].text.as_str()), (1, "ours"));

    // Saved half done, it goes on from there.
    solving.typed(0..0, "Written\n").unwrap();
    write(&repo.path, "a.md", solving.file());
    let text = open(&repo.path, "a.md").await;
    assert_eq!((&text.from, text.marked.starts_with("Written\n")), (&ReadFrom::Folder, true));
    let mut solving = merge(&text);
    solving.take_all(Side::Theirs);
    assert_eq!(solving.file(), format!("Written\n{}", versions[2]));
}

#[tokio::test]
async fn both_sides_have_added_it() {
    let repo = Repo::new("");
    repo.merge("a.txt", None, b"same\nours\n", b"same\ntheirs\n");
    let text = open(&repo.path, "a.txt").await;
    assert_eq!((&text.from, merge(&text).open()), (&ReadFrom::Folder, 1));
    let MergeText::Text(again) = ask(&repo.path, "a.txt", true).await else { panic!() };
    assert_eq!(again.from, VERSIONS_UNCHANGED(repo.text("a.txt")));
    let mut again = merge(&again);
    again.take_all(Side::Theirs);
    assert_eq!(again.file(), "same\ntheirs\n");
}

#[tokio::test]
async fn a_file_that_was_renamed_is_merged_under_its_new_name() {
    let repo = Repo::new("");
    let lines =
        |own: &str| (0..20).map(|n| if n == 9 { format!("{own}\n") } else { format!("{n}\n") }).collect();
    let [base, ours, theirs]: [String; 3] = ["base", "ours", "theirs"].map(lines);
    write(&repo.path, "old.txt", base);
    commit(&repo.path);
    git(&repo.path, &["checkout", "-q", "-b", "side"]);
    write(&repo.path, "old.txt", theirs);
    commit(&repo.path);
    git(&repo.path, &["checkout", "-q", "main"]);
    git(&repo.path, &["mv", "old.txt", "neu [ä].txt"]);
    write(&repo.path, "neu [ä].txt", ours);
    commit(&repo.path);
    assert!(!run(&repo.path, &["merge", "side"]).0);
    let text = open(&repo.path, "neu [ä].txt").await;
    assert_eq!((&text.from, merge(&text).open()), (&ReadFrom::Folder, 1));
    assert_eq!(merge(&text).conflicts()[0].theirs[0].text, "theirs");
    refused(&repo, "old.txt", NoConflict).await;
}

/// Two files that come together under one name: Git writes a conflict into a
/// conflict, with longer markers.
#[tokio::test]
async fn markers_of_an_inner_merge_are_text() {
    let repo = Repo::new("");
    let lines = |of: &str, own: &str| -> String {
        (0..20).map(|n| if n == 9 { format!("{own}\n") } else { format!("{of} {n}\n") }).collect()
    };
    write(&repo.path, "a.txt", lines("a", "base"));
    write(&repo.path, "b.txt", lines("b", "base"));
    commit(&repo.path);
    git(&repo.path, &["checkout", "-q", "-b", "side"]);
    git(&repo.path, &["mv", "b.txt", "c.txt"]);
    write(&repo.path, "c.txt", lines("b", "theirs"));
    write(&repo.path, "a.txt", lines("a", "theirs"));
    commit(&repo.path);
    git(&repo.path, &["checkout", "-q", "main"]);
    git(&repo.path, &["mv", "a.txt", "c.txt"]);
    write(&repo.path, "c.txt", lines("a", "ours"));
    write(&repo.path, "b.txt", lines("b", "ours"));
    commit(&repo.path);
    assert!(!run(&repo.path, &["merge", "side"]).0);
    let file = repo.text("c.txt");
    assert!(file.contains("\n<<<<<<<< "), "{file}");
    let text = open(&repo.path, "c.txt").await;
    let solving = merge(&text);
    assert_eq!((&text.from, solving.file()), (&ReadFrom::Folder, file));
    assert!(solving.conflicts()[0].ours.iter().any(|line| line.text.starts_with("<<<<<<<< ")));
}

#[tokio::test]
async fn a_stash_that_does_not_fit_has_no_operation() {
    let repo = Repo::new("");
    write(&repo.path, "a.txt", "base\n");
    commit(&repo.path);
    write(&repo.path, "a.txt", "stashed\n");
    git(&repo.path, &["stash", "-q"]);
    write(&repo.path, "a.txt", "main\n");
    commit(&repo.path);
    assert!(!run(&repo.path, &["stash", "pop"]).0);
    let text = open(&repo.path, "a.txt").await;
    assert_eq!((text.kind, text.ours.branch.as_deref()), (None, Some("main")));
    assert_eq!((text.theirs.clone(), merge(&text).open()), (Default::default(), 1));
}

#[tokio::test]
async fn a_linked_worktree_is_like_any_other_folder() {
    let repo = Repo::new("");
    repo.merge("a.txt", Some(b"base\n"), b"ours\n", b"theirs\n");
    git(&repo.path, &["merge", "--abort"]);
    let linked = repo.path.with_file_name("linked ü");
    git(&repo.path, &["worktree", "add", "-q", "-b", "other", &linked.to_string_lossy()]);
    assert!(!run(&linked, &["cherry-pick", "side"]).0);
    let text = open(&linked, "a.txt").await;
    assert_eq!((text.kind, text.ours.branch.as_deref()), (Some(StoppedKind::CherryPick), Some("other")));
    let MergeText::Text(again) = ask(&linked, "a.txt", true).await else { panic!() };
    assert!(matches!(again.from, ReadFrom::Versions { file_was_changed: false, .. }));
    refused(&repo, "a.txt", NoConflict).await;
}

#[tokio::test]
async fn markers_of_another_size_are_read() {
    let repo = Repo::new("*.txt conflict-marker-size=12\n");
    repo.merge("a.txt", Some(b"base\n"), b"=======\nours\n", b"theirs\n");
    assert!(repo.text("a.txt").starts_with("<<<<<<<<<<<< HEAD\n"));
    let text = open(&repo.path, "a.txt").await;
    assert_eq!((&text.from, text.marker, merge(&text).open()), (&ReadFrom::Folder, 12, 1));
}

/// 129 is what Git before 2.35 answers to `--zdiff3`.
#[tokio::test]
async fn an_older_git_divides_too() {
    let repo = Repo::new("");
    repo.merge("a.txt", Some(b"base\n"), b"ours\n", b"theirs\n");
    let old = repo.path.with_file_name("git.cmd");
    let script = "@echo %* | findstr /c:\"--zdiff3\" >nul && exit /b 129\r\n@git %*\r\n";
    std::fs::write(&old, script).unwrap();
    let text = gud_git::to_merge(&GitExecutor::with_bin(old), &repo.path, "a.txt", true).await.unwrap();
    let MergeText::Text(text) = text else { panic!() };
    let solving = merge(&text);
    assert_eq!((solving.open(), solving.conflicts()[0].base.as_ref().unwrap().len()), (1, 1));
}

/// Before 2.34, Git does not know the option for files outside of a sparse
/// checkout, and answers 129.
#[cfg(windows)]
#[tokio::test]
async fn an_older_git_stages_what_was_solved_too() {
    let old = |repo: &Repo| {
        let old = repo.path.with_file_name("git.cmd");
        let script = "@echo %* | findstr /c:\"--sparse\" >nul && exit /b 129\r\n@git %*\r\n";
        std::fs::write(&old, script).unwrap();
        GitExecutor::with_bin(old)
    };
    for strategy in [ResolveStrategy::Manual("solved\n".into()), ResolveStrategy::Delete] {
        let repo = Repo::new("");
        repo.merge("a.txt", Some(b"base\n"), b"ours\n", b"theirs\n");
        let run = gud_git::resolve_conflict(&old(&repo), &repo.path, "a.txt", strategy).await.unwrap();
        assert_eq!((run.code, git(&repo.path, &["ls-files", "-u"])), (Some(0), String::new()));
    }
}

/// Git says that there is no conflict, and there are markers: one of both is
/// wrong, and nobody can tell which.
#[cfg(windows)]
#[tokio::test]
async fn markers_without_a_conflict_are_not_trusted() {
    let repo = Repo::new("");
    repo.merge("a.txt", Some(b"base\n"), b"ours\n", b"theirs\n");
    std::fs::copy(repo.path.join("a.txt"), repo.path.with_file_name("marked")).unwrap();
    let odd = repo.path.with_file_name("git.cmd");
    let script =
        "@echo %* | findstr /c:\"merge-file\" >nul && (type \"%~dp0marked\" & exit /b 0)\r\n@git %*\r\n";
    std::fs::write(&odd, script).unwrap();
    let error = gud_git::to_merge(&GitExecutor::with_bin(odd), &repo.path, "a.txt", true).await.unwrap_err();
    assert!(error.to_string().contains("in a way GitGud cannot read"), "{error}");
}

#[tokio::test]
async fn encoding_and_filter_are_not_merged_as_text() {
    let latin = |text: &str| text.chars().map(|c| c as u8).collect::<Vec<_>>();
    let wide = |text: &str| -> Vec<u8> {
        [&[0xff, 0xfe][..], &text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>()].concat()
    };
    type Bytes = Vec<u8>;
    let plain = || ["base\n", "ours\n", "theirs\n"].map(|text| text.as_bytes().to_vec());
    let cases: [(&str, [Bytes; 3], NotAsText); 7] = [
        ("", ["é base\n", "é ours\n", "é theirs\n"].map(latin), Encoding),
        // Only one of them is enough.
        ("", [plain()[0].clone(), plain()[1].clone(), latin("ü\n")], Encoding),
        ("", ["base\n", "ours\n", "theirs\n"].map(wide), Encoding),
        ("", [b"\0base".to_vec(), b"\0ours".to_vec(), b"\0theirs".to_vec()], Binary),
        ("a.txt filter=lfs -text\n", plain(), Filter("lfs".into())),
        ("a.txt working-tree-encoding=UTF-16LE-BOM\n", ["base\n", "ours\n", "theirs\n"].map(wide), Encoding),
        ("a.txt binary\n", plain(), Binary),
    ];
    for (attributes, [base, ours, theirs], expected) in cases {
        let repo = Repo::new(attributes);
        repo.merge("a.txt", Some(&base), &ours, &theirs);
        refused(&repo, "a.txt", expected).await;
    }
    // This one is text all the same.
    let repo = Repo::new("a.txt working-tree-encoding=UTF-8 filter=\n");
    let [base, ours, theirs] = plain();
    repo.merge("a.txt", Some(&base), &ours, &theirs);
    assert_eq!(merge(&open(&repo.path, "a.txt").await).open(), 1);
}

#[tokio::test]
async fn what_is_no_text_on_both_sides_is_refused() {
    let repo = Repo::new("");
    write(&repo.path, "gone.txt", "base\n");
    commit(&repo.path);
    git(&repo.path, &["checkout", "-q", "-b", "side"]);
    git(&repo.path, &["rm", "-q", "gone.txt"]);
    let long = "x\n".repeat(3 * 1024 * 1024);
    write(&repo.path, "long.txt", format!("theirs\n{long}"));
    commit(&repo.path);
    let commit_oid = git(&repo.path, &["rev-parse", "HEAD"]);
    // What Windows cannot make without special rights, Git can say.
    let odd = |target: &str, commit_oid: &str| {
        write(&repo.path, "target", target);
        let blob = git(&repo.path, &["hash-object", "-w", "--no-filters", "target"]);
        std::fs::remove_file(repo.path.join("target")).unwrap();
        for (mode, oid, path) in [("120000", &*blob, "link"), ("160000", commit_oid, "module")] {
            git(&repo.path, &["update-index", "--add", "--cacheinfo", &format!("{mode},{oid},{path}")]);
        }
        git(&repo.path, &["commit", "-q", "-m", "odd"]);
    };
    git(&repo.path, &["config", "core.symlinks", "false"]);
    odd("one", &commit_oid);
    git(&repo.path, &["checkout", "-q", "-f", "main"]);
    write(&repo.path, "gone.txt", "ours\n");
    write(&repo.path, "long.txt", format!("ours\n{long}"));
    commit(&repo.path);
    odd("two", &git(&repo.path, &["rev-parse", "HEAD"]));
    assert!(!run(&repo.path, &["merge", "side"]).0);
    for (file, reason) in [
        ("gone.txt", NotBoth),
        ("long.txt", TooLarge),
        ("link", Link),
        ("module", Submodule),
        (".gitattributes", NoConflict),
        ("nowhere", NoConflict),
        ("*.txt", NoConflict),
    ] {
        refused(&repo, file, reason).await;
    }
}

/// Saving would write into a folder that is none of the repository.
#[cfg(windows)]
#[tokio::test]
async fn nothing_is_written_behind_a_junction() {
    let repo = Repo::new("");
    repo.merge("dir/a.txt", Some(b"base\n"), b"ours\n", b"theirs\n");
    let outside = repo.path.with_file_name("outside");
    std::fs::rename(repo.path.join("dir"), &outside).unwrap();
    let (link, before) = (repo.path.join("dir"), std::fs::read(outside.join("a.txt")).unwrap());
    let made = Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&outside).output().unwrap();
    assert!(made.status.success());
    refused(&repo, "dir/a.txt", Link).await;
    let write = ResolveStrategy::Manual("solved\n".into());
    let error = gud_git::resolve_conflict(&exec(), &repo.path, "dir/a.txt", write).await.unwrap_err();
    assert!(error.to_string().contains("dir is a link"), "{error}");
    assert_eq!(std::fs::read(outside.join("a.txt")).unwrap(), before);
}

/// The folder of a file can be gone together with it.
#[tokio::test]
async fn a_file_whose_folder_is_gone_is_written_again() {
    let repo = Repo::new("");
    repo.merge("dir/sub/a.txt", Some(b"base\n"), b"ours\n", b"theirs\n");
    std::fs::remove_dir_all(repo.path.join("dir")).unwrap();
    let write = ResolveStrategy::Manual("solved\n".into());
    let run = gud_git::resolve_conflict(&exec(), &repo.path, "dir/sub/a.txt", write).await.unwrap();
    assert_eq!((run.code, repo.text("dir/sub/a.txt").as_str()), (Some(0), "solved\n"));
}

/// To take it for a file that is not there would offer to begin anew, and saving
/// would replace what is in it.
#[cfg(windows)]
#[tokio::test]
async fn a_file_that_cannot_be_read_now_is_an_error() {
    use std::os::windows::fs::OpenOptionsExt;
    let repo = Repo::new("");
    repo.merge("a.txt", Some(b"base\n"), b"ours\n", b"theirs\n");
    let half = format!("Half of it\n{}", repo.text("a.txt"));
    write(&repo.path, "a.txt", &half);
    let open = std::fs::OpenOptions::new().read(true).share_mode(0).open(repo.path.join("a.txt")).unwrap();
    for start_again in [false, true] {
        let error = gud_git::to_merge(&exec(), &repo.path, "a.txt", start_again).await.unwrap_err();
        assert!(matches!(error, gud_git::GitError::Io(_)), "{error}");
    }
    // In the list it is there with its error, see `tests/proof.rs`.
    let files = gud_git::conflict_files(&exec(), &repo.path).await.unwrap();
    assert!(files[0].error.is_some() && files[0].worktree.is_none(), "{files:?}");
    drop(open);
    assert_eq!(ask(&repo.path, "a.txt", false).await, ask(&repo.path, "a.txt", false).await);
    assert_eq!(repo.text("a.txt"), half);
}

/// `ident` writes another id into each version, which nobody has changed.
#[tokio::test]
async fn an_id_that_git_writes_is_no_conflict() {
    let repo = Repo::new("*.c ident\n");
    let version = |own: &str| format!("// $Id$\n1\n2\n3\n4\n{own} $Id: by hand $\n5\n");
    let [base, ours, theirs] = ["base", "ours", "theirs"].map(version);
    repo.merge("a.c", Some(base.as_bytes()), ours.as_bytes(), theirs.as_bytes());
    for start_again in [false, true] {
        let MergeText::Text(text) = ask(&repo.path, "a.c", start_again).await else { panic!() };
        let mut solving = merge(&text);
        assert_eq!(solving.open(), 1, "{}", text.marked);
        solving.take_all(Side::Theirs);
        save(&repo.path, "a.c", ResolveStrategy::Manual(solving.file())).await;
        assert_eq!(git(&repo.path, &["show", ":a.c"]), theirs.trim_end().replace(": by hand $", "$"));
        git(&repo.path, &["merge", "--abort"]);
        run(&repo.path, &["merge", "side"]);
    }
}

/// A revert goes back to the version before the commit, so that is the name.
#[tokio::test]
async fn the_sides_of_a_revert_are_named_as_git_names_them() {
    let repo = Repo::new("");
    for text in ["one\n", "two\n", "three\n"] {
        write(&repo.path, "a.txt", text);
        git(&repo.path, &["add", "-A"]);
        git(&repo.path, &["commit", "-q", "-m", &format!("Write {}", text.trim())]);
    }
    assert!(!run(&repo.path, &["revert", "--no-edit", "HEAD~1"]).0);
    let MergeText::Text(again) = ask(&repo.path, "a.txt", true).await else { panic!() };
    let short = git(&repo.path, &["rev-parse", "--short=7", "HEAD~1"]);
    let last = |text: &str| text.lines().last().unwrap().to_owned();
    assert_eq!(last(&again.marked), format!(">>>>>>> parent of {short} (Write two)"));
    assert_eq!(last(&again.marked), last(&repo.text("a.txt")));
    assert!(again.marked.contains(&format!("\n||||||| {short} (Write two)\n")), "{}", again.marked);
    assert_eq!(again.kind, Some(StoppedKind::Revert));
}

/// Which conflict of the file it is, in the list and in the text alike. The
/// next one of a rebase can stop at the same file.
#[tokio::test]
async fn a_conflict_is_known_by_its_versions() {
    let repo = Repo::new("");
    write(&repo.path, "a.txt", "base\n");
    git(&repo.path, &["add", "-A"]);
    git(&repo.path, &["commit", "-q", "-m", "Base"]);
    git(&repo.path, &["checkout", "-q", "-b", "side"]);
    for text in ["first\n", "second\n"] {
        write(&repo.path, "a.txt", text);
        git(&repo.path, &["commit", "-q", "-am", text.trim()]);
    }
    git(&repo.path, &["checkout", "-q", "-"]);
    write(&repo.path, "a.txt", "ours\n");
    git(&repo.path, &["commit", "-q", "-am", "Ours"]);
    let onto = git(&repo.path, &["rev-parse", "HEAD"]);
    git(&repo.path, &["checkout", "-q", "side"]);
    assert!(!run(&repo.path, &["rebase", &onto]).0);
    let mut seen = Vec::new();
    for next in [true, false] {
        let listed = gud_git::conflict_files(&exec(), &repo.path).await.unwrap()[0].stages.clone();
        let of = |n: u8| Some(git(&repo.path, &["rev-parse", &format!(":{n}:a.txt")]));
        let stages = Stages { base: of(1), ours: of(2), theirs: of(3) };
        assert_eq!(listed, stages);
        assert_eq!(open(&repo.path, "a.txt").await.stages, stages);
        if let Some(first) = seen.first() {
            // What was made of the first one is not written into the second.
            let marked = repo.text("a.txt");
            for strategy in [ResolveStrategy::Manual("old\n".into()), ResolveStrategy::Keep("old\n".into())] {
                let refused =
                    resolve_this_conflict(&exec(), &repo.path, "a.txt", strategy, first).await.unwrap_err();
                assert!(matches!(refused, GitError::OtherConflict), "{refused:?}");
            }
            assert_eq!(repo.text("a.txt"), marked);
            assert!(git(&repo.path, &["status", "--porcelain"]).contains("UU a.txt"));
            let new = ResolveStrategy::Manual("new\n".into());
            resolve_this_conflict(&exec(), &repo.path, "a.txt", new.clone(), &stages).await.unwrap();
            assert_eq!(git(&repo.path, &["show", ":a.txt"]), "new");
            // And now it is in none.
            let solved = resolve_this_conflict(&exec(), &repo.path, "a.txt", new.clone(), &stages).await;
            assert!(matches!(solved, Err(GitError::OtherConflict)), "{solved:?}");
            resolve_this_conflict(&exec(), &repo.path, "a.txt", new, &Stages::default()).await.unwrap();
        }
        seen.push(stages);
        if next {
            write(&repo.path, "a.txt", "solved\n");
            git(&repo.path, &["add", "a.txt"]);
            assert!(!run(&repo.path, &["-c", "core.editor=true", "rebase", "--continue"]).0);
        }
    }
    assert_ne!(seen[0], seen[1]);
}

/// The second branch is merged into the first one there, not into the own one.
#[tokio::test]
async fn the_sides_of_a_merge_of_several_are_those_of_the_file() {
    let repo = Repo::new("");
    write(&repo.path, "a.txt", "base\n");
    write(&repo.path, "b.txt", "base\n");
    commit(&repo.path);
    for (branch, file) in [("one", "a.txt"), ("two", "a.txt"), ("three", "b.txt")] {
        git(&repo.path, &["checkout", "-q", "-b", branch, "main"]);
        write(&repo.path, file, format!("{branch}\n"));
        commit(&repo.path);
    }
    git(&repo.path, &["checkout", "-q", "main"]);
    write(&repo.path, "b.txt", "main\n");
    commit(&repo.path);
    for (branches, file, expected) in
        [(["one", "two"], "a.txt", ["one", "two"]), (["one", "three"], "b.txt", ["main", "three"])]
    {
        assert!(!run(&repo.path, &["merge", branches[0], branches[1]]).0);
        let MergeText::Text(text) = ask(&repo.path, file, true).await else { panic!() };
        let mut names = [&text.ours, &text.theirs].map(|named| named.branch.clone().unwrap());
        assert_eq!(names, expected);
        for (side, name) in [(Side::Ours, &mut names[0]), (Side::Theirs, &mut expected[1].to_owned())] {
            let mut solving = merge(&text);
            solving.take_all(side);
            assert_eq!(solving.file(), format!("{name}\n"));
        }
        git(&repo.path, &["merge", "--abort"]);
    }
}

#[tokio::test]
async fn a_file_outside_of_a_sparse_checkout_can_be_solved() {
    for strategy in [
        ResolveStrategy::Manual("solved\n".into()),
        ResolveStrategy::Ours,
        ResolveStrategy::Theirs,
        ResolveStrategy::Accept,
        ResolveStrategy::Delete,
    ] {
        let repo = Repo::new("");
        write(&repo.path, "in/a.txt", "in\n");
        repo.merge("out/a.txt", Some(b"base\n"), b"ours\n", b"theirs\n");
        git(&repo.path, &["merge", "--abort"]);
        git(&repo.path, &["sparse-checkout", "set", "in"]);
        assert!(!repo.path.join("out").exists());
        assert!(!run(&repo.path, &["merge", "side"]).0);
        let what = format!("{strategy:?}");
        save(&repo.path, "out/a.txt", strategy).await;
        assert_eq!(git(&repo.path, &["ls-files", "-u"]), "", "{what}");
    }
}

/// Windows has no such mode, so Git has to be told.
#[tokio::test]
async fn a_program_stays_one() {
    for (executable, expected) in [
        ("theirs", ["100644", "100755", "100755"]),
        ("ours", ["100755", "100644", "100755"]),
        ("all", ["100755"; 3]),
    ] {
        let repo = Repo::new("");
        let path = &repo.path;
        let write = |text: &str, is_executable: bool| {
            write(path, "a [1].sh", text);
            git(path, &["add", "-A"]);
            let mode = if is_executable { "--chmod=+x" } else { "--chmod=-x" };
            git(path, &["update-index", mode, "a [1].sh"]);
            git(path, &["commit", "-q", "-m", "x"]);
        };
        write("base\n", executable == "all");
        git(path, &["checkout", "-q", "-b", "side"]);
        write("theirs\n", executable != "ours");
        git(path, &["checkout", "-q", "main"]);
        write("ours\n", executable != "theirs");
        let solved = || ResolveStrategy::Manual("solved\n".into());
        for (strategy, expected) in
            [ResolveStrategy::Ours, ResolveStrategy::Theirs, solved()].into_iter().zip(expected)
        {
            assert!(!run(path, &["merge", "side"]).0);
            let what = format!("{executable}, {strategy:?}");
            save(path, "a [1].sh", strategy).await;
            let staged = git(path, &["ls-files", "-s"]);
            assert!(staged.contains(&format!("\n{expected} ")), "{what}: {staged}");
            git(path, &["merge", "--abort"]);
        }
    }
}

/// Git compares files as it stores them, and the folder has them as Windows
/// programs want them.
#[tokio::test]
async fn versions_are_read_as_the_folder_has_them() {
    let repo = Repo::new("*.txt text eol=crlf\n");
    repo.merge("a.txt", Some(b"base\r\nx\r\n"), b"ours\r\nx\r\n", b"theirs\r\nx\r\n");
    let MergeText::Text(again) = ask(&repo.path, "a.txt", true).await else { panic!() };
    assert_eq!(
        again.marked.matches('\n').count(),
        again.marked.matches("\r\n").count(),
        "{:?}",
        again.marked
    );
    let mut solving = merge(&again);
    solving.take_all(Side::Theirs);
    assert_eq!(solving.file(), "theirs\r\nx\r\n");
}

/// A tool can write much more than what is in the versions.
#[tokio::test]
async fn a_file_that_became_too_large_is_not_read() {
    let repo = Repo::new("");
    repo.merge("a.txt", Some(b"base\n"), b"ours\n", b"theirs\n");
    let long = repo.text("a.txt") + &"x\n".repeat(3 * 1024 * 1024);
    write(&repo.path, "a.txt", long);
    refused(&repo, "a.txt", TooLarge).await;
}

/// With `*` in it, a name must not stand for others.
#[tokio::test]
async fn a_name_is_not_a_pattern() {
    let repo = Repo::new("");
    write(&repo.path, "[a].txt", "same everywhere\n");
    repo.merge("a.txt", Some(b"base\n"), b"ours\n", b"theirs\n");
    refused(&repo, "[a].txt", NoConflict).await;

    // Windows has no such names, but a commit from elsewhere can.
    let odd = ":(top)b.txt";
    let stages = git(&repo.path, &["ls-files", "-u", "-s", "a.txt"]).replace("a.txt", odd) + "\n";
    write(&repo.path, "../stages", stages);
    let stages = std::fs::File::open(repo.path.with_file_name("stages")).unwrap();
    let mut index = Command::new("git");
    index
        .args(["-c", "core.protectNTFS=false", "update-index", "--index-info"])
        .current_dir(&repo.path)
        .stdin(stages);
    assert!(index.status().unwrap().success());
    assert_eq!(merge(&open(&repo.path, odd).await).open(), 1);
}

/// Somebody writes a headline while another conflict is still open, and saves.
#[tokio::test]
async fn a_headline_beside_an_open_conflict_does_not_hide_it() {
    let repo = Repo::new("");
    let text = |own: &str| format!("Title\n\n1\n2\n3\n{own}\n");
    let [base, ours, theirs] = ["base", "ours", "theirs"].map(text);
    repo.merge("a.txt", Some(base.as_bytes()), ours.as_bytes(), theirs.as_bytes());
    let MergeText::Text(opened) = ask(&repo.path, "a.txt", false).await else { panic!() };
    let mut solving = merge(&opened);
    solving.typed(6..6, "=======\n<<<<<<<< a\n1\n========\n2\n>>>>>>>> b\n").unwrap();
    write(&repo.path, "a.txt", solving.file());
    let MergeText::Text(again) = ask(&repo.path, "a.txt", false).await else { panic!() };
    assert_eq!((again.from.clone(), &again.marked), (ReadFrom::Folder, &solving.file()));
    let mut solving = merge(&again);
    assert_eq!(solving.open(), 1, "{}", again.marked);
    solving.take_all(Side::Ours);
    let expected = ours.replacen("Title\n", "Title\n=======\n<<<<<<<< a\n1\n========\n2\n>>>>>>>> b\n", 1);
    assert_eq!(solving.file(), expected);
}
