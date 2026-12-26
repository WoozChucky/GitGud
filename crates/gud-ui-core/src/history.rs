//! Where the user has been, to go back and forward as in a browser.

use crate::changes::OpenFile;
use crate::{since, Millis};

const LIMIT: usize = 100;
/// Commits passed faster than this, as with a held arrow key, are not places.
const PASSING: Millis = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsTab {
    Profile,
    General,
    Edit,
    Tools,
    Ai,
    Integrations,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Settings(SettingsTab),
    Focus,
    /// The start page.
    Home,
    Repo {
        path: String,
        /// None for the changes in the folder.
        commit: Option<String>,
        /// The file of that commit in the middle.
        commit_file: Option<String>,
        /// The changed file in the middle.
        changed_file: Option<OpenFile>,
    },
}

impl Place {
    /// Staging a file moves it to the other list, but it is the same file.
    fn is(&self, other: &Place) -> bool {
        match (self, other) {
            (
                Place::Repo { path, commit, commit_file, changed_file },
                Place::Repo { path: path2, commit: commit2, commit_file: file2, changed_file: changed2 },
            ) => {
                let name = |file: &Option<OpenFile>| file.as_ref().map(|file| file.path.clone());
                path == path2
                    && commit == commit2
                    && commit_file == file2
                    && name(changed_file) == name(changed2)
            }
            _ => self == other,
        }
    }

    /// The repository, when this is one of its commits.
    fn commit_in(&self) -> Option<&str> {
        match self {
            Place::Repo { path, commit: Some(_), .. } => Some(path),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Back,
    Forward,
}

#[derive(Debug, Default)]
pub struct History {
    places: Vec<Place>,
    /// The place on the screen; 0 when there is none yet.
    at: usize,
    /// When the user got there; None after going back or forward.
    arrived: Option<Millis>,
}

impl History {
    /// For another profile.
    pub fn clear(&mut self) {
        *self = History::default();
    }

    /// Notes where the user is. Call it once for each thing they do, after all
    /// it changes, but not while the start or a change of profile is running.
    pub fn record(&mut self, now: Millis, place: Place) {
        let mut keep = self.at + 1;
        if let Some(last) = self.places.get_mut(self.at) {
            if last.is(&place) {
                *last = place;
                return;
            }
            let quick = self.arrived.is_some_and(|then| since(then, now) < PASSING);
            if quick && last.commit_in().is_some() && last.commit_in() == place.commit_in() {
                keep = self.at;
            }
        }
        self.arrived = Some(now);
        self.places.truncate(keep);
        self.places.push(place);
        if self.places.len() > LIMIT {
            self.places.remove(0);
        }
        self.at = self.places.len() - 1;
    }

    /// The place to show next, from `here`. `exists` says whether one can still
    /// be shown: tabs are closed, commits leave the graph and files are
    /// committed.
    pub fn go(
        &mut self,
        now: Millis,
        step: Step,
        here: Place,
        exists: impl Fn(&Place) -> bool,
    ) -> Option<Place> {
        self.record(now, here.clone());
        let fits = |(_, place): &(usize, &Place)| !place.is(&here) && exists(place);
        let places = self.places.iter().enumerate();
        let (at, place) = match step {
            Step::Back => places.take(self.at).rev().find(fits),
            Step::Forward => places.skip(self.at + 1).find(fits),
        }?;
        let place = place.clone();
        self.at = at;
        self.arrived = None;
        Some(place)
    }
}
