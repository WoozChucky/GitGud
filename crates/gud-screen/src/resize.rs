//! Changing the size without losing lines.
//!
//! When its size changes, Windows' console draws its whole screen again. What
//! it sent before that was meant for the old size, however long ago the new
//! one was asked for. So the grid gets the new size at the moment when the
//! console begins to draw, see [`Sizing`]. By then the console may have moved
//! more lines into the history than it says, so what it draws is compared with
//! what is here, see [`first_row`].
//!
//! The other screen, which vim and others fill, has no history that could get
//! lost. It changes at once, and what is drawn after that puts it right.
//!
//! The console keeps the first line at the top. A terminal as Unix has it,
//! which is what `Term` is, instead fills new rows with lines from the
//! history. The console then draws over them, and they are gone.
//!
//! So after `Term` has changed its size, the row that was the first on the
//! screen is put there again, and what came back goes back into the history.
//! That row can be the rest of a line that did not fit. The console knows
//! nothing of the part above it and treats it as a line of its own, so that is
//! what it is here while the size changes.

use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::Handler;

use crate::copy::{is_blank, is_wrapped, width};
use crate::emulator::{Answers, Emulator, Own};
use crate::Size;

/// The console draws within a few milliseconds, and within a tenth of a second
/// when the computer has far too much to do. After this long the grid gets its
/// new size all the same.
pub(crate) const LIMIT: Duration = Duration::from_millis(500);

/// Sizes on their way to the console. It does not say which size it draws
/// for, and draws once for several that come at the same time, so it is told
/// one after the other.
#[derive(Default)]
pub(crate) struct Sizing {
    /// The console was told this one, and has until then to draw.
    told: Option<(Size, Instant)>,
    /// The last one that was asked for since.
    next: Option<Size>,
    beginning: Beginning,
}

impl Sizing {
    /// What the grid will end up with, if that is another size.
    pub(crate) fn last(&self) -> Option<Size> {
        self.next.or(self.told.map(|(size, _)| size))
    }
}

impl Emulator {
    /// Asks for another size. Returns the one to tell the console now.
    pub(crate) fn ask(&mut self, size: Size, now: Instant) -> Option<Size> {
        let same = self.size() == size;
        let other_screen = self.mode(TermMode::ALT_SCREEN);
        let sizing = &mut self.own.sizing;
        if sizing.told.is_some() {
            sizing.next = Some(size);
            return None;
        }
        sizing.next = None;
        if same {
            return None;
        }
        if other_screen {
            // It has no history to protect, and whoever draws on it sends the
            // whole picture again.
            self.resize(size);
            return Some(size);
        }
        sizing.told = Some((size, now + LIMIT));
        Some(size)
    }

    /// Until when the console has to draw for the size it was told.
    pub(crate) fn awaited(&self) -> Option<Instant> {
        let sizing = &self.own.sizing;
        // Behind a command there is certainly more.
        let more = if sizing.beginning.command.is_some() { LIMIT } else { Duration::ZERO };
        sizing.told.map(|(_, until)| until + more)
    }

    /// Goes on when the console has drawn, or did not in time. Returns the
    /// size to tell it now.
    pub(crate) fn go_on(&mut self, now: Instant) -> Option<Size> {
        if let Some((size, _)) = self.own.sizing.told {
            if self.awaited().is_some_and(|until| now < until) {
                return None;
            }
            self.stop_waiting();
            self.resize(size);
        }
        let next = self.own.sizing.next.take()?;
        self.ask(next, now)
    }

    /// Takes the last size that was asked for, because there is no console
    /// any more.
    pub(crate) fn settle(&mut self) {
        if let Some(size) = self.own.sizing.last() {
            self.stop_waiting();
            self.own.sizing.next = None;
            self.resize(size);
        }
    }
}

