use gud_git::ops::ending::{How, Losses, LostFile, NotKept, Why, Work};
use gud_git::ops::{BroughtBack, Named, Renamed};
use gud_git::{Stopped, StoppedKind};
use gud_i18n::Texts;
use gud_ui_core::composer::Files;
use gud_ui_core::drafts::CommitDraft;
use gud_ui_core::stopped::*;
use gud_ui_core::Label;

fn waits(kind: StoppedKind, oid: Option<&str>) -> Stopped {
    let theirs = Named { branch: Some("topic".into()), ..Named::default() };
    let oid = oid.map(str::to_owned);
    Stopped { kind, oid, ours: Named::default(), theirs, message: "Prepared\n\nby Git".into() }
}

fn says(label: &Label) -> String {
    label.text(&Texts::new("en"))
}

const OID: Option<&str> = Some("1234567890");

#[test]
fn it_is_called_by_what_it_is_about() {
    let title = |kind, oid| says(&title(&waits(kind, oid)));
    assert_eq!(title(StoppedKind::Merge, OID), "Merging topic");
    assert_eq!(title(StoppedKind::Rebase, OID), "Rebasing topic");
    assert_eq!(title(StoppedKind::Revert, OID), "Reverting 1234567");
    assert_eq!(title(StoppedKind::CherryPick, OID), "Cherry-picking 1234567");
    assert_eq!(title(StoppedKind::CherryPick, None), "Cherry-picking several commits");
    let nameless = Stopped { theirs: Named::default(), ..waits(StoppedKind::Merge, OID) };
    assert_eq!(says(&gud_ui_core::stopped::title(&nameless)), "Merging 1234567");
}

/// Git makes no empty commit of a pick or revert, but one of a merge.
#[test]
fn only_an_empty_pick_or_revert_is_skipped() {
    let files = |staged, unstaged, conflicted| Files { staged, unstaged, conflicted, is_merge: false };
    for kind in [StoppedKind::CherryPick, StoppedKind::Revert] {
        assert_eq!(next(&waits(kind, OID), &files(0, 2, 0)), Next::Skip);
        assert_eq!(next(&waits(kind, OID), &files(1, 0, 0)), Next::Continue);
        assert_eq!(next(&waits(kind, OID), &files(0, 0, 3)), Next::Solve(3));
        assert_eq!(next(&waits(kind, None), &files(0, 0, 0)), Next::Continue, "the next one waits");
    }
    for kind in [StoppedKind::Merge, StoppedKind::Rebase] {
        assert_eq!(next(&waits(kind, OID), &files(0, 0, 0)), Next::Continue);
    }
}

#[test]
fn another_message_than_the_one_of_git_is_asked_about() {
    let draft = |summary: &str, description: &str| CommitDraft {
        summary: summary.into(),
        description: description.into(),
        ..CommitDraft::default()
    };
    let merge = waits(StoppedKind::Merge, OID);
    assert_eq!(before_continue(&merge, &draft("", "")), None);
    assert_eq!(before_continue(&merge, &draft("Prepared", "by Git")), None);
    let question = before_continue(&merge, &draft("Mine", "")).unwrap();
    assert!(says(&question.message).contains("\nPrepared\n"));
    assert_eq!(before_continue(&waits(StoppedKind::Rebase, OID), &draft("Mine", "")), None);
    assert_eq!(before_continue(&waits(StoppedKind::CherryPick, None), &draft("Mine", "")), None);
}

/// What is in no copy is said as such, and not among what is kept.
#[test]
fn the_question_names_what_goes() {
    let file = |path: &str, work| LostFile { path: path.into(), work };
    let not = |path: &str, why| NotKept { path: path.into(), why };
    let losses = Losses {
        files: vec![file("a", Work::Changed), file("big", Work::Changed), file("ignored", Work::InTheWay)],
        commits: vec![Named { oid: Some("abcdefabcdef".into()), subject: Some("Mine".into()), branch: None }],
        not_kept: vec![not("big", Why::TooLarge), not("sub", Why::Repository)],
        seen: "1".into(),
    };
    let (question, lines) = before_end(StoppedKind::Merge, How::Abort, &losses);
    assert!(question.danger && says(&question.title) == "Abort the merge?");
    let lines: Vec<String> = lines.iter().map(says).collect();
    let ends = |at: usize, with: &str| lines[at].split_once(":\n").unwrap().1 == with;
    assert!(ends(0, "abcdefa Mine\na") && lines[0].contains("keeps a copy"), "{lines:#?}");
    assert!(ends(1, "ignored") && lines[1].contains("whatever they contain"), "{lines:#?}");
    assert!(ends(2, "big") && ends(3, "sub") && lines.len() == 4, "{lines:#?}");
    assert!(lines[2..].iter().all(|line| line.contains("lost for good")));

    assert_eq!(before_end(StoppedKind::Rebase, How::Abort, &Losses::default()).1, []);
}

/// The buttons stay in the window.
#[test]
fn very_many_files_are_counted() {
    let files = (0..500).map(|n| LostFile { path: format!("f{n}"), work: Work::Changed }).collect();
    let (_, lines) = before_end(StoppedKind::Merge, How::Abort, &Losses { files, ..Losses::default() });
    let text = says(&lines[0]);
    assert!(text.ends_with("f7\n… (+492)"), "{text}");
}

#[test]
fn it_says_where_the_copy_is() {
    let folder = || "D:/back/shop-kept-1".to_owned();
    let plain = BroughtBack { folder: folder(), branch: None, renamed: vec![] };
    let lines = |back: &BroughtBack| brought_back(back).iter().map(says).collect::<Vec<_>>();
    assert_eq!(lines(&plain), ["It is back in the folder D:/back/shop-kept-1."]);
    let renamed = vec![Renamed { path: "folder/a:b".into(), to: "folder/a_b".into() }];
    let lines = lines(&BroughtBack { folder: folder(), branch: Some("kept-1".into()), renamed });
    assert_eq!(lines[1], "Its commits are in the new branch kept-1.");
    assert!(lines[2].ends_with(":\nfolder/a:b → folder/a_b"), "{lines:?}");
}
