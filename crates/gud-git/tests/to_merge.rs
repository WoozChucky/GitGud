//! Files in conflict as text, from real merges: read for certain, or refused
//! with the reason.

use std::path::{Path, PathBuf};
use std::process::Command;

use gud_git::ops::NotAsText::{self, *};
use gud_git::{GitExecutor, MergeText, ReadFrom, ResolveStrategy, StoppedKind, ToMerge};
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
