use gud_ui_core::drafts::*;
use gud_ui_core::Save;
use serde_json::{json, Value};

use crate::{oid, status};

const ALPHA: &str = "/src/alpha";
const BETA: &str = "/src/beta";

fn typed(drafts: &mut Drafts, path: &str, summary: &str) -> Option<Save> {
    drafts.edit(path, |draft| draft.summary = summary.into())
}

fn text<'a>(drafts: &'a Drafts, path: &str) -> [&'a str; 2] {
    let draft = drafts.get(path);
    [&draft.summary, &draft.description]
}

fn value(save: Option<Save>) -> Value {
    let save = save.expect("something to save");
    assert_eq!(save.key, format!("gg.draft.{ALPHA}"));
    save.value
}

#[test]
fn a_message_is_split_and_joined_as_git_stores_it() {
    let message = split_message(" Fix it \r\n\n Because\nof that \n");
    assert_eq!([message.summary.as_str(), &message.description], ["Fix it", "Because\nof that"]);
    assert_eq!(message.join(), "Fix it\n\nBecause\nof that");
    assert_eq!(split_message("One line").join(), "One line");
    assert_eq!(split_message("\nOnly a body").join(), "Only a body");
    assert_eq!(split_message("").join(), "");
}

/// `shell.test.tsx`: "keeping an unfinished message across tabs".
#[test]
fn a_draft_stays_with_its_repository() {
    let mut drafts = Drafts::default();
    let _ = typed(&mut drafts, ALPHA, "Add new");
    assert_eq!(text(&drafts, BETA), ["", ""]);
    assert_eq!(text(&drafts, ALPHA), ["Add new", ""]);
    let _ = typed(&mut drafts, BETA, "Other");
    assert_eq!(text(&drafts, ALPHA), ["Add new", ""]);
}

#[test]
fn a_draft_outlives_gitgud_in_the_form_the_web_interface_reads() {
    let mut drafts = Drafts::default();
    let _ = typed(&mut drafts, ALPHA, "Half done");
    let saved = value(drafts.edit(ALPHA, |draft| {
        draft.description = "Because".into();
        draft.sign_off = true;
    }));
    assert_eq!(
        saved,
        json!({ "summary": "Half done", "description": "Because", "amend": false, "signOff": true })
    );
    let key = format!("gg.draft.{ALPHA}");
    let again = Drafts::load([(key.as_str(), &saved), ("gg.rpView./src/beta", &json!("tree"))]);
    assert!(again.get(ALPHA) == drafts.get(ALPHA));
    assert_eq!(text(&again, BETA), ["", ""]);
    // Nothing changed, nothing to save.
    assert!(drafts.edit(ALPHA, |_| ()).is_none());
}

#[test]
fn a_draft_that_makes_no_sense_is_left_out() {
    let odd = json!({ "summary": 5, "amend": "yes", "description": "Kept", "head": oid(1) });
    let drafts = Drafts::load([("gg.draft./src/alpha", &odd), ("gg.draft./src/beta", &json!("x"))]);
    let want = CommitDraft { description: "Kept".into(), ..CommitDraft::default() };
    assert!(*drafts.get(ALPHA) == want);
    assert!(*drafts.get(BETA) == CommitDraft::default());
}

#[test]
fn after_the_commit_only_signing_off_stays() {
    let mut drafts = Drafts::default();
    let _ = drafts.edit(ALPHA, |draft| {
        draft.summary = "Done".into();
        draft.sign_off = true;
    });
    let sent = drafts.get(ALPHA).clone();
    let saved = value(drafts.committed(ALPHA, &sent));
    assert_eq!(saved, json!({ "summary": "", "description": "", "amend": false, "signOff": true }));
    assert_eq!(value(drafts.edit(ALPHA, |draft| draft.sign_off = false)), Value::Null);
}

/// The web version wipes it.
#[test]
fn what_is_typed_while_the_commit_runs_stays() {
    let mut drafts = Drafts::default();
    let _ = typed(&mut drafts, ALPHA, "First");
    let sent = drafts.get(ALPHA).clone();
    let _ = typed(&mut drafts, ALPHA, "Second");
    let _ = drafts.committed(ALPHA, &sent);
    assert_eq!(text(&drafts, ALPHA), ["Second", ""]);

    let sent = drafts.get(ALPHA).clone();
    let _ = drafts.edit(ALPHA, |draft| draft.description = "Late".into());
    let _ = drafts.committed(ALPHA, &sent);
    assert_eq!(text(&drafts, ALPHA), ["", "Late"]);
}

