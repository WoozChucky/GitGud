//! Changing a settings file that other programs change as well: another
//! GitGud, the `gud` command, and older or newer versions of both.

use std::fs::{File, TryLockError};
use std::io::ErrorKind;
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde::Serialize;
use toml::{Table, Value};

use crate::{put_aside, while_in_use, write_toml, StoreError};

/// A change takes milliseconds. Whoever takes this long hangs.
const PATIENCE: Duration = Duration::from_secs(3);

/// One program at a time changes files in a settings folder. Windows ends the
/// turn of a program that crashes.
struct Turn(File);

impl Turn {
    fn take(folder: &Path) -> Result<Self, StoreError> {
        std::fs::create_dir_all(folder)?;
        let lock =
            File::options().create(true).truncate(false).write(true).open(folder.join("settings.lock"))?;
        let start = Instant::now();
        loop {
            match lock.try_lock() {
                Ok(()) => return Ok(Self(lock)),
                Err(TryLockError::WouldBlock) if start.elapsed() < PATIENCE => {
                    sleep(Duration::from_millis(5));
                }
                Err(TryLockError::WouldBlock) => return Err(StoreError::Busy),
                // A drive without locks, where saving still has to work.
                Err(TryLockError::Error(_)) => return Ok(Self(lock)),
            }
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Applies `change` to what `file` contains by now, whoever wrote it, and
/// saves. `memory` is what this program knew, and becomes what is saved. It
/// counts when there is no file, or an empty or damaged one. After an error, neither the
/// file nor `memory` has changed.
pub(crate) fn change<S, T>(
    folder: &Path,
    file: &Path,
    memory: &mut S,
    change: impl FnOnce(&mut S) -> Result<T, StoreError>,
) -> Result<T, StoreError>
where
    S: Clone + Serialize + DeserializeOwned,
{
    let _turn = Turn::take(folder)?;
    let (disk, mut state) = match read(file)? {
        Some((disk, state)) => (disk, state),
        None => (Table::new(), memory.clone()),
    };
    let before = Table::try_from(&state)?;
    let done = change(&mut state)?;
    let mut after = Table::try_from(&state)?;
    keep_unknown(&disk, &before, &mut after);
    write_toml(file, &after)?;
    *memory = state;
    Ok(done)
}

/// Unlike at the start, a file that cannot be read is an error here: writing
/// would replace what is in it.
fn read<S: DeserializeOwned>(file: &Path) -> Result<Option<(Table, S)>, StoreError> {
    let text = match while_in_use(|| std::fs::read_to_string(file)) {
        Ok(text) if text.trim().is_empty() => return Ok(None), // nobody saves that
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    match toml::from_str::<Table>(&text).and_then(|table| Ok((table.clone(), table.try_into()?))) {
        Ok(known) => Ok(Some(known)),
        Err(e) => {
            put_aside(file, &e);
            Ok(None)
        }
    }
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