/// Finds the beginning of what the console draws for a new size. Nothing else
/// announces it. Recorded from Windows 11, these are its parts:
///
/// 1. `ESC[?25l`, unless the cursor is hidden already
/// 2. `ESC[8;rows;columns t`, but only sometimes, and sometimes before that.
///    All that comes after it is for that size.
/// 3. if lines went into the history just before, a line feed in the last row;
///    to get there `ESC[rows;1H`, or another line feed when it is the next one
/// 4. the style of the first character, unless it is the one in use
/// 5. `ESC[H`, unless the cursor is there already
/// 6. the first lines, and behind each that is shorter than the row `ESC[K`
///
/// With a command that is not finished cmd.exe can come first: it draws what is
/// typed again, already in rows of the new size, between 1 and 2. That is left
/// out, because the console then draws it as well, see [`Again`].
#[derive(Default)]
struct Beginning {
    /// What could be it so far.
    held: Vec<u8>,
    /// Where in there the last escape sequence starts, while it is not whole.
    sequence: Option<usize>,
    /// Whether the cursor is hidden, and whether it is in the first cell.
    hidden: bool,
    first_cell: bool,
    /// The console has said that it draws for the new size.
    announced: bool,
    last_row: bool,
    feeds: usize,
    style: Vec<u8>,
    /// What is held may be a command that is drawn again, and ends there.
    command: Option<usize>,
    /// The one that was, before all this.
    again: Option<Again>,
    lines: Option<Lines>,
}

/// A command that was drawn again and left out. A program can have printed the
/// same, so it is kept until the console draws, and shown if it does not.
struct Again {
    held: Vec<u8>,
    /// Its first and last row, of the new size.
    rows: (i32, i32),
}

/// The first lines, as far as they have come.
struct Lines {
    /// Where they and the last of them start in what is held.
    start: usize,
    last: usize,
    count: u16,
    /// Whether they are what the console draws. If not, they start in the
    /// first cell, but so does what a program prints after `cls`.
    certain: bool,
}

enum Found {
    /// Output like any other.
    Nothing(Vec<u8>),
    /// Perhaps a command that is drawn again, and the styles in it. What
    /// follows is still held.
    Command(Vec<u8>, Vec<u8>),
    /// Output like any other, but for the new size.
    Announced(Vec<u8>),
    /// The console draws.
    Drawing(Drawing),
}

struct Drawing {
    /// Whether the line feeds start in the last row. If not, the first ones
    /// lead there.
    last_row: bool,
    feeds: usize,
    /// Where a command was drawn again before.
    again: Option<(i32, i32)>,
    /// All with the first lines.
    begin: Vec<u8>,
}

impl Beginning {
    /// The longest sequence in it and the most line feeds, then how many of
    /// the first lines are enough, and how many bytes.
    const SEQUENCE: usize = 32;
    const FEEDS: usize = 8;
    const LINES: u16 = 8;
    const LENGTH: usize = 16 * 1024;

    /// Whether it can start with `byte`.
    fn starts_with(&self, byte: u8) -> bool {
        byte == 0x1b || self.hidden && (self.first_cell || matches!(byte, b'\r' | b'\n'))
    }

    /// Takes the next byte. `None` when it takes more to know.
    fn take(&mut self, byte: u8, size: Size) -> Option<Found> {
        let found = match self.sequence {
            _ if self.lines.as_ref().is_some_and(|lines| lines.certain) => {
                self.held.push(byte);
                self.line(byte, size)
            }
            None if byte == 0x1b => {
                self.sequence = Some(self.held.len());
                self.held.push(byte);
                None
            }
            None => {
                self.held.push(byte);
                self.character(byte, size)
            }
            Some(start) => self.in_sequence(start, byte, size),
        };
        if found.is_none() && self.held.len() >= Self::LENGTH {
            return self.stop();
        }
        found
    }

    fn character(&mut self, byte: u8, size: Size) -> Option<Found> {
        match byte {
            _ if self.lines.is_some() => self.line(byte, size),
            b'\r' if self.command.is_some() => None,
            b'\n' if self.command.is_some() => {
                self.feeds += 1;
                None
            }
            _ if self.command.is_some() => self.command_so_far(),
            b'\r' if self.hidden => None,
            b'\n' if self.hidden && self.feeds < Self::FEEDS => {
                self.feeds += 1;
                None
            }
            _ if self.last_row && self.feeds == 0 && self.starts_hidden() => self.command_so_far(),
            _ if self.in_first_cell() => {
                self.lines_from(self.held.len() - 1, self.announced);
                None
            }
            _ => self.nothing(),
        }
    }

