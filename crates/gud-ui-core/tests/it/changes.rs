use std::collections::HashSet;

use gud_git::StatusEntry;
use gud_ui_core::changes::*;

use crate::{conflicted, copied, modified, renamed, status, untracked};

fn file(path: &str, side: Side) -> OpenFile {
    OpenFile { path: path.into(), side }
}

#[test]
fn each_file_is_on_the_sides_where_it_changed() {
    let report = status(vec![
        untracked("new"),
        StatusEntry::Ignored { path: "target".into() },
        modified("both", "MM"),
        modified("staged", "A."),
        modified("open", ".D"),
        modified("spaces", "M "),
        renamed("old", "now", "RM"),
        conflicted("fight"),
    ]);
    let split = split(&report);
    let names = |list: &[usize]| {
        list.iter().map(|&at| Change::of(&report.entries[at]).unwrap().path).collect::<Vec<_>>()
    };
    assert_eq!(names(&split.unstaged), ["new", "both", "open", "now"]);
    assert_eq!(names(&split.staged), ["both", "staged", "spaces", "now"]);
    assert_eq!((split.total, names(&split.conflicted)), (7, vec!["fight"]));
    let apart = split.without(&report, &["both", "spaces", "gone"].into());
    assert_eq!(names(&apart.staged), ["staged", "now"]);
    assert_eq!(
        names(&apart.unstaged),
        ["new", "both", "open", "now"],
        "what was changed since is no solution"
    );

    let letters = |at: usize| {
        let change = Change::of(&report.entries[at]).unwrap();
        (change.letter(Side::Unstaged), change.letter(Side::Staged))
    };
    assert_eq!([letters(0).0, letters(7).0, letters(7).1], ['+', '!', '!']);
    assert_eq!(letters(6), ('M', 'R'));
    assert_eq!(Change::of(&report.entries[6]).unwrap().old_path, Some("old"));
}

#[test]
fn an_open_file_stays_open_while_it_has_changes() {
    let open = |entries, path, side| locate(&status(entries), &file(path, side));
    let unstaged = Side::Unstaged;
    assert_eq!(open(vec![modified("a", ".M")], "a", unstaged), Some(file("a", unstaged)));
    assert_eq!(open(vec![modified("a", "M.")], "a", unstaged), Some(file("a", Side::Staged)));
    assert_eq!(open(vec![untracked("a")], "a", Side::Staged), Some(file("a", unstaged)));
    assert_eq!(open(vec![modified("b", "MM")], "a", unstaged), None);
    assert_eq!(open(vec![], "a", unstaged), None);
    assert_eq!(open(vec![conflicted("a")], "a", unstaged), None);
}

/// An empty list means "everything" to the core, so there is none.
#[test]
fn what_is_staged_unstaged_and_discarded_is_named() {
    let report =
        status(vec![untracked("new"), modified("a", "MM"), renamed("old", "now", "RM"), conflicted("fight")]);
    let all = || report.entries.iter().filter_map(Change::of);
    assert_eq!(to_stage(all()).unwrap(), ["new", "a", "now"]);
    // With its new name only, a renamed file stays deleted under the old one.
    assert_eq!(to_unstage(all().skip(1)).unwrap(), ["a", "now", "old"]);
    assert_eq!(
        to_discard(all()).unwrap(),
        Discard { tracked: vec!["a".into(), "now".into()], untracked: vec!["new".into()], old_names: vec![] }
    );
    let only_conflicts = || all().filter(|change| change.kind == Kind::Conflicted);
    assert_eq!(to_stage(only_conflicts()), None);
    assert_eq!(to_unstage(only_conflicts()), None);
    assert_eq!(to_discard(only_conflicts()), None);
}

/// The other file has changes of its own, which the user may have staged.
#[test]
fn a_copy_is_unstaged_alone() {
    let (copy, noticed) = (copied("src", "copy"), renamed("old", "now", ".R"));
    let copy = Change::of(&copy).unwrap();
    assert_eq!(to_unstage([copy]).unwrap(), ["copy"]);
    assert_eq!(copy.old_path, Some("src"));
    // Renamed in the folder only: the index knows nothing of it.
    assert_eq!(to_unstage([Change::of(&noticed).unwrap()]), None);
}

