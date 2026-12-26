//! The history as the native interface holds it: compact, and never changed
//! once it is handed out.
//!
//! Commits come in chunks of [`CHUNK`] rows. A longer history shares the chunks
//! of the shorter one it grew from, so handing out the next model while Git is
//! still reading copies pointers only. The chunks also answer which lines cross
//! a row: each knows the lines that enter it from above.
#![cfg_attr(
    not(test),
    warn(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::panic)
)]

use std::fmt;
use std::hash::{BuildHasherDefault, Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

/// Rows in a chunk.
pub const CHUNK: usize = 512;

/// Commits the web interface loads first; it doubles them near the end.
const FIRST_WINDOW: u32 = 500;

/// Name of a commit: SHA-1, or SHA-256 in repositories that use it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Oid {
    bytes: [u8; 32],
    len: u8,
}

impl Oid {
    /// Reads 40 or 64 hexadecimal digits.
    pub fn from_hex(text: &str) -> Option<Self> {
        let len = match text.len() {
            40 => 20,
            64 => 32,
            _ => return None,
        };
        let mut bytes = [0; 32];
        for (byte, pair) in bytes.iter_mut().zip(text.as_bytes().as_chunks().0) {
            let [high, low] = pair;
            let digit = |c: u8| char::from(c).to_digit(16);
            *byte = (digit(*high)? << 4 | digit(*low)?) as u8;
        }
        Some(Self { bytes, len })
    }

    fn from_bytes(from: &[u8]) -> Option<Self> {
        let mut bytes = [0; 32];
        bytes.get_mut(..from.len())?.copy_from_slice(from);
        Some(Self { bytes, len: from.len() as u8 })
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.bytes.get(..usize::from(self.len)).unwrap_or(&self.bytes)
    }

    fn start(&self) -> u32 {
        let [a, b, c, d, ..] = self.bytes;
        u32::from_be_bytes([a, b, c, d])
    }

    /// See [`GraphModel::index`].
    pub(crate) fn index_entry(&self, row: u32) -> u64 {
        u64::from(self.start()) << 32 | u64::from(row)
    }
}

impl fmt::Display for Oid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_bytes().iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Debug for Oid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// An id is already as random as a hash.
impl Hash for Oid {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let [a, b, c, d, e, f, g, h, ..] = self.bytes;
        state.write_u64(u64::from_le_bytes([a, b, c, d, e, f, g, h]));
    }
}

/// Takes the one number an [`Oid`] writes as it is.
#[derive(Default)]
pub(crate) struct OidHasher(u64);

impl Hasher for OidHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(byte);
        }
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = n;
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

pub(crate) type OidMap<T> = std::collections::HashMap<Oid, T, BuildHasherDefault<OidHasher>>;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Author {
    pub name: Arc<str>,
    pub email: Arc<str>,
}

/// In the order of the feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RefKind {
    Branch,
    Remote,
    Tag,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Ref {
    pub kind: RefKind,
    /// `main`, `origin/main`, `v1.2.0`
    pub name: Box<str>,
}

/// Branches and tags of one commit; never empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refs {
    pub(crate) list: Box<[Ref]>,
    pub(crate) current: Option<usize>,
}

impl Refs {
    /// The branch that is checked out, if it is here.
    pub fn current(&self) -> Option<&Ref> {
        self.list.get(self.current?)
    }

    /// Local branches, remote ones and tags, each by name.
    pub fn all(&self) -> &[Ref] {
        &self.list
    }

    /// As they are shown: the checked-out branch, then other local branches,
    /// remote ones and tags, each by name.
    pub fn shown(&self) -> impl Iterator<Item = &Ref> {
        let rest = self.list.iter().enumerate().filter(|&(at, _)| Some(at) != self.current);
        self.current().into_iter().chain(rest.map(|(_, r)| r))
    }

    /// What something dropped on the row, but on none of its labels, is meant
    /// for: its first local branch by name, which need not be the first shown.
    pub fn drop_target(&self) -> Option<&Ref> {
        self.list.first().filter(|r| r.kind == RefKind::Branch)
    }
}