    fn in_sequence(&mut self, start: usize, byte: u8, size: Size) -> Option<Found> {
        let link = self.held.get(start + 1..).is_some_and(|begin| begin.starts_with(b"]8;"));
        if byte == 0x1b && !link {
            // Another one, in the middle of the last.
            let nothing = self.nothing();
            self.sequence = Some(0);
            self.held.push(byte);
            return nothing;
        }
        self.held.push(byte);
        let sequence = self.held.get(start + 1..).unwrap_or_default();
        let (whole, possible) = if link {
            (byte == 0x07 || sequence.ends_with(b"\x1b\\"), true)
        } else {
            let whole = sequence.len() > 1 && !matches!(byte, b'0'..=b'9' | b';' | b':' | b'?');
            let short = sequence.len() < Self::SEQUENCE;
            (whole, short && (sequence.starts_with(b"[") || b"]8;".starts_with(sequence)))
        };
        if link && whole || whole && sequence.starts_with(b"[") {
            self.sequence = None;
            return self.after_sequence(start, size);
        }
        if possible {
            None
        } else {
            self.nothing()
        }
    }

    /// `start` is where the sequence that is now whole starts.
    fn after_sequence(&mut self, start: usize, size: Size) -> Option<Found> {
        let sequence = self.held.get(start + 1..).unwrap_or_default();
        let Size { columns, rows } = size;
        let hides = sequence == b"[?25l";
        let home = sequence == b"[H" && (self.hidden || self.announced);
        let announces = sequence == format!("[8;{rows};{columns}t").as_bytes();
        if hides || (self.command.is_some() || self.lines.is_some()) && (home || announces) {
            // It starts here, and what was before is something else.
            let before = match self.command {
                Some(end) if !hides => Some(self.end_command(end)),
                _ => self.again_from(start),
            };
            self.hidden |= hides;
            self.announced |= announces;
            if home {
                self.lines_from(self.held.len(), true);
            }
            return before;
        }
        if self.lines.is_some() {
            return if sequence == b"[?25h" { self.nothing() } else { None };
        }
        if self.command.is_some() {
            return match sequence.last() {
                Some(b'm') => {
                    self.style.extend(self.held.iter().skip(start));
                    None
                }
                // All that cmd.exe draws with, and it leaves no trace when
                // the console draws over it. Modes and questions would.
                Some(b'H' | b'K' | b'X' | b'C') => self.command_so_far(),
                _ => self.nothing(),
            };
        }
        if announces {
            self.announced = true;
            return None;
        }
        if home {
            self.lines_from(self.held.len(), true);
            return None;
        }
        if !self.hidden && !self.announced {
            return self.nothing();
        }
        match sequence.last() {
            Some(b'm') => self.style.extend(self.held.iter().skip(start)),
            _ if sequence.starts_with(b"]8;") => self.style.extend(self.held.iter().skip(start)),
            Some(b't') if sequence.starts_with(b"[8;") => {}
            Some(b'H') if !self.moved() && sequence == format!("[{rows};1H").as_bytes() => {
                self.last_row = true;
            }
            Some(b'H') if !self.moved() && self.starts_hidden() => return self.command_so_far(),
            // An empty line, or blanks before the first text.
            Some(b'K' | b'X' | b'C') if self.in_first_cell() => self.lines_from(start, self.announced),
            _ => return self.nothing(),
        }
        None
    }

    /// The cursor was there until now, so a shell may wait for a command.
    fn starts_hidden(&self) -> bool {
        !self.announced && self.held.starts_with(b"\x1b[?25l")
    }

    /// All that is held belongs to the command.
    fn command_so_far(&mut self) -> Option<Found> {
        (self.command, self.last_row, self.feeds) = (Some(self.held.len()), false, 0);
        None
    }

