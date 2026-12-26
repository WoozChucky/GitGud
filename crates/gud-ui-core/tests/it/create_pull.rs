use gud_ui_core::create_pull::*;
use gud_ui_core::drafts::Written;
use serde_json::{json, Value};

fn target(name: &str, remote: Option<&str>) -> Target {
    Target {
        name: name.into(),
        branches: ["main", "topic", "other"].map(String::from).into(),
        default_branch: Some("main".into()),
        remote: remote.map(Into::into),
    }
}

fn text(title: &str, body: &str) -> PullText {
    PullText { title: title.into(), body: body.into() }
}

fn form(targets: Vec<Target>) -> PullForm {
    let mut form = PullForm::new("C:/a", "origin", "topic", None);
    form.set_targets(targets);
    form
}

fn has(form: &mut PullForm, total: usize) {
    let newest = (total > 0).then(|| ("Do it".to_owned(), "Because".to_owned()));
    form.set_commits((form.range().unwrap(), form.fetched()), total, newest);
}

#[test]
fn an_answer_about_something_else_does_not_count() {
    let mut form = form(vec![target("me/shop", Some("origin"))]);
    let asked = (form.range().unwrap(), form.fetched());
    form.choose_base("other");
    has(&mut form, 2);
    form.set_commits(asked.clone(), 1, Some(("Late".into(), String::new())));
    assert_eq!(form.commented(), Some(Commented::New { total: 2, base: "other".into() }));
    // From before the fetch.
    form.choose_base("main");
    form.set_fetched(Fetched::Done);
    has(&mut form, 3);
    form.set_commits(asked, 0, None);
    assert_eq!(form.commented(), Some(Commented::New { total: 3, base: "main".into() }));
}

#[test]
fn the_parent_of_a_fork_is_chosen_first() {
    let mut form = form(vec![target("me/shop", Some("origin")), target("them/shop", None)]);
    assert_eq!(form.target().unwrap().name, "them/shop");
    assert_eq!(form.base(), Some("main"));
    // There a branch may have the same name.
    assert_eq!(form.bases().collect::<Vec<_>>(), ["main", "topic", "other"]);
    form.choose_base("other");
    form.choose_target(0);
    assert_eq!(form.base(), Some("main"), "that was a branch of the other one");
    assert_eq!(form.bases().collect::<Vec<_>>(), ["main", "other"]);
}

#[test]
fn commits_are_between_what_the_remotes_have() {
    let range = |form: &PullForm| form.range().map(|range| (range.base, range.head));
    let refs = |base: &str| Some((base.to_owned(), "refs/remotes/origin/topic".to_owned()));
    let mut form = form(vec![target("me/shop", Some("origin")), target("them/shop", Some("up"))]);
    assert_eq!(range(&form), refs("refs/remotes/up/main"));
    form.choose_target(0);
    assert_eq!(range(&form), refs("refs/remotes/origin/main"));
    form.choose_head("main");
    assert_eq!(range(&form), None, "not into itself");
    assert_eq!(form.missing(), Some(Missing::Base));
}

#[test]
fn a_base_that_is_not_there_has_to_be_chosen() {
    let mut fork = target("me/shop", Some("origin"));
    fork.default_branch = Some("topic".into());
    let mut form = form(vec![fork]);
    assert_eq!((form.base(), form.no_range()), (None, Some(Missing::Base)));
    form.choose_base("other");
    assert_eq!((form.base(), form.no_range()), (Some("other"), None));
}

#[test]
fn the_branch_of_the_form_is_there_also_when_the_host_does_not_name_it() {
    let mut form = PullForm::new("C:/a", "origin", "new", None);
    assert_eq!(form.heads(), ["new"]);
    form.set_targets(vec![target("me/shop", None)]);
    assert_eq!(form.heads(), ["new", "main", "topic", "other"]);
}

#[test]
fn one_commit_fills_title_and_text() {
    let mut form = form(vec![target("me/shop", Some("origin"))]);
    assert_eq!(form.missing(), Some(Missing::Title));
    has(&mut form, 1);
    assert_eq!(form.text(), text("Do it", "Because"));
    assert!(form.edit(text("Do it", "Because")).is_none(), "nobody has typed that");
    assert!(form.can_send());
    // Another branch has other commits.
    form.choose_head("other");
    assert_eq!(form.text(), PullText::default());
    has(&mut form, 2);
    assert_eq!(form.text(), PullText::default());
    // What was typed stays, also when it is nothing.
    let _ = form.edit(text("x", ""));
    let _ = form.edit(PullText::default());
    has(&mut form, 1);
    assert_eq!(form.text(), PullText::default());
}

