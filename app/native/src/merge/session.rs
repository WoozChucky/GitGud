//! What was done to a file in conflict and is not saved yet. It exists nowhere
//! else, so it outlives the view, the tab and a change of the profile. Only
//! closing the file or GitGud ends it, and both ask before.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{prelude::*, App, Entity, EntityId, Global, SharedString, Window};
use gud_git::ops::conflicts::ConflictFile;
use gud_git::ops::{Named, ReadFrom, Stages, StoppedKind};
use gud_merge::Merge;
use gud_ui_core::t;

use super::sides::{Both, Sheet, Sides};
use super::solving::{language, Solving};
use crate::app::RepoState;
use crate::overlay::{Answer, ConfirmDialog};
use crate::texts::{texts, Translate as _};

/// A file of a repository in the tab of a profile.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Key {
    profile: String,
    repo: String,
    file: String,
}

impl Key {
    pub(super) fn new(repo: &RepoState, file: &str) -> Self {
        Self {
            profile: repo.profile().as_str().to_owned(),
            repo: repo.path().to_owned(),
            file: file.to_owned(),
        }
    }
}

/// What was read, all of it made ready on other threads.
pub(super) struct Read {
    pub merge: Merge,
    pub sheet: Sheet,
    pub from: ReadFrom,
    pub names: Both<Named>,
    pub kind: Option<StoppedKind>,
    pub stages: Stages,
    /// The user wanted to begin anew, whatever is in the folder.
    pub is_wanted: bool,
}

pub struct Session {
    pub solving: Entity<Solving>,
    pub sides: Entity<Sides>,
    /// The headings of the sides, see [`name`].
    pub(super) names: Both<(SharedString, SharedString)>,
    /// The versions, which tell this conflict from the next one of the file.
    pub(super) stages: Stages,
    /// What the file may be when it is replaced without a question: as it was
    /// read, and as it was written from here.
    pub(super) known: Vec<Option<String>>,
    /// The file as it was seen last.
    pub(super) seen: Option<String>,
    /// How often something had changed when it was saved.
    saved: u64,
    /// Somebody else has changed the file, or its conflict is gone.
    pub(super) is_changed: bool,
    pub(super) is_gone: bool,
    /// Git divided the versions again, because the file could not be read.
    pub(super) is_from_versions: bool,
    pub(super) is_saving: bool,
}

#[derive(Default)]
struct Sessions {
    all: HashMap<Key, Entity<Session>>,
    unseen: HashMap<Key, Unseen>,
}

/// Suggestions that were saved into the file, and nobody has looked at them. They
/// are in it until it is saved again or solved, whether it is open here or not.
struct Unseen {
    stages: Stages,
    count: usize,
    /// Who has saved them, and knows what was looked at since.
    session: EntityId,
}

impl Global for Sessions {}

/// The commit that a side is from, for its heading: a name, and what is said
/// behind it.
fn name(of: &Named, instead: SharedString) -> (SharedString, SharedString) {
    let short = of.oid.as_deref().map(|oid| oid.get(..7).unwrap_or(oid));
    let subject = of.subject.as_deref();
    match (of.branch.as_deref(), short) {
        (Some(branch), short) => {
            let rest: Vec<&str> = short.into_iter().chain(subject).collect();
            (branch.to_owned().into(), rest.join(" ").into())
        }
        (None, Some(short)) => (short.to_owned().into(), subject.unwrap_or_default().to_owned().into()),
        (None, None) => (instead, subject.unwrap_or_default().to_owned().into()),
    }
}

impl Session {
    pub(super) fn new(path: &str, read: Read, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Read { merge, sheet, from, names, kind, stages, is_wanted } = read;
        let (seen, known, is_from_versions) = match from {
            ReadFrom::Folder => {
                let file = Some(merge.file());
                (file.clone(), vec![file], false)
            }
            ReadFrom::Versions { file_was_changed, file } => {
                // Somebody's work is only replaced when that is wanted.
                let known = if file_was_changed && !is_wanted { Vec::new() } else { vec![file.clone()] };
                (file, known, !is_wanted)
            }
        };
        let mut names = Both {
            ours: name(&names.ours, cx.t("tabs.changes.ours")),
            theirs: name(&names.theirs, cx.t("tabs.changes.theirs")),
        };
        if kind == Some(StoppedKind::Revert) {
            // It brings back what was there before that commit.
            let theirs = &mut names.theirs.0;
            *theirs = t("merge.before").with("name", &*theirs).text(&texts(cx)).into();
        }
        let titles = Both { ours: names.ours.0.clone(), theirs: names.theirs.0.clone() };
        let label = t("merge.result").with("path", path).text(&texts(cx));
        let language = language(path, merge.result());
        let solving = cx.new(|cx| Solving::new(merge, label, language, window, cx));
        let sides = cx.new(|cx| Sides::new(&solving, Arc::new(sheet), path, titles, cx));
        Self {
            solving,
            sides,
            names,
            stages,
            known,
            seen,
            saved: 0,
            is_changed: false,
            is_gone: false,
            is_from_versions,
            is_saving: false,
        }
    }

    /// Whether something was done here that is in no file. Something that was
    /// typed and taken away again counts too.
    pub(super) fn is_unsaved(&self, cx: &App) -> bool {
        let solving = self.solving.read(cx);
        solving.changes() != self.saved || solving.field().read(cx).is_composing(cx)
    }