    /// Goes on with the line feeds behind it.
    fn end_command(&mut self, end: usize) -> Found {
        let held = self.held.split_off(end);
        let before = std::mem::take(self);
        (self.held, self.hidden, self.feeds) = (held, true, before.feeds);
        self.style.clone_from(&before.style);
        Found::Command(before.held, before.style)
    }

    fn moved(&self) -> bool {
        self.last_row || self.feeds > 0
    }

    fn in_first_cell(&self) -> bool {
        self.first_cell && !self.moved() && (self.hidden || self.announced)
    }

    fn lines_from(&mut self, start: usize, certain: bool) {
        self.lines = Some(Lines { start, last: start, count: 0, certain });
    }

    /// After a byte of the first lines that is not in a sequence, or after any
    /// when it is certain that these are the first lines.
    fn line(&mut self, byte: u8, size: Size) -> Option<Found> {
        let lines = self.lines.as_mut()?;
        let enough = Self::LINES.min(size.rows - 1).max(1);
        if byte == b'\n' {
            let line = self.held.get(lines.last..).unwrap_or_default();
            // What programs print ends with the text.
            let to_the_end = line.ends_with(b"\x1b[K\r\n") || line.len() > usize::from(size.columns);
            if !lines.certain && !to_the_end {
                return self.nothing();
            }
            lines.last = self.held.len();
            lines.count += 1;
        }
        let long = self.held.len() - lines.start > usize::from(enough) * usize::from(size.columns);
        let whole =
            lines.count >= enough || if lines.certain { self.held.ends_with(b"\x1b[?25h") } else { long };
        if whole {
            Some(self.drawing())
        } else {
            None
        }
    }

    /// Goes on with what is held from `start`, and gives back the rest.
    fn again_from(&mut self, start: usize) -> Option<Found> {
        let first_cell = self.first_cell && !self.moved() && self.lines.is_none();
        let held = self.held.split_off(start);
        let before = std::mem::take(self);
        *self = Beginning {
            held,
            hidden: before.hidden,
            first_cell,
            announced: before.announced,
            again: before.again,
            ..Beginning::default()
        };
        (!before.held.is_empty()).then_some(Found::Nothing(before.held))
    }

    /// Starts afresh, and gives back what was held.
    fn nothing(&mut self) -> Option<Found> {
        let Beginning { held, announced, again, .. } = std::mem::take(self);
        if announced || again.is_some() {
            let mut all = again.map_or_else(Vec::new, |again| again.held);
            all.extend(held);
            return Some(Found::Announced(all));
        }
        (!held.is_empty()).then_some(Found::Nothing(held))
    }

    fn drawing(&mut self) -> Found {
        let Beginning { last_row, feeds, held, hidden, style, again, lines, .. } = std::mem::take(self);
        let mut begin = if hidden { b"\x1b[?25l\x1b[H".to_vec() } else { b"\x1b[H".to_vec() };
        begin.extend(style);
        begin.extend(held.iter().skip(lines.map_or(0, |lines| lines.start)));
        Found::Drawing(Drawing { last_row, feeds, again: again.map(|again| again.rows), begin })
    }

    /// No more is coming, or nobody waits for it.
    fn stop(&mut self) -> Option<Found> {
        if self.lines.as_ref().is_some_and(|lines| lines.certain) {
            return Some(self.drawing());
        }
        match self.command {
            Some(end) => Some(self.end_command(end)),
            None => self.nothing(),
        }
    }
}

impl Emulator {
    /// Takes output in, and the new size where the console draws for it.
    pub(crate) fn follow(&mut self, mut bytes: &[u8]) {
        while let Some((size, _)) = self.own.sizing.told {
            if self.mode(TermMode::ALT_SCREEN) {
                self.stop_waiting();
                self.resize(size);
                break;
            }
            let cursor = &self.term.grid().cursor;
            let first_cell = cursor.point == Point::new(Line(0), Column(0)) && !cursor.input_needs_wrap;
            let hidden = !self.mode(TermMode::SHOW_CURSOR);
            let beginning = &mut self.own.sizing.beginning;
            if beginning.held.is_empty() {
                (beginning.first_cell, beginning.hidden) = (first_cell, hidden);
                let start = bytes.iter().position(|&byte| beginning.starts_with(byte));
                let (before, rest) = bytes.split_at(start.unwrap_or(bytes.len()));
                if !before.is_empty() {
                    bytes = rest;
                    self.parse(before);
                    continue;
                }
            }
            let Some((&byte, rest)) = bytes.split_first() else { return };
            bytes = rest;
            if let Some(found) = beginning.take(byte, size) {
                self.found(found, size);
            }
        }
        self.parse(bytes);
    }

