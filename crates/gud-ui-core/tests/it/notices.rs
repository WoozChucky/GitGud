use gud_git::StatusReport;
use gud_i18n::Texts;
use gud_ui_core::news::{Item, Kind};
use gud_ui_core::notices::*;
use serde_json::{json, Value};

use crate::status;

fn commits(count: u32) -> Facts {
    Facts::Commits { path: "/src/alpha".into(), repo: "alpha".into(), upstream: "origin/main".into(), count }
}

fn item(number: u64) -> Item {
    Item { number, title: "Fix it".into(), author: "ann".into(), url: format!("https://x/{number}") }
}

fn error(text: &str) -> Facts {
    Facts::Error { text: text.into() }
}

fn texts(notices: &Notices) -> Vec<String> {
    let texts = Texts::new("en");
    notices.items().iter().map(|notice| notice.facts.label().text(&texts)).collect()
}

fn loaded() -> Notices {
    let mut notices = Notices::default();
    assert!(notices.load("default", None).is_none());
    notices
}

/// "are listed under the bell, kept over a restart, and can be read, filtered
/// and deleted"
#[test]
fn are_listed_kept_read_and_deleted() {
    let mut notices = loaded();
    assert_eq!(notices.badge(), None);
    let issues = from_news(
        "/src/alpha",
        "alpha",
        Kind::Issues,
        vec![Item { title: "Broken".into(), author: "bob".into(), ..item(4) }],
    );
    for facts in issues {
        let _ = notices.add(1, facts, false);
    }
    let _ = notices.add(2, commits(1), false);
    let save = notices.add(3, error("git broke"), true).unwrap();
    assert_eq!(notices.badge().as_deref(), Some("2"));
    assert_eq!(save.key, "gg.notices.default");

    let mut again = Notices::default();
    let _ = again.load("default", Some(&save.value));
    assert_eq!(again.items(), notices.items());
    assert_eq!(
        texts(&again),
        ["git broke", "origin/main has 1 commit you do not have yet.", "bob opened issue #4: Broken"]
    );

    let id = again.items()[1].id.clone();
    assert!(again.set_read(true, |notice| notice.id == id).is_some());
    assert!(again.set_read(true, |notice| notice.id == id).is_none());
    assert_eq!(again.unread(), 1);
    let _ = again.set_read(false, |notice| notice.id == id);
    assert_eq!(again.unread(), 2);
    let _ = again.set_read(true, |_| true);
    assert_eq!(again.badge(), None);
    assert!(again.remove(&id).is_some());
    assert!(again.remove(&id).is_none());
    assert_eq!(again.items().len(), 2);
    assert_eq!(again.clear().unwrap().value, json!([]));
    assert!(again.items().is_empty());
}

/// Both interfaces use the same list.
#[test]
fn are_stored_the_way_the_web_interface_does() {
    let mut notices = loaded();
    let saved = json!([
        { "kind": "pull", "path": "/a", "repo": "a", "number": 12, "title": "T", "author": "ann", "url": "https://x/12", "id": "pull\0/a\u{0}12", "at": 5, "read": true },
        { "kind": "pulls", "path": "/a", "repo": "a", "count": 6, "id": "pulls\0/a", "at": 4, "read": false },
        { "kind": "commits", "path": "/a", "repo": "a", "upstream": "origin/main", "count": 3, "id": "commits\0/a\0origin/main", "at": 3, "read": false },
        { "kind": "update", "version": "0.2.0", "id": "update:0.2.0", "at": 2, "read": false },
        { "kind": "error", "text": "x", "id": "error:x", "at": 1, "read": true },
    ]);
    let mut web = Notices::default();
    let _ = web.load("default", Some(&saved));
    assert_eq!(web.items().len(), 5);
    for notice in web.items().iter().rev() {
        let _ = notices.add(notice.at, notice.facts.clone(), notice.read);
    }
    assert_eq!(notices.items(), web.items());
    assert_eq!(notices.set_read(true, |notice| notice.at == 2).unwrap().value[0], saved[0]);
}

