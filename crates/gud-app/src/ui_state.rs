//! What an interface remembers by itself: sizes, folds, hidden branches,
//! notices, and texts nobody has finished yet. One file for all profiles and
//! for every interface; what the keys and values mean is theirs to know.
//!
//! Some values are private texts. None of them, and no error that could quote
//! one, may reach a log or the output of `Debug`.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{problems, Core};

const FILE: &str = "ui-state.json";
const VERSION: u32 = 1;
/// Changes come in bursts, such as while a pane is dragged or a text typed.
const WAIT: Duration = Duration::from_millis(300);
/// While the file cannot be written, the time between two tries grows to this.
const LONGEST_WAIT: Duration = Duration::from_secs(30);
/// What starts the keys of texts somebody typed. Everything else can be set
/// again without much thought.
const TEXTS: [&str; 2] = ["gg.draft.", "gg.pull-draft."];
const UNSAVED_TEXT: &str =
    "An unfinished commit message or pull request cannot be saved right now and would be lost. Try again in \
     a moment, or copy the text and empty its fields first.";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
    pub version: u32,
    /// Whether the web interface has handed over what it kept by itself.
    pub imported: bool,
    pub values: BTreeMap<String, Value>,
}

impl Default for UiState {
    fn default() -> Self {
        Self { version: VERSION, imported: false, values: BTreeMap::new() }
    }
}

/// Neither keys, which contain paths, nor values.
impl std::fmt::Debug for UiState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "UiState({} values, imported: {})", self.values.len(), self.imported)
    }
}

/// The file, and what it should contain by now.
pub(crate) struct Store {
    path: PathBuf,
    memory: Mutex<Memory>,
    /// Held while writing, so that an older state never replaces a newer one.
    writing: Mutex<()>,
    /// The last try to write failed, which has been noted.
    failing: AtomicBool,
}