    fn found(&mut self, found: Found, size: Size) {
        match found {
            Found::Nothing(held) => self.parse(&held),
            Found::Command(held, style) => {
                // The console draws it once more with all the rest.
                let Some(rows) = self.command_rows(&held, size) else { return self.parse(&held) };
                self.own.sizing.beginning.again = Some(Again { held, rows });
                self.parse(&style);
            }
            Found::Announced(held) => {
                self.own.sizing.told = None;
                self.resize(size);
                self.parse(&held);
            }
            Found::Drawing(drawing) => {
                self.own.sizing.told = None;
                self.begin(size, &drawing);
                self.parse(&drawing.begin);
            }
        }
    }

    /// The first and last row in which `held` draws the line with the cursor
    /// again, or `None` when it is something else.
    fn command_rows(&self, held: &[u8], size: Size) -> Option<(i32, i32)> {
        let mut drawn = Emulator::new(size, Default::default(), Default::default());
        drawn.feed(held);
        // Also what went up. That can only be the command itself, when it has
        // more rows than the screen.
        let first = drawn.term.topmost_line().0;
        let shown = lines(&drawn.term, first..=drawn.term.grid().cursor.point.line.0);
        let (command, above) = shown.split_last()?;
        if command.text.is_empty() {
            return None;
        }
        // Also what is behind the cursor belongs to it.
        let mut last = command_row(&self.term);
        while last < self.term.bottommost_line().0 && is_wrapped(&self.term.grid()[Line(last)]) {
            last += 1;
        }
        let ours = lines(&self.term, 0..=last).pop()?;
        let nothing_above = above.iter().all(|line| line.text.is_empty() && line.row >= 0);
        (nothing_above && ours.text.contains(&command.text))
            .then_some((command.row, command.row + command.starts.len() as i32 - 1))
    }

    /// Does what the console did before it draws: changes the size, and moves
    /// the lines above its first one into the history. How many these are its
    /// line feeds say only roughly, so the text of the first lines decides.
    fn begin(&mut self, size: Size, drawing: &Drawing) {
        let mut drawn = Emulator::new(size, Default::default(), Default::default());
        drawn.feed(&drawing.begin);
        // Lines that went up for a row that is not counted here.
        let mut uncounted = 0;
        if !self.mode(TermMode::SHOW_CURSOR) {
            // The console does not say where a hidden cursor is. With fewer
            // rows it moves up as many lines as the cursor needs, and what it
            // draws tells how many that were.
            let rows = i32::from(size.rows);
            let last = last_text(&self.term);
            place_cursor(&mut self.term, last);
            let (row, _) = first_row(&self.term, &drawn.term, (last + 1 - rows).max(0));
            place_cursor(&mut self.term, last.min(row + rows - 1));
        } else {
            // Below a full row it waits in an empty one. The console forgets
            // that row when the columns change, and now and then when not. If
            // it has not, the first row is found further down.
            let (row, cursor) = (command_row(&self.term), self.term.grid().cursor.point.line.0);
            if row < cursor {
                place_cursor(&mut self.term, row);
                let counted = self.term.columns() == size.columns() && cursor >= i32::from(size.rows);
                uncounted = i32::from(counted);
            }
        }
        self.resize(size);
        let (cursor, bottom) = (self.term.grid().cursor.point.line.0, self.term.bottommost_line().0);
        let lead = |last: i32| if drawing.last_row { 0 } else { bottom - last };
        let fed = |last: i32| (drawing.feeds as i32 - lead(last)).max(0);
        let guess = match drawing.again {
            // It is where the console drew it before the line feeds.
            Some((first, last)) => (command_start(&self.term) - first + fed(last)).max(0),
            None => fed(cursor) + uncounted,
        };
        let (row, column) = first_row(&self.term, &drawn.term, guess);
        if column > 0 {
            // The console starts within this row, because it knew nothing of
            // the part before when the columns changed.
            let row = &mut self.term.grid_mut()[Line(row)][..];
            row.iter_mut().skip(column).for_each(|cell| *cell = Cell::default());
        }
        up(&mut self.term, row as usize + usize::from(column > 0));
    }

