//! Changing a settings file that other programs change as well: another
//! GitGud, the `gud` command, and older or newer versions of both.

use std::cell::RefCell;
use std::fs::{File, TryLockError};
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde::Serialize;
use toml::{Table, Value};
use toml_edit::{DocumentMut, Item, TableLike};

use crate::{parse, put_aside, read_file, replace_file, DamagedFile, StoreError, PATIENCE};

/// A change takes milliseconds. Whoever takes this long hangs.
const LONGEST_TURN: Duration = Duration::from_secs(3);

/// One program at a time changes files in a settings folder, and the secrets
/// that go with them. Windows ends the turn of a program that crashes.
///
/// Whoever has it can take it again: what is done in several steps is one change
/// for all others then.
pub struct Turn {
    /// None for whoever had it already.
    lock: Option<File>,
    folder: PathBuf,
    /// It belongs to the thread that took it.
    _thread: PhantomData<*const ()>,
}

thread_local! {
    /// The folders this thread has the turn for.
    static MINE: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

impl Turn {
    pub(crate) fn take(folder: &Path) -> Result<Self, StoreError> {
        let folder = folder.to_path_buf();
        if MINE.with_borrow(|mine| mine.contains(&folder)) {
            return Ok(Self { lock: None, folder, _thread: PhantomData });
        }
        let lock = Self::lock(&folder)?;
        MINE.with_borrow_mut(|mine| mine.push(folder.clone()));
        Ok(Self { lock: Some(lock), folder, _thread: PhantomData })
    }

    fn lock(folder: &Path) -> Result<File, StoreError> {
        std::fs::create_dir_all(folder)?;
        let lock =
            File::options().create(true).truncate(false).write(true).open(folder.join("settings.lock"))?;
        let start = Instant::now();
        loop {
            match lock.try_lock() {
                Ok(()) => return Ok(lock),
                Err(TryLockError::WouldBlock) if start.elapsed() < LONGEST_TURN => {
                    sleep(Duration::from_millis(5));
                }
                Err(TryLockError::WouldBlock) => return Err(StoreError::Busy),
                // A drive without locks, where saving still has to work.
                Err(TryLockError::Error(_)) => return Ok(lock),
            }
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if let Some(lock) = &self.lock {
            MINE.with_borrow_mut(|mine| mine.retain(|folder| *folder != self.folder));
            let _ = lock.unlock();
        }
    }
}

/// Applies `change` to what `file` contains by now, whoever wrote it, and
/// saves. `memory` is what this program knew, and becomes what is saved. It
/// counts when there is no file, or an empty or damaged one, which is given back
/// too: the user has to know. After an error, neither the file nor `memory` has
/// changed.
pub(crate) fn change<S, T>(
    folder: &Path,
    file: &Path,
    memory: &mut S,
    change: impl FnOnce(&mut S) -> Result<T, StoreError>,
) -> Result<(T, Option<DamagedFile>), StoreError>
where
    S: Clone + Serialize + DeserializeOwned,
{
    let _turn = Turn::take(folder)?;
    let (text, disk, mut state, damaged) = match read(file)? {
        Found::File(text, disk, state) => (text, disk, state, None),
        Found::Nothing(damaged) => (String::new(), Table::new(), memory.clone(), damaged),
    };
    let before = Table::try_from(&state)?;
    let done = change(&mut state)?;
    let mut after = Table::try_from(&state)?;
    keep_unknown(&disk, &before, &mut after);
    replace_file(file, edited(&text, &disk, &after)?.as_bytes())?;
    *memory = state;
    Ok((done, damaged))
}

enum Found<S> {
    /// Its text, all that is in it, and what of that this version knows.
    File(String, Table, S),
    /// No file, or a damaged one.
    Nothing(Option<DamagedFile>),
}

/// Unlike at the start, a file that cannot be read is an error here: writing
/// would replace what is in it.
fn read<S: DeserializeOwned>(file: &Path) -> Result<Found<S>, StoreError> {
    let Some(content) = read_file(file, PATIENCE)? else { return Ok(Found::Nothing(None)) };
    if content.trim_ascii().is_empty() {
        return Ok(Found::Nothing(None)); // nobody saves that
    }
    let read = |table: Table| Ok((table.clone(), table.try_into().map_err(|e| e.to_string())?));
    match parse(&content).and_then(read) {
        Ok((disk, state)) => Ok(Found::File(String::from_utf8_lossy(&content).into(), disk, state)),
        Err(reason) => put_aside(file, &content, &reason).map(|copy| Found::Nothing(Some(copy))),
    }
}

/// `text`, which says `disk`, changed so that it says `after`. What is the same
/// stays as somebody wrote it, with comments and in the same order.
fn edited(text: &str, disk: &Table, after: &Table) -> Result<String, StoreError> {
    let new = toml::to_string_pretty(after)?;
    let edited = || {
        let (mut text, new) = (text.parse::<DocumentMut>().ok()?, new.parse::<DocumentMut>().ok()?);
        edit(text.as_table_mut(), new.as_table(), disk, after);
        let text = text.to_string();
        // It has to say the same, however odd the file was.
        (text.parse::<Table>().ok()? == *after).then_some(text)
    };
    Ok(edited().unwrap_or(new))
}

fn edit(text: &mut dyn TableLike, new: &dyn TableLike, disk: &Table, after: &Table) {
    for key in disk.keys().filter(|key| !after.contains_key(*key)) {
        text.remove(key);
    }
    for (key, value) in after {
        let (known, Some(item)) = (disk.get(key), new.get(key)) else { continue };
        if known == Some(value) {
            continue;
        }
        let here = text.get_mut(key);
        if let (Some(Value::Table(disk)), Value::Table(after)) = (known, value) {
            let tables = here.and_then(Item::as_table_like_mut).zip(item.as_table_like());
            if let Some((here, new)) = tables {
                edit(here, new, disk, after);
            }
        } else if let (Some(Item::Value(old)), Item::Value(value)) = (here, item) {
            let around = old.decor().clone(); // a comment behind it
            *old = value.clone();
            *old.decor_mut() = around;
        } else {
            text.insert(key, item.clone());
        }
    }
}

/// `disk` with what changed from `before` to `after`, and nothing else.
pub(crate) fn merged<S: Serialize + DeserializeOwned>(
    disk: &S,
    before: &S,
    after: &S,
) -> Result<S, StoreError> {
    fn merge(disk: &mut Table, before: &Table, after: &Table) {
        for key in before.keys().filter(|key| !after.contains_key(*key)) {
            disk.remove(key);
        }
        for (key, value) in after.iter().filter(|(key, value)| before.get(*key) != Some(value)) {
            match (disk.get_mut(key), before.get(key), value) {
                (Some(Value::Table(disk)), Some(Value::Table(before)), Value::Table(after)) => {
                    merge(disk, before, after);
                }
                _ => {
                    disk.insert(key.clone(), value.clone());
                }
            }
        }
    }
    let mut table = Table::try_from(disk)?;
    merge(&mut table, &Table::try_from(before)?, &Table::try_from(after)?);
    Ok(table.try_into()?)
}

/// Copies to `after` what `disk` has and this version does not know, which is
/// what `before`, the same as this version understands it, lacks.
fn keep_unknown(disk: &Table, before: &Table, after: &mut Table) {
    for (key, value) in disk {
        match (value, before.get(key), after.get_mut(key)) {
            (_, None, None) => {
                after.insert(key.clone(), value.clone());
            }
            (Value::Table(disk), Some(Value::Table(before)), Some(Value::Table(after))) => {
                keep_unknown(disk, before, after);
            }
            (Value::Array(disk), Some(Value::Array(before)), Some(Value::Array(after))) => {
                for item in after {
                    let known = before.iter().position(|other| is_same(other, item));
                    if let (Some(Value::Table(disk)), Some(Value::Table(before)), Value::Table(after)) =
                        (known.and_then(|at| disk.get(at)), known.and_then(|at| before.get(at)), item)
                    {
                        keep_unknown(disk, before, after);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Whether two entries of a list are about the same thing.
fn is_same(one: &Value, other: &Value) -> bool {
    let named = ["id", "name", "path"].iter().find_map(|key| Some(one.get(key)? == other.get(key)?));
    named.unwrap_or(one == other)
}