#[test]
fn a_file_renamed_in_the_folder_is_staged_and_discarded_under_both_names() {
    let entries = [renamed("old", "now", ".R"), renamed("src", "copy", ".C")];
    let changes = || entries.iter().map(|entry| Change::of(entry).unwrap());
    assert_eq!(to_stage(changes()).unwrap(), ["now", "old", "copy"]);
    let discard = to_discard(changes()).unwrap();
    assert_eq!(discard.tracked, ["now", "copy"], "the question counts these");
    assert_eq!(discard.into_paths().0, ["now", "copy", "old"]);
}

#[test]
fn a_path_is_shown_as_folder_and_name() {
    assert_eq!(folder_and_name("src/ui/a.ts"), ("src/ui/", "a.ts"));
    assert_eq!(folder_and_name("a.ts"), ("", "a.ts"));
    assert_eq!(folder_and_name("vendor/nested/"), ("vendor/", "nested/"));
}

/// As `folder closed/open files` or `file`, indented.
fn drawn(paths: &[&str], closed: &[&str]) -> Vec<String> {
    let closed: HashSet<String> = closed.iter().map(|path| path.to_string()).collect();
    tree_rows(paths.iter().copied(), &closed)
        .iter()
        .map(|row| match row {
            TreeRow::Folder { path, name, depth, files, open } => {
                assert!(path.ends_with(name.as_str()));
                format!("{}{path} {} {files}", " ".repeat(*depth), if *open { "open" } else { "closed" })
            }
            TreeRow::File { index, depth } => format!("{}{}", " ".repeat(*depth), paths[*index]),
        })
        .collect()
}

#[test]
fn files_are_shown_as_a_tree_with_folders_first() {
    let paths = [
        "b.ts",
        "src/z.ts",
        "src/ui/b.ts",
        "src/ui/a.ts",
        "A/x",
        "src-old/q",
        "a.ts",
        "nested/",
        "src/ui-kit/k",
    ];
    assert_eq!(
        drawn(&paths, &[]),
        [
            "A open 1",
            " A/x",
            "nested open 1",
            " nested/",
            "src open 4",
            " src/ui open 2",
            "  src/ui/a.ts",
            "  src/ui/b.ts",
            " src/ui-kit open 1",
            "  src/ui-kit/k",
            " src/z.ts",
            "src-old open 1",
            " src-old/q",
            "a.ts",
            "b.ts",
        ]
    );
    assert_eq!(
        drawn(&paths, &["src", "A", "src/ui"]),
        [
            "A closed 1",
            "nested open 1",
            " nested/",
            "src closed 4",
            "src-old open 1",
            " src-old/q",
            "a.ts",
            "b.ts"
        ]
    );
    assert_eq!(drawn(&paths[1..4], &["src/ui"]), ["src open 3", " src/ui closed 2", " src/z.ts"]);
    assert!(drawn(&[], &["src"]).is_empty());
}

/// In the order of `names.txt`, which `app/ui/app/names.test.ts` sorts the way
/// the web interface does.
#[test]
fn names_are_ordered_as_on_the_web() {
    let wanted: Vec<&str> = include_str!("../../../../app/ui/app/names.txt").lines().collect();
    assert!(wanted.len() > 100);
    let mut sorted = wanted.clone();
    sorted.reverse();
    sorted.sort_by(|a, b| compare_names(a, b));
    assert_eq!(sorted, wanted);
    for (at, name) in wanted.iter().enumerate() {
        for later in &wanted[at + 1..] {
            assert!(
                compare_names(name, later).is_lt() && compare_names(later, name).is_gt(),
                "{name} {later}"
            );
        }
    }
}

#[test]
fn fifty_thousand_files_take_no_time() {
    let paths: Vec<String> = (0..50_000).map(|n| format!("dir{}/sub{}/file{n}.ts", n % 40, n % 7)).collect();
    let report = status(paths.iter().map(|path| untracked(path)).collect());
    let start = std::time::Instant::now();
    assert_eq!(split(&report).unstaged.len(), 50_000);
    let rows = tree_rows(paths.iter().map(String::as_str), &HashSet::new());
    assert_eq!(rows.len(), 50_000 + 40 + 280);
    // Far more than it needs, even without optimizing and on a busy computer.
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
}