    /// The console did not draw in time, or will not any more.
    fn stop_waiting(&mut self) {
        let Some((size, _)) = self.own.sizing.told.take() else { return };
        while let Some(found) = self.own.sizing.beginning.stop() {
            self.found(found, size);
        }
    }
}

fn place_cursor(term: &mut Term<Answers>, line: i32) {
    let cursor = &mut term.grid_mut().cursor;
    (cursor.point, cursor.input_needs_wrap) = (Point::new(Line(line), Column(0)), false);
}

/// The row with what was typed last: that of the cursor, or the one above when
/// that is full and nothing is behind it yet.
fn command_row(term: &Term<Answers>) -> i32 {
    let (grid, row) = (term.grid(), term.grid().cursor.point.line);
    let full = |row: Line| {
        let half = Flags::LEADING_WIDE_CHAR_SPACER;
        grid[row][..].last().is_some_and(|cell| cell.c != ' ' || cell.flags.contains(half))
            || width(&grid[row][..], term.columns() - 1) == Some(0)
    };
    let below = row > 0 && grid.cursor.point.column == 0 && is_blank(grid, row) && full(row - 1i32);
    row.0 - i32::from(below)
}

/// The row where that line starts.
fn command_start(term: &Term<Answers>) -> i32 {
    let mut row = command_row(term);
    while row > 0 && is_wrapped(&term.grid()[Line(row - 1)]) {
        row -= 1;
    }
    row
}

/// A line on the screen.
struct Text {
    /// Without blanks: the console draws one where a wide character did not
    /// fit into a row.
    text: String,
    /// The row it starts in, and where in the text each of its rows starts.
    row: i32,
    starts: Vec<usize>,
    /// The cursor is in it, so that more of it can follow.
    more: bool,
}

/// The lines in `rows`.
fn lines(term: &Term<Answers>, rows: RangeInclusive<i32>) -> Vec<Text> {
    let grid = term.grid();
    let cursor = grid.cursor.point.line.0;
    let mut lines = Vec::new();
    let mut goes_on = false;
    for row in rows {
        if !goes_on {
            lines.push(Text { text: String::new(), row, starts: Vec::new(), more: false });
        }
        let Some(line) = lines.last_mut() else { break };
        line.starts.push(line.text.len());
        for cell in &grid[Line(row)][..] {
            push(&mut line.text, cell);
        }
        line.more = row == cursor;
        goes_on = is_wrapped(&grid[Line(row)]);
    }
    lines
}

fn push(text: &mut String, cell: &Cell) {
    let half = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
    if !cell.flags.intersects(half) {
        let marks = cell.zerowidth().unwrap_or_default();
        text.extend(std::iter::once(&cell.c).chain(marks).filter(|c| !c.is_whitespace()));
    }
}

/// Whether two lines are the same as far as both are known. `None` when
/// nothing is known of one.
fn same(ours: &Text, drawn: &Text) -> Option<bool> {
    if ours.more && ours.text.is_empty() || drawn.more && drawn.text.is_empty() {
        return None;
    }
    let ours_is_part = ours.more && drawn.text.starts_with(&ours.text);
    let drawn_is_part = drawn.more && ours.text.starts_with(&drawn.text);
    Some(ours.text == drawn.text || ours_is_part || drawn_is_part)
}