mod amending {
    use super::*;

    fn amending() -> Drafts {
        let mut drafts = Drafts::default();
        let (_, load) = drafts.amend(ALPHA, true, Some(&oid(1)));
        assert!(load);
        let _ = drafts.head_message(ALPHA, &oid(1), "Message of 1\n\nBody");
        assert_eq!(text(&drafts, ALPHA), ["Message of 1", "Body"]);
        drafts
    }

    fn at(head: u64) -> gud_git::StatusReport {
        gud_git::StatusReport { head_oid: Some(oid(head)), ..status(vec![]) }
    }

    #[test]
    fn loads_the_last_message_only_into_an_empty_box() {
        let mut drafts = Drafts::default();
        let _ = typed(&mut drafts, ALPHA, "Mine");
        let (save, load) = drafts.amend(ALPHA, true, Some(&oid(1)));
        assert!(!load);
        assert_eq!(value(save)["head"], json!(oid(1)));
        let (save, load) = drafts.amend(ALPHA, false, None);
        assert!(!load);
        assert_eq!(value(save).get("head"), None);
        assert_eq!(text(&drafts, ALPHA), ["Mine", ""]);
    }

    #[test]
    fn a_late_message_replaces_nothing_and_needs_the_tick() {
        for change in [
            (|drafts: &mut Drafts| typed(drafts, ALPHA, "Faster")) as fn(&mut Drafts) -> Option<Save>,
            |drafts| drafts.amend(ALPHA, false, None).0,
        ] {
            let mut drafts = Drafts::default();
            let _ = drafts.amend(ALPHA, true, Some(&oid(1)));
            let _ = change(&mut drafts);
            let before = drafts.get(ALPHA).clone();
            assert!(drafts.head_message(ALPHA, &oid(1), "Late").is_none());
            assert!(*drafts.get(ALPHA) == before);
        }
        let mut drafts = Drafts::default();
        let _ = drafts.amend(ALPHA, true, Some(&oid(2)));
        assert!(drafts.head_message(ALPHA, &oid(1), "Of another commit").is_none());
    }

    /// Or the next commit would replace this one.
    #[test]
    fn is_off_after_the_commit() {
        let mut drafts = amending();
        let sent = drafts.get(ALPHA).clone();
        assert_eq!(value(drafts.committed(ALPHA, &sent)), Value::Null);
        assert!(!drafts.get(ALPHA).amend);
        // Also when something was typed meanwhile.
        let mut drafts = amending();
        let sent = drafts.get(ALPHA).clone();
        let _ = typed(&mut drafts, ALPHA, "Next");
        let _ = drafts.committed(ALPHA, &sent);
        assert!(!drafts.get(ALPHA).amend && drafts.get(ALPHA).head.is_none());
    }

    #[test]
    fn needs_a_commit() {
        let mut drafts = Drafts::default();
        let (save, load) = drafts.amend(ALPHA, true, None);
        assert!(save.is_none() && !load && !drafts.get(ALPHA).amend);
    }

    #[test]
    fn goes_on_with_the_same_commit() {
        let mut drafts = amending();
        assert!(drafts.follow_head(ALPHA, &at(1)).is_none());
        assert!(drafts.get(ALPHA).amend);
        assert!(drafts.follow_head(BETA, &at(7)).is_none());
    }

    #[test]
    fn is_off_after_another_commit_and_its_message_is_gone() {
        let mut drafts = amending();
        let moved = drafts.follow_head(ALPHA, &at(7)).unwrap();
        assert_eq!(moved.message_of, Some(oid(1)));
        assert!(!drafts.get(ALPHA).amend);
        assert_eq!(value(drafts.forget_message(ALPHA, "Message of 1\n\nBody\n")), Value::Null);
        assert_eq!(text(&drafts, ALPHA), ["", ""]);
    }

    #[test]
    fn is_off_after_another_commit_but_what_was_typed_stays() {
        let mut drafts = amending();
        let _ = typed(&mut drafts, ALPHA, "Better");
        let _ = drafts.follow_head(ALPHA, &at(7));
        assert!(drafts.forget_message(ALPHA, "Message of 1\n\nBody").is_none());
        assert_eq!(text(&drafts, ALPHA), ["Better", "Body"]);
    }
}