/// A line from a commit down to one of its parents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub child: u32,
    /// [`Line::NOT_LOADED`] while the parent has no row: the line runs off the
    /// bottom.
    pub parent: u32,
    /// The lane the line runs down between the two rows.
    pub lane: u32,
    /// The lane whose colour the line has. Mostly its own; a merge of an older
    /// commit runs past newer ones in a lane without commits, where its own
    /// colour would look like a branch, so it takes that of its parent.
    pub hue: u32,
}

impl Line {
    pub const NOT_LOADED: u32 = u32::MAX;
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Row {
    pub time: i64,
    pub lane: u32,
    pub author: u32,
    /// Where its subject ends in the text of the chunk. It starts where the one
    /// before ends; the same goes for its lines.
    pub text_end: u32,
    pub line_end: u32,
}

/// What never changes about the rows of a chunk.
#[derive(Debug, Clone, Default)]
pub(crate) struct Rows {
    pub rows: Vec<Row>,
    /// Ids one after the other, each as long as the repository's ids are.
    pub oids: Vec<u8>,
    pub text: String,
    /// Sparse, by position in the chunk.
    pub refs: Vec<(u32, Refs)>,
    /// Lines that start above the chunk and do not end there, by number.
    pub entering: Vec<u32>,
}

#[derive(Debug, Clone)]
pub(crate) struct Chunk {
    pub rows: Arc<Rows>,
    /// Lines that start here, by child. Lines have consecutive numbers, and
    /// `first_line` is that of the first one.
    pub lines: Arc<[Line]>,
    pub first_line: u32,
}

/// One row.
#[derive(Debug, Clone, Copy)]
pub struct Commit<'a> {
    pub oid: Oid,
    pub lane: u32,
    /// Unix seconds, when it was written.
    pub time: i64,
    /// Number of the author, the same for all commits of the same one.
    pub author_id: u32,
    pub author: &'a Author,
    /// One line, whatever characters the message has.
    pub subject: &'a str,
}

/// A history, newest commit first. Rows count commits from 0.
#[derive(Debug, Clone, Default)]
pub struct GraphModel {
    /// None when HEAD is detached.
    pub head_branch: Option<Arc<str>>,
    /// None when there is no commit yet.
    pub head_oid: Option<Oid>,
    /// None while HEAD is further back than the loaded commits.
    pub head_row: Option<u32>,
    /// All of the history is here, nothing is left to load.
    pub complete: bool,
    /// Differs between any two models.
    pub revision: u64,
    pub(crate) len: u32,
    pub(crate) chunks: Vec<Chunk>,
    pub(crate) authors: Arc<Vec<Author>>,
    /// Rows by id: sorted pieces of `first 32 bits of the id << 32 | row`.
    pub(crate) index: Vec<Arc<[u64]>>,
    /// Parents without a row, by number of the line that leads to them.
    pub(crate) unloaded: Arc<[(u32, Oid)]>,
    /// Lanes used by the first 500, 1000, 2000, … commits, then by all.
    pub(crate) lanes: Vec<u32>,
}

impl GraphModel {
    pub fn len(&self) -> u32 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn at(&self, row: u32) -> Option<(&Chunk, usize)> {
        let row = row as usize;
        Some((self.chunks.get(row / CHUNK)?, row % CHUNK))
    }