/// Where in `line` the console starts when it draws `first`: whether that is
/// the start of a row, the row, and how much text of the row is before it.
fn start_in(line: &Text, first: &Text) -> Option<(bool, i32, usize)> {
    if first.text.is_empty() {
        return (line.text.is_empty() && !line.more && !first.more).then_some((true, line.row, 0));
    }
    // Usually it is the line from one of its rows on.
    if let Some(before) = line.text.strip_suffix(&first.text) {
        let at = before.len();
        let row = line.starts.partition_point(|&start| start <= at).saturating_sub(1);
        let more = at - line.starts.get(row).copied().unwrap_or(0);
        return Some((more == 0, line.row + row as i32, more));
    }
    // Or only a part of it is known, here or there.
    let row = line.starts.iter().position(|&start| {
        let rest = line.text.get(start..).unwrap_or_default();
        first.more && rest.starts_with(&first.text)
            || line.more && !rest.is_empty() && first.text.starts_with(rest)
    })?;
    Some((true, line.row + row as i32, 0))
}

/// The row where the console's screen starts, of which `drawn` has the first
/// lines, and how many cells of that row are before it. Of several places
/// that fit equally well it is the closest to `guess`.
fn first_row(term: &Term<Answers>, drawn: &Term<Answers>, guess: i32) -> (i32, usize) {
    let to_cursor = |term: &Term<Answers>| lines(term, 0..=term.grid().cursor.point.line.0);
    let (ours, drawn) = (to_cursor(term), to_cursor(drawn));
    let Some(first) = drawn.first() else { return (guess, 0) };
    let place = |at: usize| {
        let (line, below) = (ours.get(at)?, ours.get(at + 1..)?);
        let start = start_in(line, first);
        let first_fits = start.map(|_| true).or_else(|| same(line, first));
        let below_fit =
            below.iter().zip(drawn.iter().skip(1)).map(|(ours, drawn)| (same(ours, drawn), drawn));
        let (mut fit, mut wrong) = (0, false);
        for (fits, drawn) in std::iter::once((first_fits, first)).chain(below_fit) {
            match fits {
                // An empty line proves nothing, there are too many.
                Some(true) => fit += i32::from(!drawn.text.is_empty()),
                Some(false) => (fit, wrong) = (fit - 1, true),
                None => {}
            }
        }
        if fit < 1 && (wrong || start.is_none()) {
            return None;
        }
        // The console sometimes leaves a character out. The next line tells.
        let next = below.first().map_or(line.row, |next| next.row - first.starts.len() as i32);
        let (at_row, row, more) = start.unwrap_or((false, next.max(0), 0));
        Some((fit, at_row, -(row - guess).abs(), row, more))
    };
    let Some((_, _, _, row, more)) = (0..ours.len()).filter_map(place).max() else {
        // It has gone past all that it has sent.
        let empty = ours.last().is_some_and(|line| line.text.is_empty());
        return (term.grid().cursor.point.line.0 + i32::from(!empty), 0);
    };
    if more == 0 {
        return (row, 0);
    }
    let mut before = String::new();
    let cells = term.grid()[Line(row)][..].iter().take_while(|cell| {
        let on = before.len() < more || cell.flags.contains(Flags::WIDE_CHAR_SPACER);
        push(&mut before, cell);
        on
    });
    (row, cells.count())
}

/// Moves all lines up, as line feeds in the last row do.
fn up(term: &mut Term<Answers>, lines: usize) {
    if lines > 0 {
        let all = Line(0)..Line(term.screen_lines() as i32);
        let grid = term.grid_mut();
        let template = std::mem::take(&mut grid.cursor.template);
        grid.scroll_up(&all, lines);
        grid.cursor.template = template;
        grid.cursor.point = Point::new(all.end - 1i32, Column(0));
        grid.cursor.input_needs_wrap = false;
    }
}

/// Changes the size of the grid.
pub(crate) fn resize(term: &mut Term<Answers>, own: &mut Own, size: Size) {
    if term.screen_lines() != size.screen_lines() {
        term.selection = None;
    }
    if term.mode().contains(TermMode::ALT_SCREEN) {
        if own.main.is_none() {
            own.main = Some(take_main(term));
        }
        term.resize(size);
    } else {
        anchored(term, size);
    }
    let whole = (0, size.screen_lines().saturating_sub(1));
    (own.region, own.main_region) = (whole, whole);
    own.pictures.forget();
}

