//! The changed files of a repository, as its lists show them.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::iter;

use gud_git::{StatusEntry, StatusReport};
use icu_normalizer::DecomposingNormalizerBorrowed;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Unstaged,
    Staged,
}

impl Side {
    pub fn other(self) -> Side {
        match self {
            Side::Unstaged => Side::Staged,
            Side::Staged => Side::Unstaged,
        }
    }
}

/// A changed file that is shown, and whether it is the staged part of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFile {
    pub path: String,
    pub side: Side,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Untracked,
    Modified,
    Renamed,
    Conflicted,
}

/// One changed file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change<'a> {
    pub path: &'a str,
    pub kind: Kind,
    /// What happened in the index and in the folder, a letter each. Porcelain
    /// v2 has a dot for nothing.
    pub xy: &'a str,
    /// The name before it was renamed. For a copy, which git only looks for
    /// with `status.renames=copies`, the file it was made from.
    pub old_path: Option<&'a str>,
}

impl<'a> Change<'a> {
    /// None for an ignored file, which is no change.
    pub fn of(entry: &'a StatusEntry) -> Option<Self> {
        let (path, kind, xy, old_path) = match entry {
            StatusEntry::Ignored { .. } => return None,
            StatusEntry::Untracked { path } => (path, Kind::Untracked, "??", None),
            StatusEntry::Modified { path, xy, .. } => (path, Kind::Modified, xy.as_str(), None),
            StatusEntry::Renamed { path, xy, orig_path, .. } => {
                (path, Kind::Renamed, xy.as_str(), Some(orig_path.as_str()))
            }
            StatusEntry::Conflicted { path, xy, .. } => (path, Kind::Conflicted, xy.as_str(), None),
        };
        Some(Change { path, kind, xy, old_path })
    }

    /// Its names on this side. A renamed file has two, and with only the new
    /// one the old one stays deleted there. The file that a copy was made from
    /// has nothing to do with it.
    fn names(self, side: Side) -> impl Iterator<Item = String> + use<'a> {
        let old_path = self.old_path.filter(|_| self.flag(side) == 'R');
        iter::once(self.path).chain(old_path).map(str::to_owned)
    }

    fn flag(&self, side: Side) -> char {
        let at = usize::from(side == Side::Unstaged);
        self.xy.chars().nth(at).unwrap_or('.')
    }

    /// Whether the list of this side has the file. One in conflict is in a list of
    /// its own.
    pub fn is_on(&self, side: Side) -> bool {
        match self.kind {
            Kind::Untracked => side == Side::Unstaged,
            Kind::Conflicted => false,
            Kind::Modified | Kind::Renamed => !matches!(self.flag(side), '.' | ' ' | '?'),
        }
    }

    /// The letter in front of the file in the list of this side.
    pub fn letter(&self, side: Side) -> char {
        match self.kind {
            Kind::Untracked => '+',
            Kind::Conflicted => '!',
            Kind::Modified | Kind::Renamed => self.flag(side),
        }
    }
}

/// Which entries of a status each list shows. Positions rather than copies:
/// there can be 50,000.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Split {
    pub unstaged: Vec<usize>,
    pub staged: Vec<usize>,
    /// Changed files, each counted once.
    pub total: usize,
    /// In neither of the other two.
    pub conflicted: Vec<usize>,
}

impl Split {
    /// Without what is staged of files that were in conflict: those are in a list
    /// of their own too, by these names.
    pub fn without(mut self, status: &StatusReport, solved: &HashSet<&str>) -> Self {
        let path = |at: &usize| status.entries.get(*at).and_then(Change::of).map(|change| change.path);
        self.staged.retain(|at| !path(at).is_some_and(|path| solved.contains(path)));
        self
    }
}

pub fn split(status: &StatusReport) -> Split {
    let mut split = Split::default();
    for (at, entry) in status.entries.iter().enumerate() {
        let Some(change) = Change::of(entry) else { continue };
        split.total += 1;
        if change.kind == Kind::Conflicted {
            split.conflicted.push(at);
        }
        if change.is_on(Side::Unstaged) {
            split.unstaged.push(at);
        }
        if change.is_on(Side::Staged) {
            split.staged.push(at);
        }
    }
    split
}

/// Where a file is after the status changed: on the same side if possible,
/// else on the other one, else nowhere, such as when it is in conflict now.
pub fn locate(status: &StatusReport, file: &OpenFile) -> Option<OpenFile> {
    let change = status.entries.iter().filter_map(Change::of).find(|change| change.path == file.path)?;
    let side = [file.side, file.side.other()].into_iter().find(|&side| change.is_on(side))?;
    Some(OpenFile { path: file.path.clone(), side })
}

fn some(paths: Vec<String>) -> Option<Vec<String>> {
    (!paths.is_empty()).then_some(paths)
}

/// What to give to `Core::stage`. Conflicts are left out, because staging one
/// says that it is solved. None when nothing is left: an empty list would
/// stage everything.
pub fn to_stage<'a>(changes: impl IntoIterator<Item = Change<'a>>) -> Option<Vec<String>> {
    some(
        changes
            .into_iter()
            .filter(|change| change.is_on(Side::Unstaged))
            .flat_map(|change| change.names(Side::Unstaged))
            .collect(),
    )
}