    /// What was there after so many changes is in the file now.
    pub(super) fn has_saved(&mut self, changes: u64) {
        self.saved = changes;
        (self.is_changed, self.is_gone, self.is_from_versions) = (false, false, false);
    }
}

fn sessions(cx: &mut App) -> &mut Sessions {
    if !cx.has_global::<Sessions>() {
        cx.set_global(Sessions::default());
    }
    cx.global_mut::<Sessions>()
}

pub(super) fn get(key: &Key, cx: &App) -> Option<Entity<Session>> {
    cx.try_global::<Sessions>()?.all.get(key).cloned()
}

pub(super) fn keep(key: Key, session: Entity<Session>, cx: &mut App) {
    remember_looks(&key, cx);
    let before = sessions(cx).all.insert(key, session);
    drop(before);
}

pub(super) fn forget(key: &Key, cx: &mut App) {
    remember_looks(key, cx);
    let gone = sessions(cx).all.remove(key);
    drop(gone);
}

/// How many suggestions are in this file that nobody has looked at.
pub(crate) fn unseen(repo: &RepoState, file: &ConflictFile, cx: &App) -> usize {
    let key = Key::new(repo, &file.path);
    let of = cx.try_global::<Sessions>().and_then(|sessions| sessions.unseen.get(&key));
    of.filter(|of| of.stages == file.stages).map_or(0, |of| looked_at(&key, of, cx))
}

/// What is left of them. Something that is not saved says nothing about the file.
fn looked_at(key: &Key, of: &Unseen, cx: &App) -> usize {
    let session = get(key, cx).filter(|session| session.entity_id() == of.session);
    let session = session.filter(|session| !session.read(cx).is_unsaved(cx));
    session.map_or(of.count, |session| session.read(cx).solving.read(cx).unseen())
}

/// Before the session goes.
fn remember_looks(key: &Key, cx: &mut App) {
    let of = cx.try_global::<Sessions>().and_then(|sessions| sessions.unseen.get(key));
    let Some(count) = of.map(|of| looked_at(key, of, cx)) else { return };
    if let Some(of) = sessions(cx).unseen.get_mut(key) {
        of.count = count;
    }
}

/// The file has what this session has now, and so many suggestions in it that
/// nobody has looked at.
pub(super) fn has_written(key: &Key, session: &Entity<Session>, count: usize, cx: &mut App) {
    let of = Unseen { stages: session.read(cx).stages.clone(), count, session: session.entity_id() };
    match count {
        0 => drop(sessions(cx).unseen.remove(key)),
        _ => drop(sessions(cx).unseen.insert(key.clone(), of)),
    }
}

/// These are in conflict now. What was suggested for others is of no interest.
pub(crate) fn follow_conflicts(profile: &str, repo: &str, now: &[ConflictFile], cx: &mut App) {
    if cx.try_global::<Sessions>().is_none_or(|sessions| sessions.unseen.is_empty()) {
        return;
    }
    let is_now =
        |key: &Key, of: &Unseen| now.iter().any(|file| file.path == key.file && file.stages == of.stages);
    sessions(cx).unseen.retain(|key, of| key.profile != profile || key.repo != repo || is_now(key, of));
}

/// The files with work that is not saved, with the path of their repository.
fn unsaved(cx: &App) -> Vec<&Key> {
    let Some(sessions) = cx.try_global::<Sessions>() else { return Vec::new() };
    let mut files: Vec<&Key> = sessions
        .all
        .iter()
        .filter(|(_, session)| session.read(cx).is_unsaved(cx))
        .map(|(key, _)| key)
        .collect();
    files.sort_by_key(|key| (&key.repo, &key.file));
    files
}

/// Whether there is such work on this file.
pub(crate) fn is_unsaved(repo: &RepoState, file: &str, cx: &App) -> bool {
    get(&Key::new(repo, file), cx).is_some_and(|session| session.read(cx).is_unsaved(cx))
}

/// The file that a repository comes back with when its tab is opened again.
pub(crate) fn unsaved_in(profile: &str, repo: &str, cx: &App) -> Option<String> {
    let of = |key: &&Key| key.profile == profile && key.repo == repo;
    unsaved(cx).into_iter().find(of).map(|key| key.file.clone())
}

/// Before GitGud ends: whether that may be, as far as the conflicts go. `None`
/// when there is nothing to ask about.
pub fn may_end(window: &mut Window, cx: &mut App) -> Option<Answer<bool>> {
    let files: Vec<String> = unsaved(cx).into_iter().map(|key| key.file.clone()).collect();
    if files.is_empty() {
        return None;
    }
    let message = t("merge.endHint").with("files", files.join("\n")).text(&texts(cx));
    let dialog = ConfirmDialog::new(cx.t("merge.endTitle")).message(message);
    Some(dialog.confirm_label(cx.t("merge.endAll")).danger().ask(window, cx))
}

/// The id of a profile that is gone is given to another one.
pub(crate) fn forget_profile(id: &str, cx: &mut App) {
    let sessions = sessions(cx);
    sessions.all.retain(|key, _| key.profile != id);
    sessions.unseen.retain(|key, _| key.profile != id);
}