struct Memory {
    state: UiState,
    /// What the file has.
    written: UiState,
    /// Somebody is going to call `save`, until `is_done`.
    scheduled: bool,
    /// False when the file holds something that could not be read or put
    /// aside. It is left alone then.
    writable: bool,
    /// Another GitGud has the file now.
    let_go: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Store {
    /// With what went wrong, for the problem log.
    fn open(folder: &Path) -> (Self, Option<String>) {
        let path = folder.join(FILE);
        let (state, writable, trouble) = load(&path);
        let memory = Memory { written: state.clone(), state, scheduled: false, writable, let_go: false };
        let (memory, writing, failing) = (Mutex::new(memory), Mutex::new(()), AtomicBool::new(false));
        (Self { path, memory, writing, failing }, trouble)
    }

    fn state(&self) -> UiState {
        lock(&self.memory).state.clone()
    }

    /// `change` tells whether it changed anything. True when the caller has to
    /// see to it that `save` is called, until `is_done`.
    fn change(&self, change: impl FnOnce(&mut UiState) -> bool) -> bool {
        let mut memory = lock(&self.memory);
        change(&mut memory.state) && !std::mem::replace(&mut memory.scheduled, true)
    }

    /// False when the file is still behind and `save` has to be called again.
    fn is_done(&self) -> bool {
        let mut memory = lock(&self.memory);
        memory.scheduled = memory.writable && !memory.let_go && memory.state != memory.written;
        !memory.scheduled
    }

    /// Writes the file if it is behind, and tells whether it was.
    fn save(&self) -> std::io::Result<bool> {
        let _writing = lock(&self.writing);
        let state = {
            let memory = lock(&self.memory);
            if !memory.writable || memory.let_go || memory.state == memory.written {
                return Ok(false);
            }
            memory.state.clone()
        };
        gud_store::replace_file(&self.path, &serde_json::to_vec_pretty(&state)?)?;
        lock(&self.memory).written = state;
        Ok(true)
    }

    /// `save` for those who cannot do anything about a failure. False after one.
    fn try_to_save(&self) -> bool {
        let saved = self.save();
        let failed_before = self.failing.swap(saved.is_err(), Ordering::Relaxed);
        if let (Err(e), false) = (&saved, failed_before) {
            problems::note(&format!("{FILE} cannot be written: {e}"));
        }
        saved.is_ok()
    }

    /// Whether the file belongs to another GitGud from now on.
    fn let_go(&self, let_go: bool) {
        let _writing = lock(&self.writing);
        lock(&self.memory).let_go = let_go;
    }

    /// Whether there is a text that the file does not have.
    fn has_unsaved_text(&self) -> bool {
        let memory = lock(&self.memory);
        let (state, written) = (&memory.state.values, &memory.written.values);
        state.iter().any(|(key, value)| is_text(key, value) && written.get(key) != Some(value))
    }
}

/// A draft in which something is written, not only ticked.
fn is_text(key: &str, value: &Value) -> bool {
    let written = |field: &Value| field.as_str().is_some_and(|text| !text.trim().is_empty());
    TEXTS.iter().any(|start| key.starts_with(start))
        && value.as_object().is_some_and(|draft| draft.values().any(written))
}

/// The state, whether the file may be replaced, and what went wrong.
fn load(path: &Path) -> (UiState, bool, Option<String>) {
    let bytes = match gud_store::while_in_use(|| std::fs::read(path)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return (UiState::default(), true, None),
        Err(e) => {
            let trouble = format!("{FILE} cannot be read, so nothing is remembered this time: {e}");
            return (UiState::default(), false, Some(trouble));
        }
    };
    if let Ok(state) = serde_json::from_slice::<UiState>(&bytes) {
        if state.version == VERSION {
            return (state, true, None);
        }
    }
    // Without the parser's reason, which could quote a draft.
    let (reason, name) = match version(&bytes) {
        Some(newer) if newer > VERSION.into() => ("is from a newer GitGud", format!("{FILE}.v{newer}")),
        _ => ("makes no sense", format!("{FILE}.bad")),
    };
    match gud_store::while_in_use(|| std::fs::rename(path, path.with_file_name(&name))) {
        Ok(()) => (UiState::default(), true, Some(format!("{FILE} {reason}; it is kept as {name}"))),
        Err(e) => (UiState::default(), false, Some(format!("{FILE} {reason} and cannot be put aside: {e}"))),
    }
}

/// Of a file whose values this version may not understand.
fn version(bytes: &[u8]) -> Option<u64> {
    serde_json::from_slice::<Value>(bytes).ok()?.get("version")?.as_u64()
}

fn set(state: &mut UiState, key: String, value: Value) -> bool {
    if value.is_null() {
        return state.values.remove(&key).is_some();
    }
    if state.values.get(&key) == Some(&value) {
        return false;
    }
    state.values.insert(key, value);
    true
}

fn import(state: &mut UiState, values: BTreeMap<String, Value>) -> bool {
    if state.imported {
        return false;
    }
    state.imported = true;
    for (key, value) in values.into_iter().filter(|(_, value)| !value.is_null()) {
        state.values.entry(key).or_insert(value);
    }
    true
}

impl Core {
    /// Read when it is first needed: by then a GitGud that ran before this one
    /// has written the last of it.
    fn ui_state(&self) -> &Store {
        self.ui_state_store().get_or_init(|| {
            let (store, trouble) = Store::open(&gud_store::Settings::dir());
            if let Some(trouble) = trouble {
                problems::note(&trouble);
            }
            store
        })
    }

    /// Everything remembered.
    pub fn ui_state_all(&self) -> Result<UiState, String> {
        Ok(self.ui_state().state())
    }

    /// Remembers a value; null forgets it. The file follows a moment later.
    pub fn ui_state_set(&self, key: String, value: Value) -> Result<(), String> {
        self.change_ui_state(|state| set(state, key, value));
        Ok(())
    }

    /// Takes over what the web interface kept by itself so far, once: what is
    /// known already stays, and a second time does nothing. Returns what is
    /// remembered now.
    pub fn ui_state_import(&self, values: BTreeMap<String, Value>) -> Result<UiState, String> {
        self.change_ui_state(|state| import(state, values));
        self.ui_state_all()
    }

    fn change_ui_state(&self, change: impl FnOnce(&mut UiState) -> bool) {
        if !self.ui_state().change(change) {
            return;
        }
        let core = self.clone();
        self.runtime().spawn(async move {
            let mut wait = WAIT;
            loop {
                tokio::time::sleep(wait).await;
                let core = core.clone();
                let tried = tokio::task::spawn_blocking(move || {
                    let store = core.ui_state();
                    (store.try_to_save(), store.is_done())
                });
                match tried.await {
                    Ok((true, false)) => wait = WAIT, // changed again meanwhile
                    Ok((false, false)) => wait = LONGEST_WAIT.min(wait * 2),
                    _ => return, // done, or the runtime is shutting down
                }
            }
        });
    }