/// Takes the main screen out of `term` while the other one is in use. The
/// console leaves it as it is until then, whatever sizes there are meanwhile.
/// Following them would move lines into the history that the console draws
/// again.
fn take_main(term: &mut Term<Answers>) -> Grid<Cell> {
    let empty = |term: &Term<Answers>| Grid::new(term.screen_lines(), term.columns(), 0);
    // `Term` clears the other one when it comes back.
    let nothing = empty(term);
    let other = std::mem::replace(term.grid_mut(), nothing);
    term.swap_alt();
    let nothing = empty(term);
    let main = std::mem::replace(term.grid_mut(), nothing);
    term.swap_alt();
    *term.grid_mut() = other;
    main
}

/// Puts the main screen back, which is in use again, and changes its size
/// once. `saved` is a cursor on it and moves along.
pub(crate) fn put_main(term: &mut Term<Answers>, main: Grid<Cell>, saved: &mut Point) {
    let size = Size { columns: term.columns() as u16, rows: term.screen_lines() as u16 };
    *term.grid_mut() = main;
    let before = term.grid().cursor.point;
    anchored(term, size);
    let after = term.grid().cursor.point;
    if *saved == before {
        *saved = after;
    } else {
        saved.line += after.line - before.line;
    }
}

/// The last row with text in it.
fn last_text(term: &Term<Answers>) -> i32 {
    let mut rows = (0..term.screen_lines() as i32).rev();
    rows.find(|&line| !is_blank(term.grid(), Line(line))).unwrap_or(0)
}

/// Rows down to the cursor or the last text.
fn used_rows(term: &Term<Answers>) -> u16 {
    term.grid().cursor.point.line.0.max(last_text(term)) as u16 + 1
}

/// Notes whether the text of the row above `first` goes on in that one, and
/// returns whether it did.
fn join(term: &mut Term<Answers>, first: i32, on: bool) -> bool {
    let (above, last) = (Line(first - 1), term.last_column());
    if above < term.topmost_line() {
        return false;
    }
    let flags = &mut term.grid_mut()[above][last].flags;
    let before = flags.contains(Flags::WRAPLINE);
    flags.set(Flags::WRAPLINE, on);
    before
}

fn anchored(term: &mut Term<Answers>, size: Size) {
    let columns = term.columns();
    if columns == size.columns() && term.screen_lines() == size.screen_lines() {
        return;
    }
    let cut = join(term, 0, false);
    let wrapped = |term: &Term<Answers>, line: i32| is_wrapped(&term.grid()[Line(line)]);
    // Lines that begin between the top and the cursor, counted without wraps.
    let begun = (0..term.grid().cursor.point.line.0).filter(|&line| !wrapped(term, line)).count();
    if term.columns() != size.columns() {
        // `Term` takes empty rows below the text for text, and pushes the
        // first lines out for them when others get longer.
        let used = Size { columns: term.columns() as u16, rows: used_rows(term).max(2) };
        term.resize(used);
        term.resize(Size { columns: size.columns, ..used });
    }
    term.resize(size);

    // The same number up from the cursor is where the console's screen begins.
    let (mut left, mut first) = (begun, term.grid().cursor.point.line.0);
    while first > term.topmost_line().0 {
        if !wrapped(term, first - 1) {
            if left == 0 {
                break;
            }
            left -= 1;
        }
        first -= 1;
    }
    // One line again, to copy and for the next change. With other columns
    // the part above can end anywhere; a gap within the line would be worse.
    let above = Line(first - 1);
    let full = above >= term.topmost_line() && term.grid()[above][term.last_column()].c != ' ';
    if cut && (full || size.columns() == columns) {
        join(term, first, true);
    }
    if let Ok(back @ 1..) = usize::try_from(first) {
        let template = std::mem::take(&mut term.grid_mut().cursor.template);
        term.scroll_up(back);
        let grid = term.grid_mut();
        grid.cursor.template = template;
        grid.cursor.point.line -= back;
        grid.saved_cursor.point.line = (grid.saved_cursor.point.line - back).max(Line(0));
    }
}