#[test]
fn a_branch_without_commits_cannot_be_sent() {
    let mut form = form(vec![target("me/shop", Some("origin"))]);
    let _ = form.edit(text("Title", ""));
    assert!(form.can_send(), "nothing is known yet");
    has(&mut form, 0);
    let none = Missing::Commits { base: "main".into() };
    assert_eq!((form.missing(), form.commented()), (Some(none.clone()), Some(Commented::Looking)));
    form.set_fetched(Fetched::Done);
    assert_eq!(form.commented(), Some(Commented::None { base: "main".into() }));
    assert_eq!((form.missing(), form.new_pull()), (Some(none.clone()), None));
    // The host may know more. There is still nothing for the AI.
    form.set_fetched(Fetched::Failed);
    assert_eq!((form.missing(), form.no_range()), (None, Some(none)));
    has(&mut form, 3);
    assert_eq!(form.commented(), Some(Commented::New { total: 3, base: "main".into() }));
}

#[test]
fn branches_of_a_parent_that_are_not_here_prove_nothing() {
    let mut form = form(vec![target("me/shop", Some("origin")), target("them/shop", None)]);
    let _ = form.edit(text("Title", ""));
    has(&mut form, 0);
    assert_eq!((form.missing(), form.commented()), (None, None));
}

#[test]
fn the_draft_of_the_web_interface_is_read() {
    let key = "gg.pull-draft.C:/a.topic";
    assert_eq!(PullForm::key("C:/a", "topic"), key);
    let saved = json!({ "title": "Half a ti", "body": "x" });
    let mut form = PullForm::new("C:/a", "origin", "topic", Some(&saved));
    assert_eq!(form.text(), text("Half a ti", "x"));
    let save = form.edit(text("Half a title", "x")).unwrap();
    assert_eq!((save.key.as_str(), save.value), (key, json!({ "title": "Half a title", "body": "x" })));
    // Another branch in the form does not make it the draft of that one.
    form.choose_head("other");
    let save = form.edit(text(" ", "")).unwrap();
    assert_eq!((save.key.as_str(), save.value), (key, Value::Null));
    assert_eq!(PullForm::sent("C:/a", "topic").value, Value::Null);
    for damaged in [json!("text"), json!({ "title": 1, "body": "" }), json!({ "title": "x" })] {
        assert_eq!(PullForm::new("C:/a", "origin", "topic", Some(&damaged)).text(), PullText::default());
    }
}

#[test]
fn written_text_can_be_stopped_and_undone() {
    let mut form = form(vec![target("me/shop", Some("origin"))]);
    has(&mut form, 1);
    let (request, draft) = form.start_writing();
    assert_eq!(draft, "", "what a commit says is no draft of the user");
    assert!(!form.can_send() && form.is_writing());
    form.stop_writing();
    assert!(matches!(form.finish_writing(request, Some("Late")), Written::Unwanted));
    assert_eq!(form.text(), text("Do it", "Because"));

    let _ = form.edit(text("Mine", "with a text"));
    let (request, draft) = form.start_writing();
    assert_eq!(draft, "Mine\n\nwith a text");
    assert!(matches!(form.finish_writing(request, None), Written::Failed));
    assert_eq!((form.text(), form.can_undo()), (text("Mine", "with a text"), false));

    let (request, _) = form.start_writing();
    let Written::Text(Some(save)) = form.finish_writing(request, Some("Better\n\nReasons\n")) else {
        panic!("it is wanted");
    };
    assert_eq!(save.value, json!({ "title": "Better", "body": "Reasons" }));
    assert_eq!((form.text(), form.can_undo()), (text("Better", "Reasons"), true));
    assert_eq!(form.undo_writing().unwrap().value, json!({ "title": "Mine", "body": "with a text" }));
    assert_eq!((form.text(), form.can_undo()), (text("Mine", "with a text"), false));
}

#[test]
fn what_is_sent_has_no_blanks_around_it() {
    let mut form = form(vec![target("me/shop", Some("origin")), target("them/shop", None)]);
    let _ = form.edit(text(" Title ", "\nText\n"));
    form.draft = true;
    let pull = form.new_pull().unwrap();
    assert_eq!((pull.target, pull.head.as_str(), pull.base.as_str()), (1, "topic", "main"));
    assert_eq!((pull.text, pull.draft), (text("Title", "Text"), true));
}