/// What to give to `Core::unstage`, by the same rules.
pub fn to_unstage<'a>(changes: impl IntoIterator<Item = Change<'a>>) -> Option<Vec<String>> {
    some(
        changes
            .into_iter()
            .filter(|change| change.is_on(Side::Staged))
            .flat_map(|change| change.names(Side::Staged))
            .collect(),
    )
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Discard {
    /// Get back what the index has.
    pub tracked: Vec<String>,
    /// Are deleted for good.
    pub untracked: Vec<String>,
    /// The old names of files renamed in the folder, which come back too. They
    /// do not count as files of their own.
    pub old_names: Vec<String>,
}

impl Discard {
    /// What `Core::discard_files` takes: tracked and untracked files.
    pub fn into_paths(self) -> (Vec<String>, Vec<String>) {
        (self.tracked.into_iter().chain(self.old_names).collect(), self.untracked)
    }
}

/// What to give to `Core::discard`, by the same rules.
pub fn to_discard<'a>(changes: impl IntoIterator<Item = Change<'a>>) -> Option<Discard> {
    let mut discard = Discard::default();
    for change in changes {
        match change.kind {
            Kind::Conflicted => {}
            Kind::Untracked => discard.untracked.push(change.path.to_owned()),
            Kind::Modified | Kind::Renamed if change.is_on(Side::Unstaged) => {
                let mut names = change.names(Side::Unstaged);
                discard.tracked.extend(names.next());
                discard.old_names.extend(names);
            }
            Kind::Modified | Kind::Renamed => {}
        }
    }
    (discard != Discard::default()).then_some(discard)
}

/// `src/ui/a.ts` as `src/ui/` and `a.ts`. Git ends the name of an untracked
/// folder that is a repository itself with a slash.
pub fn folder_and_name(path: &str) -> (&str, &str) {
    let whole = path.strip_suffix('/').unwrap_or(path);
    path.split_at(whole.rfind('/').map_or(0, |slash| slash + 1))
}

/// A line of a list of files shown as folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeRow {
    Folder {
        path: String,
        name: String,
        depth: usize,
        /// How many files are in it and below.
        files: usize,
        open: bool,
    },
    /// The position of the file in the list that was given.
    File { index: usize, depth: usize },
}

#[derive(Default)]
struct Folder<'a> {
    /// Up to and without its last slash.
    path: &'a str,
    folders: Vec<(&'a str, usize)>,
    files: Vec<(&'a str, usize)>,
    count: usize,
}

/// The lines to show for these files, folders first. What is in a closed
/// folder is left out.
pub fn tree_rows<'a>(paths: impl IntoIterator<Item = &'a str>, closed: &HashSet<String>) -> Vec<TreeRow> {
    let mut folders = vec![Folder::default()];
    let mut known: HashMap<&str, usize> = HashMap::new();
    let mut total = 0;
    for (index, path) in paths.into_iter().enumerate() {
        total += 1;
        let mut at = 0;
        let mut start = 0;
        for (slash, _) in path.match_indices('/') {
            let (Some(whole), Some(name)) = (path.get(..slash), path.get(start..slash)) else { continue };
            let next = *known.entry(whole).or_insert(folders.len());
            if next == folders.len() {
                folders.push(Folder { path: whole, ..Folder::default() });
                if let Some(parent) = folders.get_mut(at) {
                    parent.folders.push((name, next));
                }
            }
            if let Some(folder) = folders.get_mut(next) {
                folder.count += 1;
            }
            (at, start) = (next, slash + 1);
        }
        if let (Some(folder), Some(name)) = (folders.get_mut(at), path.get(start..)) {
            folder.files.push((name, index));
        }
    }

    // Without calling itself: a path can have thousands of folders.
    enum Todo<'a> {
        Folder(&'a str, usize, usize),
        File(usize, usize),
    }
    let mut rows = Vec::with_capacity(total + folders.len());
    let mut todo = vec![Todo::Folder("", 0, 0)];
    while let Some(next) = todo.pop() {
        let (name, at, depth) = match next {
            Todo::File(index, depth) => {
                rows.push(TreeRow::File { index, depth });
                continue;
            }
            Todo::Folder(name, at, depth) => (name, at, depth),
        };
        let Some(folder) = folders.get_mut(at) else { continue };
        let mut inside = depth;
        if at != 0 {
            let open = !closed.contains(folder.path);
            let (path, files) = (folder.path.to_owned(), folder.count);
            rows.push(TreeRow::Folder { path, name: name.to_owned(), depth, files, open });
            if !open {
                continue;
            }
            inside += 1;
        }
        // The last one that goes on the pile comes off it first.
        folder.files.sort_by_cached_key(|(name, _)| NameKey::new(name));
        folder.folders.sort_by_cached_key(|(name, _)| NameKey::new(name));
        todo.extend(folder.files.iter().rev().map(|&(_, index)| Todo::File(index, inside)));
        todo.extend(folder.folders.iter().rev().map(|&(name, at)| Todo::Folder(name, at, inside)));
    }
    rows
}

