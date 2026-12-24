//! "going back and forward" in `shell.test.tsx`, with a clock.

use gud_ui_core::changes::{OpenFile, Side};
use gud_ui_core::history::*;

use crate::oid;

fn repo(path: &str, commit: Option<u64>) -> Place {
    Place::Repo { path: path.into(), commit: commit.map(oid), commit_file: None, changed_file: None }
}

fn changed(path: &str, file: &str, side: Side) -> Place {
    let changed_file = Some(OpenFile { path: file.into(), side });
    Place::Repo { path: path.into(), commit: None, commit_file: None, changed_file }
}

/// A history, what is on the screen, and a clock.
struct Walk {
    history: History,
    here: Place,
    now: i64,
}

impl Walk {
    fn new(start: Place) -> Self {
        let mut walk = Walk { history: History::default(), here: Place::Home, now: 1_000_000 };
        walk.to(start);
        walk
    }
    /// The user goes somewhere, a second after the last step.
    fn to(&mut self, place: Place) {
        self.now += 1000;
        self.quickly_to(place);
    }
    fn quickly_to(&mut self, place: Place) {
        self.here = place;
        self.history.record(self.now, self.here.clone());
    }
    fn go(&mut self, step: Step, exists: impl Fn(&Place) -> bool) -> bool {
        let Some(place) = self.history.go(self.now, step, self.here.clone(), exists) else { return false };
        self.here = place;
        // The window notes where it is after each change, this one included.
        self.history.record(self.now, self.here.clone());
        true
    }
    fn back(&mut self) -> bool {
        self.go(Step::Back, |_| true)
    }
    fn forward(&mut self) -> bool {
        self.go(Step::Forward, |_| true)
    }
}

#[test]
fn returns_to_commits_their_files_other_repositories_and_pages() {
    let file = Place::Repo {
        path: "alpha".into(),
        commit: Some(oid(2)),
        commit_file: Some("src/a.ts".into()),
        changed_file: None,
    };
    let places = [
        repo("alpha", None),
        repo("alpha", Some(2)),
        file,
        repo("beta", None),
        Place::Settings(SettingsTab::Ai),
        Place::Focus,
        Place::Home,
    ];
    let mut walk = Walk::new(places[0].clone());
    for place in &places[1..] {
        walk.to(place.clone());
    }
    for place in places[..6].iter().rev() {
        assert!(walk.back());
        assert_eq!(walk.here, *place);
    }
    assert!(!walk.back());
    for place in &places[1..] {
        assert!(walk.forward());
        assert_eq!(walk.here, *place);
    }
    assert!(!walk.forward());
    assert_eq!(walk.here, places[6]);
}

#[test]
fn forgets_what_was_ahead_once_something_else_is_opened() {
    let mut walk = Walk::new(repo("alpha", None));
    walk.to(repo("alpha", Some(2)));
    walk.back();
    walk.to(repo("alpha", Some(1)));
    assert!(!walk.forward());
    assert!(walk.back());
    assert_eq!(walk.here, repo("alpha", None));
}

#[test]
fn counts_commits_passed_with_a_held_arrow_key_as_one_step() {
    let mut walk = Walk::new(repo("alpha", None));
    walk.to(repo("alpha", Some(1)));
    walk.to(repo("alpha", Some(2)));
    walk.now += 399;
    walk.quickly_to(repo("alpha", Some(3)));
    walk.back();
    assert_eq!(walk.here, repo("alpha", Some(1)));
    // Right after going back, the next commit is a new place.
    walk.quickly_to(repo("alpha", Some(4)));
    walk.back();
    assert_eq!(walk.here, repo("alpha", Some(1)));
    // Another repository is one too, however quickly it is chosen.
    walk.quickly_to(repo("beta", Some(5)));
    walk.back();
    assert_eq!(walk.here, repo("alpha", Some(1)));
    walk.to(repo("alpha", Some(6)));
    walk.quickly_to(repo("beta", Some(7)));
    walk.back();
    assert_eq!(walk.here, repo("alpha", Some(6)));
}

#[test]
fn skips_closed_repositories_and_files_without_changes() {
    let mut walk = Walk::new(repo("alpha", None));
    walk.to(changed("alpha", "src/new.ts", Side::Unstaged));
    walk.to(repo("beta", None));
    walk.to(repo("gamma", None));
    let open = |place: &Place| !matches!(place, Place::Repo { path, .. } if path == "beta");
    assert!(walk.go(Step::Back, open));
    assert_eq!(walk.here, changed("alpha", "src/new.ts", Side::Unstaged));
    assert!(walk.go(Step::Forward, open));
    assert_eq!(walk.here, repo("gamma", None));
    let committed =
        |place: &Place| open(place) && !matches!(place, Place::Repo { changed_file: Some(_), .. });
    assert!(walk.go(Step::Back, committed));
    assert_eq!(walk.here, repo("alpha", None));
}

#[test]
fn a_file_that_was_staged_is_still_the_same_place() {
    let mut walk = Walk::new(repo("alpha", None));
    walk.to(changed("alpha", "a", Side::Unstaged));
    walk.to(changed("alpha", "a", Side::Staged));
    walk.back();
    assert_eq!(walk.here, repo("alpha", None));
    walk.forward();
    assert_eq!(walk.here, changed("alpha", "a", Side::Staged));
}

#[test]
fn notes_where_the_user_is_before_leaving() {
    let mut walk = Walk::new(repo("alpha", None));
    walk.to(repo("alpha", Some(1)));
    walk.here = repo("alpha", Some(2)); // not recorded yet
    walk.now += 1000;
    walk.back();
    assert_eq!(walk.here, repo("alpha", Some(1)));
    walk.forward();
    assert_eq!(walk.here, repo("alpha", Some(2)));
}

#[test]
fn keeps_a_hundred_places_and_none_of_another_profile() {
    let mut walk = Walk::new(Place::Home);
    for n in 0..150 {
        walk.to(repo("alpha", Some(n)));
    }
    let mut steps = 0;
    while walk.back() {
        steps += 1;
    }
    assert_eq!((steps, &walk.here), (99, &repo("alpha", Some(50))));
    walk.history.clear();
    assert!(!walk.forward() && !walk.back());
}