mod writing_with_ai {
    use super::*;

    /// "arrives in its own repository, keeps the typed notes for undo, and is
    /// cleared by the commit"
    #[test]
    fn keeps_the_notes_for_undo() {
        let mut drafts = Drafts::default();
        let _ = typed(&mut drafts, ALPHA, "new file, #12");
        let request = drafts.start_writing(ALPHA);
        assert!(drafts.is_writing(ALPHA) && !drafts.is_writing(BETA) && !drafts.can_undo(ALPHA));
        let written = drafts.finish_writing(ALPHA, request, Some("Add new.ts (#12)\n\nIt was missing."));
        assert!(matches!(written, Written::Text(Some(_))));
        assert_eq!(text(&drafts, ALPHA), ["Add new.ts (#12)", "It was missing."]);
        assert_eq!(text(&drafts, BETA), ["", ""]);
        assert!(drafts.can_undo(ALPHA) && !drafts.is_writing(ALPHA));
        assert_eq!(value(drafts.undo_writing(ALPHA))["summary"], "new file, #12");
        assert_eq!(text(&drafts, ALPHA), ["new file, #12", ""]);
        assert!(drafts.undo_writing(ALPHA).is_none());

        let request = drafts.start_writing(ALPHA);
        let _ = drafts.finish_writing(ALPHA, request, Some("Another"));
        let sent = drafts.get(ALPHA).clone();
        let _ = drafts.committed(ALPHA, &sent);
        assert!(!drafts.can_undo(ALPHA));
    }

    #[test]
    fn what_was_typed_meanwhile_stays_and_the_message_is_offered() {
        let mut drafts = Drafts::default();
        let _ = typed(&mut drafts, ALPHA, "notes");
        let request = drafts.start_writing(ALPHA);
        let _ = typed(&mut drafts, ALPHA, "notes, and more");
        let written = drafts.finish_writing(ALPHA, request, Some("Add it\n\nWhy"));
        assert!(matches!(written, Written::Offered));
        assert_eq!(text(&drafts, ALPHA), ["notes, and more", ""]);
        assert!(drafts.is_offered(ALPHA) && !drafts.is_writing(ALPHA) && !drafts.can_undo(ALPHA));
        assert!(drafts.take_offered(ALPHA).is_some() && !drafts.is_offered(ALPHA));
        assert_eq!(text(&drafts, ALPHA), ["Add it", "Why"]);
        let _ = drafts.undo_writing(ALPHA);
        assert_eq!(text(&drafts, ALPHA), ["notes, and more", ""]);

        // A tick is not typed, and the next request or a commit ends the offer.
        let request = drafts.start_writing(ALPHA);
        let _ = drafts.edit(ALPHA, |draft| draft.sign_off = true);
        assert!(matches!(drafts.finish_writing(ALPHA, request, Some("Add it")), Written::Text(_)));
        for is_commit in [false, true] {
            let request = drafts.start_writing(ALPHA);
            let _ = typed(&mut drafts, ALPHA, if is_commit { "one" } else { "two" });
            let _ = drafts.finish_writing(ALPHA, request, Some("Add it"));
            assert!(drafts.is_offered(ALPHA));
            if is_commit {
                let sent = drafts.get(ALPHA).clone();
                let _ = drafts.committed(ALPHA, &sent);
            } else {
                drafts.start_writing(ALPHA);
            }
            assert!(!drafts.is_offered(ALPHA));
        }
    }

    #[test]
    fn has_nothing_to_undo_when_nothing_was_typed() {
        let mut drafts = Drafts::default();
        let request = drafts.start_writing(ALPHA);
        let _ = drafts.finish_writing(ALPHA, request, Some("Add it"));
        assert!(!drafts.can_undo(ALPHA));
    }