/// The order of names in lists, as `localeCompare` in the web interface has
/// it: letters without their case and accents first, and only between names
/// that are the same otherwise `e` before `é` and `a` before `A`. Signs come
/// before digits and those before letters.
///
/// This is not all of the Unicode collation algorithm, whose tables alone are
/// larger than this program needs to be. Signs outside ASCII, scripts besides
/// the Latin one and letters that no European language uses today come in the
/// order of their code points.
pub fn compare_names(a: &str, b: &str) -> Ordering {
    NameKey::new(a).cmp(&NameKey::new(b))
}

/// A name in a form that sorts by comparing its bytes, for lists of many: the
/// letters, then the accents, then which are capitals. Zeros in between make a
/// name that ends go before one that goes on.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct NameKey(Vec<u8>);

/// Every printable sign of ASCII besides letters and digits.
const SIGNS: &str = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
/// The accents of the languages written with Latin letters, from the acute to
/// the macron. Others follow in the order of their code points.
const ACCENTS: &str =
    "\u{301}\u{300}\u{306}\u{302}\u{30c}\u{30a}\u{308}\u{30b}\u{303}\u{307}\u{338}\u{327}\u{328}\u{304}";
/// The bytes after those of [`SIGNS`]. The two for the rest of Unicode are
/// followed by the code point.
const OTHER_SIGNS: u8 = 60;
const DIGITS: u8 = 70;
/// Two for each letter, so that another one fits in after it.
const LETTERS: u8 = 80;
const OTHER_LETTERS: u8 = 140;
/// In the place of an accent, after all of them: a sign that stands for the
/// letters it is sorted as.
const STANDS_FOR: char = char::MAX;

/// The place of an ASCII character among the others, whether it is a capital or
/// not.
fn rank(letter: u8) -> u8 {
    match letter {
        b'a'..=b'z' => LETTERS + 2 * (letter - b'a'),
        b'A'..=b'Z' => LETTERS + 2 * (letter - b'A'),
        b'0'..=b'9' => DIGITS + (letter - b'0'),
        _ => SIGNS.bytes().position(|sign| sign == letter).map_or(0, |at| at as u8 + 1),
    }
}

/// Notes an accent of the letter `at`, counted from 1. Where it is matters as
/// well: a later one goes first.
fn add_accent(accents: &mut Vec<u8>, at: usize, accent: char) {
    let rank = ACCENTS.find(accent).map_or(u32::from(accent), |at| at as u32);
    accents.extend((u32::MAX - at as u32).to_be_bytes());
    accents.extend(rank.to_be_bytes());
}

impl NameKey {
    pub fn new(name: &str) -> Self {
        let mut key = Vec::with_capacity(2 * name.len() + 8);
        if name.is_ascii() {
            key.extend(name.bytes().map(rank));
            key.extend([0; 5]);
            key.extend(name.bytes().map(|letter| u8::from(letter.is_ascii_uppercase())));
            return NameKey(key);
        }
        let (mut accents, mut capitals) = (Vec::new(), Vec::new());
        for letter in DecomposingNormalizerBorrowed::new_nfd().normalize_iter(name.chars()) {
            let small = letter.to_lowercase().next().unwrap_or(letter);
            let mut as_it_is = [0; 4];
            let (written_as, accent) = match small {
                '\u{300}'..='\u{36f}' => ("", Some(letter)),
                'æ' => ("ae", Some(STANDS_FOR)),
                'œ' => ("oe", Some(STANDS_FOR)),
                'ß' => ("ss", Some(STANDS_FOR)),
                'ð' => ("d", Some(STANDS_FOR)),
                'ŀ' => ("l", Some(STANDS_FOR)),
                'ĳ' => ("ij", None),
                'ħ' => ("h", Some('\u{338}')),
                'ø' => ("o", Some('\u{338}')),
                'đ' => ("d", Some('\u{338}')),
                'ł' => ("l", Some('\u{335}')),
                _ => (&*small.encode_utf8(&mut as_it_is), None),
            };
            // Letters of their own, right after the one they look like.
            let after = match small {
                'ı' => Some(b'i'),
                'ŋ' => Some(b'n'),
                'ŧ' => Some(b't'),
                _ => None,
            };
            let mut accent = accent;
            for part in written_as.chars() {
                if let Some(before) = after {
                    key.push(rank(before) + 1);
                } else if part.is_ascii() {
                    key.push(rank(part as u8));
                } else {
                    key.push(if part.is_alphanumeric() { OTHER_LETTERS } else { OTHER_SIGNS });
                    key.extend(u32::from(part).to_be_bytes());
                }
                capitals.push(u8::from(small != letter));
                if let Some(accent) = accent.take() {
                    add_accent(&mut accents, capitals.len(), accent);
                }
            }
            if let Some(accent) = accent {
                add_accent(&mut accents, capitals.len(), accent);
            }
        }
        key.push(0);
        key.append(&mut accents);
        key.extend([0; 4]);
        key.append(&mut capitals);
        // So that two different names are never the same.
        key.extend(name.bytes());
        NameKey(key)
    }
}