    pub fn commit(&self, row: u32) -> Option<Commit<'_>> {
        let (chunk, at) = self.at(row)?;
        let &Row { time, lane, author, text_end, .. } = chunk.rows.rows.get(at)?;
        let before = at.checked_sub(1).and_then(|at| chunk.rows.rows.get(at));
        let text_start = before.map_or(0, |row| row.text_end);
        Some(Commit {
            oid: self.oid(row)?,
            lane,
            time,
            author_id: author,
            author: self.authors.get(author as usize)?,
            subject: chunk.rows.text.get(text_start as usize..text_end as usize)?,
        })
    }

    pub fn oid(&self, row: u32) -> Option<Oid> {
        let (chunk, at) = self.at(row)?;
        let len = chunk.rows.oids.len().checked_div(chunk.rows.rows.len())?;
        Oid::from_bytes(chunk.rows.oids.get(at * len..(at + 1) * len)?)
    }

    pub fn lane(&self, row: u32) -> Option<u32> {
        let (chunk, at) = self.at(row)?;
        chunk.rows.rows.get(at).map(|row| row.lane)
    }

    pub fn refs(&self, row: u32) -> Option<&Refs> {
        let (chunk, at) = self.at(row)?;
        let found = chunk.rows.refs.binary_search_by_key(&(at as u32), |(at, _)| *at).ok()?;
        chunk.rows.refs.get(found).map(|(_, refs)| refs)
    }

    /// The row of a commit; None when it is not loaded.
    pub fn row_of(&self, oid: &Oid) -> Option<u32> {
        let start = oid.index_entry(0);
        self.index.iter().find_map(|piece| {
            let from = piece.partition_point(|&entry| entry < start);
            let same = piece.get(from..)?.iter().take_while(|&&entry| entry >> 32 == start >> 32);
            same.map(|&entry| entry as u32).find(|&row| self.oid(row).as_ref() == Some(oid))
        })
    }

    /// The parents of a commit in their order, loaded or not.
    pub fn parents(&self, row: u32) -> Vec<Oid> {
        let Some((chunk, at)) = self.at(row) else { return Vec::new() };
        let Some(end) = chunk.rows.rows.get(at).map(|row| row.line_end) else { return Vec::new() };
        let before = at.checked_sub(1).and_then(|at| chunk.rows.rows.get(at));
        let lines = before.map_or(0, |row| row.line_end)..end;
        let parent = |at: u32| {
            let line = chunk.lines.get(at as usize)?;
            if line.parent != Line::NOT_LOADED {
                return self.oid(line.parent);
            }
            let number = chunk.first_line + at;
            let found = self.unloaded.binary_search_by_key(&number, |(line, _)| *line).ok()?;
            self.unloaded.get(found).map(|(_, oid)| *oid)
        };
        lines.filter_map(parent).collect()
    }

    /// Lanes to make room for when this many rows were ever needed, see
    /// [`rows_reached`](crate::geometry::rows_reached).
    ///
    /// Not those of the whole history: one busy month years ago would squeeze
    /// the lanes of today. The web interface only counts the 500, 1000, 2000, …
    /// commits it has loaded by then, so this does the same.
    pub fn lanes_for(&self, reached: u32) -> u32 {
        let mut window = FIRST_WINDOW;
        let mut lanes = self.lanes.iter();
        let mut found = lanes.next();
        while window <= reached {
            window = window.saturating_mul(2);
            found = lanes.next().or(found);
            if window == u32::MAX {
                break;
            }
        }
        found.copied().unwrap_or(1)
    }

    fn line(&self, number: u32) -> Option<Line> {
        let after = self.chunks.partition_point(|chunk| chunk.first_line <= number);
        let chunk = self.chunks.get(after.checked_sub(1)?)?;
        chunk.lines.get((number - chunk.first_line) as usize).copied()
    }

    /// The lines that touch any of these rows, each once, in the order of their
    /// children.
    pub fn lines(&self, rows: Range<u32>) -> impl Iterator<Item = Line> + '_ {
        let first = rows.start as usize / CHUNK;
        let chunks = self.chunks.get(first..).unwrap_or_default();
        let entering = chunks.first().map_or(&[][..], |chunk| &chunk.rows.entering);
        entering
            .iter()
            .filter_map(|&number| self.line(number))
            .chain(chunks.iter().flat_map(|chunk| chunk.lines.iter().copied()))
            .take_while(move |line| line.child < rows.end)
            .filter(move |line| line.parent >= rows.start && line.parent > line.child)
    }
}

/// Lanes in use after so many commits, for [`GraphModel::lanes_for`].
pub(crate) fn window_ends_at(len: u32) -> bool {
    len.is_multiple_of(FIRST_WINDOW) && (len / FIRST_WINDOW).is_power_of_two()
}