    /// "ignores the answer after stopping, and keeps the text when the AI fails"
    #[test]
    fn unwanted_answers_and_failures_change_nothing() {
        let mut drafts = Drafts::default();
        let _ = typed(&mut drafts, ALPHA, "Mine");
        let stopped = drafts.start_writing(ALPHA);
        drafts.stop_writing(ALPHA);
        assert!(matches!(drafts.finish_writing(ALPHA, stopped, Some("Too late")), Written::Unwanted));
        let replaced = drafts.start_writing(ALPHA);
        let newer = drafts.start_writing(ALPHA);
        assert!(matches!(drafts.finish_writing(ALPHA, replaced, None), Written::Unwanted));
        assert!(drafts.is_writing(ALPHA));
        assert!(matches!(drafts.finish_writing(ALPHA, newer, None), Written::Failed));
        assert!(!drafts.is_writing(ALPHA));
        let committed = drafts.start_writing(ALPHA);
        let sent = drafts.get(ALPHA).clone();
        let _ = drafts.committed(ALPHA, &sent);
        assert!(matches!(drafts.finish_writing(ALPHA, committed, Some("Late")), Written::Unwanted));
        assert_eq!(text(&drafts, ALPHA), ["", ""]);
    }

    #[test]
    fn stops_everywhere_and_keeps_what_was_typed() {
        let mut drafts = Drafts::default();
        let _ = typed(&mut drafts, ALPHA, "Mine");
        let asked = [ALPHA, BETA].map(|path| (path, drafts.start_writing(path)));
        drafts.stop_all_writing();
        for (path, request) in asked {
            assert!(!drafts.is_writing(path));
            assert!(matches!(drafts.finish_writing(path, request, Some("Late")), Written::Unwanted));
        }
        assert_eq!(text(&drafts, ALPHA), ["Mine", ""]);
    }

    #[test]
    fn keeps_the_ticks() {
        let mut drafts = Drafts::default();
        let _ = drafts.amend(ALPHA, true, Some(&oid(1)));
        let _ = drafts.edit(ALPHA, |draft| draft.sign_off = true);
        let request = drafts.start_writing(ALPHA);
        let _ = drafts.finish_writing(ALPHA, request, Some("Words"));
        let draft = drafts.get(ALPHA);
        assert!(draft.amend && draft.sign_off && draft.head == Some(oid(1)));
    }
}

/// Drafts are private. They must not get into a log through `{:?}`.
#[test]
fn printing_a_draft_does_not_tell_what_is_in_it() {
    let mut drafts = Drafts::default();
    let save = typed(&mut drafts, "/secret", "secret");
    let printed = format!("{drafts:?} {:?} {save:?}", drafts.get("/secret"));
    assert!(!printed.contains("secret"), "{printed}");
}

// ---- what Git has prepared ----

#[test]
fn a_prepared_message_never_replaces_an_own_one() {
    let mut drafts = Drafts::default();
    assert!(drafts.suggest("a", Some("Merge branch 'x'\n\nwith more\n")).is_some());
    assert_eq!(drafts.get("a").message(), "Merge branch 'x'\n\nwith more");
    // Who clears the box wants another one.
    let _ = drafts.edit("a", |draft| (draft.summary, draft.description) = Default::default());
    assert!(drafts.suggest("a", Some("Merge branch 'x'\n\nwith more\n")).is_none());
    let _ = drafts.edit("a", |draft| draft.summary = "Mine".into());
    assert!(drafts.suggest("a", Some("Another")).is_none());
    assert!(drafts.suggest("a", None).is_none());
    assert_eq!(drafts.get("a").message(), "Mine");
}

#[test]
fn a_prepared_message_goes_with_its_operation() {
    let mut drafts = Drafts::default();
    let _ = drafts.suggest("a", Some("First"));
    let save = drafts.suggest("a", Some("Second")).unwrap();
    assert_eq!(
        (drafts.get("a").message().as_str(), save.value["summary"].as_str()),
        ("Second", Some("Second"))
    );
    assert!(drafts.suggest("a", None).unwrap().value.is_null());
    assert_eq!(drafts.get("a").message(), "");
    // It was changed, so it is an own one now.
    let _ = drafts.suggest("a", Some("Third"));
    let _ = drafts.edit("a", |draft| draft.description = "because".into());
    let _ = drafts.suggest("a", None);
    assert_eq!(drafts.get("a").message(), "Third\n\nbecause");
}

#[test]
fn a_prepared_message_waits_for_the_ai_and_for_amending() {
    let mut drafts = Drafts::default();
    let request = drafts.start_writing("a");
    assert!(drafts.suggest("a", Some("Prepared")).is_none());
    assert!(matches!(drafts.finish_writing("a", request, Some("Written")), Written::Text(_)));
    let _ = drafts.amend("b", true, Some("1"));
    assert!(drafts.suggest("b", Some("Prepared")).is_none());
}