    /// Writes at once what the file does not have yet. An error means that a
    /// text somebody typed would be lost if GitGud ended now. Before something
    /// that can wait, such as an update, call this and obey;
    /// [`shutdown`](Self::shutdown) writes too, but is not stopped by it.
    /// Losing a pane size is no error: it must not keep anybody from an update.
    pub fn save_ui_state(&self) -> Result<(), String> {
        let Some(store) = self.ui_state_store().get() else { return Ok(()) };
        store.try_to_save();
        if store.has_unsaved_text() {
            return Err(UNSAVED_TEXT.into());
        }
        Ok(())
    }

    /// While another GitGud has the file, this one only remembers, and writes
    /// once the file is its own again. Letting go fails when a text somebody
    /// typed would be lost by it.
    pub(crate) fn let_go_of_ui_state(&self, let_go: bool) -> Result<(), String> {
        let store = self.ui_state(); // also read by now, not after the other one wrote it
        store.let_go(let_go);
        if !let_go {
            self.change_ui_state(|_| true);
        } else if store.has_unsaved_text() {
            store.let_go(false);
            return Err(UNSAVED_TEXT.into());
        }
        Ok(())
    }

    /// Drops the notices and news of a profile. A new one starts with this as
    /// well: older versions use the id of a deleted one again.
    pub(crate) fn forget_profile(&self, id: &str) {
        self.change_ui_state(|state| {
            let known = state.values.len();
            for key in ["gg.notices.", "gg.news."] {
                state.values.remove(&format!("{key}{id}"));
            }
            state.values.len() != known
        });
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;
    use tempfile::{tempdir, TempDir};

    use super::*;

    fn open(folder: &Path) -> Store {
        Store::open(folder).0
    }

    fn store() -> (TempDir, Store) {
        let folder = tempdir().unwrap();
        let store = open(folder.path());
        (folder, store)
    }

    fn values(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
        pairs.iter().map(|(key, value)| (key.to_string(), value.clone())).collect()
    }

    #[test]
    fn a_hundred_quick_changes_are_written_once() {
        let (folder, store) = store();
        let asked =
            (0..100).filter(|&n| store.change(|state| set(state, "gg.split.l".into(), json!(n)))).count();
        assert_eq!(asked, 1, "one of them has to see to the file");
        assert!(!folder.path().join(FILE).exists(), "written too early");
        assert!(store.save().unwrap(), "nothing written");
        assert!(!store.save().unwrap(), "written twice");
        assert!(store.is_done());
        assert_eq!(open(folder.path()).state().values, values(&[("gg.split.l", json!(99))]));
        assert!(store.change(|state| set(state, "gg.split.l".into(), json!(1))), "the next one counts again");
    }

    #[test]
    fn the_same_value_again_is_no_change() {
        let (_folder, store) = store();
        assert!(store.change(|state| set(state, "a".into(), json!([1, 2]))));
        store.save().unwrap();
        assert!(store.is_done());
        assert!(!store.change(|state| set(state, "a".into(), json!([1, 2]))));
        assert!(!store.change(|state| set(state, "unknown".into(), Value::Null)));
        assert!(!store.save().unwrap());
        assert!(store.change(|state| set(state, "a".into(), Value::Null)));
        assert!(store.state().values.is_empty());
    }

    #[test]
    fn the_file_says_what_it_is() {
        let (folder, store) = store();
        store.change(|state| import(state, values(&[("gg.rpView.C:\\a", json!("tree"))])));
        store.save().unwrap();
        let file: Value = serde_json::from_slice(&fs::read(folder.path().join(FILE)).unwrap()).unwrap();
        assert_eq!(file, json!({ "version": 1, "imported": true, "values": { "gg.rpView.C:\\a": "tree" } }));
        let left: Vec<_> =
            fs::read_dir(folder.path()).unwrap().map(|file| file.unwrap().file_name()).collect();
        assert_eq!(left, [FILE]);
    }

    #[test]
    fn an_import_happens_once_and_overwrites_nothing() {
        let (_folder, store) = store();
        store.change(|state| set(state, "gg.split.l".into(), json!(300)));
        let old =
            values(&[("gg.split.l", json!(200)), ("gg.split.r", json!(400)), ("gg.sections", Value::Null)]);
        store.change(|state| import(state, old.clone()));
        let expected = values(&[("gg.split.l", json!(300)), ("gg.split.r", json!(400))]);
        assert_eq!(store.state(), UiState { version: 1, imported: true, values: expected });

        store.change(|state| set(state, "gg.split.r".into(), Value::Null));
        assert!(!store.change(|state| import(state, old)), "imported again");
        assert_eq!(store.state().values, values(&[("gg.split.l", json!(300))]));
    }

    #[test]
    fn a_damaged_file_is_kept_and_the_start_goes_on() {
        for damage in ["", "{", "7", r#"{"version":1,"values":"x"}"#, r#"{"version":"2"}"#, "\0\0"] {
            let folder = tempdir().unwrap();
            let (file, bad) = (folder.path().join(FILE), folder.path().join("ui-state.json.bad"));
            fs::write(&bad, "an older one").unwrap();
            fs::write(&file, damage).unwrap();
            let (store, trouble) = Store::open(folder.path());
            assert_eq!(
                trouble.as_deref(),
                Some("ui-state.json makes no sense; it is kept as ui-state.json.bad")
            );
            assert_eq!(store.state(), UiState::default(), "{damage}");
            assert_eq!(fs::read_to_string(&bad).unwrap(), damage);
            store.change(|state| set(state, "a".into(), json!(1)));
            assert!(store.save().unwrap());
            assert_eq!(open(folder.path()).state().values, values(&[("a", json!(1))]));
        }
    }

    /// Going back to an older GitGud and forth again must not cost a draft.
    #[test]
    fn a_file_of_a_newer_version_is_kept_apart_from_damaged_ones() {
        // Also when it looks like one of this version: the values may mean
        // something else by then.
        for values in [r#"["another shape"]"#, r#"{"gg.draft.C:\\a":{"summary":"half done"}}"#] {
            let folder = tempdir().unwrap();
            let newer = format!(r#"{{"version":2,"imported":true,"values":{values}}}"#);
            fs::write(folder.path().join(FILE), &newer).unwrap();
            let (store, trouble) = Store::open(folder.path());
            assert_eq!(
                trouble.as_deref(),
                Some("ui-state.json is from a newer GitGud; it is kept as ui-state.json.v2")
            );
            assert_eq!(store.state(), UiState::default());
            assert_eq!(fs::read_to_string(folder.path().join("ui-state.json.v2")).unwrap(), newer);
            assert!(!folder.path().join("ui-state.json.bad").exists());
        }
    }

    /// Whatever is in the way is left alone, and GitGud works without it.
    #[test]
    fn a_file_nobody_can_read_is_not_replaced() {
        let folder = tempdir().unwrap();
        fs::create_dir(folder.path().join(FILE)).unwrap();
        let store = open(folder.path());
        store.change(|state| set(state, "a".into(), json!(1)));
        assert_eq!(store.state().values.len(), 1);
        assert!(!store.save().unwrap());
        assert!(folder.path().join(FILE).is_dir());
    }

    #[test]
    fn a_failed_write_is_tried_again() {
        let folder = tempdir().unwrap();
        let blocked = folder.path().join("not a folder");
        fs::write(&blocked, "").unwrap();
        let store = open(&blocked);
        assert!(store.change(|state| set(state, "a".into(), json!(1))));
        store.save().unwrap_err();
        assert!(!store.is_done());
        fs::remove_file(&blocked).unwrap();
        assert!(store.save().unwrap(), "nobody changed anything since, but the file is still behind");
        assert_eq!(open(&blocked).state().values, values(&[("a", json!(1))]));
    }

    #[test]
    fn debug_output_shows_no_text() {
        let mut state = UiState::default();
        set(&mut state, "gg.draft.C:\\secret-client".into(), json!({ "summary": "secret plans" }));
        assert!(!format!("{state:?}").contains("secret"), "{state:?}");
    }
}