#[test]
fn one_that_makes_no_sense_does_not_take_the_others_along() {
    let mut notices = Notices::default();
    let good = json!({ "kind": "error", "text": "x", "id": "error:x", "at": 1, "read": false });
    let _ = notices.load("default", Some(&json!([{ "kind": "future" }, good, 5])));
    assert_eq!(notices.items().len(), 1);
    let _ = notices.load("work", Some(&json!("x")));
    assert!(notices.items().is_empty());
}

/// Another interface or a newer GitGud may note more than this one knows.
#[test]
fn a_notice_nobody_here_knows_is_left_out() {
    let known = json!({ "kind": "native", "id": "native", "at": 1, "read": false });
    let saved = json!([{ "kind": "later", "id": "later", "at": 2, "read": false }, known]);
    let mut notices = Notices::default();
    let _ = notices.load("default", Some(&saved));
    assert_eq!(texts(&notices), ["Try the native interface?"]);
    assert_eq!(notices.add(3, Facts::Native, false).unwrap().value[0]["id"], "native");
    assert_eq!(notices.items().len(), 1);
}

#[test]
fn the_same_news_replaces_the_older_entry() {
    let mut notices = loaded();
    let _ = notices.add(1, commits(1), true);
    let _ = notices.add(2, error("x"), true);
    let _ = notices.add(3, commits(4), false);
    assert_eq!(texts(&notices), ["origin/main has 4 commits you do not have yet.", "x"]);
    assert_eq!(notices.unread(), 1);
}

#[test]
fn at_most_a_hundred_are_kept() {
    let mut notices = loaded();
    for n in 0..120 {
        let _ = notices.add(n, error(&n.to_string()), false);
    }
    assert_eq!((notices.items().len(), notices.badge().as_deref()), (100, Some("99+")));
    assert_eq!(notices.items()[0].facts, error("119"));
}

/// "belong to the profile"
#[test]
fn belong_to_the_profile() {
    let mut notices = Notices::default();
    assert!(notices.add(1, error("early"), true).is_none()); // nobody knows yet whose it is
    let save = notices.load(
        "default",
        Some(&json!([{ "kind": "error", "text": "old", "id": "error:old", "at": 0, "read": true }])),
    );
    assert_eq!(save.unwrap().key, "gg.notices.default");
    assert_eq!(texts(&notices), ["early", "old"]);
    assert!(notices.load("default", None).is_none());
    assert_eq!(notices.items().len(), 2);
    let _ = notices.load("work", None);
    assert!(notices.items().is_empty());
    assert_eq!((forget("work").key.as_str(), forget("work").value), ("gg.notices.work", Value::Null));
}

#[test]
fn count_new_commits_as_read_once_they_are_pulled() {
    let at =
        |behind, upstream: &str| StatusReport { behind, upstream: Some(upstream.into()), ..status(vec![]) };
    let mut notices = loaded();
    let _ = notices.add(1, commits(3), false);
    assert!(notices.settle_commits("/src/alpha", &at(3, "origin/main")).is_none());
    assert!(notices.settle_commits("/src/beta", &at(0, "origin/main")).is_none());
    assert!(notices.settle_commits("/src/alpha", &at(0, "origin/other")).is_none());
    assert!(notices.settle_commits("/src/alpha", &at(0, "origin/main")).is_some());
    assert_eq!(notices.unread(), 0);
}

#[test]
fn come_as_one_line_when_there_are_many() {
    let told = |kind, numbers: std::ops::Range<u64>| from_news("/a", "a", kind, numbers.map(item).collect());
    assert_eq!(told(Kind::Pulls, 0..5).len(), 5);
    assert_eq!(told(Kind::Pulls, 0..6), [Facts::Pulls { path: "/a".into(), repo: "a".into(), count: 6 }]);
    assert_eq!(told(Kind::Issues, 0..9), [Facts::Issues { path: "/a".into(), repo: "a".into(), count: 9 }]);
}

#[test]
fn an_older_version_is_no_news_any_more() {
    let mut notices = loaded();
    let _ = notices.add(1, Facts::Update { version: "0.2.0".into() }, false);
    assert!(notices.settle_updates(Some("0.2.0")).is_none());
    assert!(notices.settle_updates(Some("0.3.0")).is_some());
    assert_eq!(notices.unread(), 0);
}
