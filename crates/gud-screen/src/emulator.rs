//! The grid, with xterm.js' behaviour where alacritty's differs, and with
//! limits on what a program can make it do.

use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Cursor, Dimensions, Grid, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color;
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::{
    self, Attr, CharsetIndex, ClearMode, CursorShape, CursorStyle, Handler, Hyperlink, LineClearMode, Mode,
    PrivateMode, Processor, StandardCharset, TabulationClearMode, Timeout,
};
use unicode_width::UnicodeWidthChar;

use crate::colour::{Palette, Theme};
use crate::copy::{is_wrapped, width};
use crate::mouse::{Encoding, Tracking};
use crate::resize::{put_main, Sizing};
use crate::select::Selecting;
use crate::snapshot::{keep_picture, Pictures};
use crate::strings::{Part, Strings};
use crate::threads::Input;
use crate::Size;

/// Lines kept above the screen.
pub(crate) const HISTORY: usize = 10_000;

/// A program that announces a whole picture gets this long to finish it.
pub(crate) const PICTURE: Duration = Duration::from_millis(150);

/// Combining characters kept in one cell. Without a limit one cell could take
/// all memory.
const MARKS: usize = 16;

/// The longest address of a link; browsers accept little more.
const ADDRESS: usize = 4096;

/// Sends the terminal's answers to the program.
pub(crate) struct Answers(Arc<Input>);

impl EventListener for Answers {
    /// Runs while the grid is locked, so it only puts the answer in the queue.
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            self.0.answer(text.into_bytes());
        }
    }
}

/// `vte` can hold back a whole picture by itself, up to 2 MiB, and then
/// parses it in one go. That could take long while the grid is locked, so the
/// picture is held back where it is shown instead, see [`Pictures`].
#[derive(Default)]
struct NeverHoldBack;

impl Timeout for NeverHoldBack {
    fn set_timeout(&mut self, _: Duration) {}
    fn clear_timeout(&mut self) {}
    fn pending_timeout(&self) -> bool {
        false
    }
}

/// Takes the end of a string that was too long.
struct Nowhere;
impl Handler for Nowhere {}

pub(crate) struct Emulator {
    pub(crate) term: Term<Answers>,
    parser: Processor<NeverHoldBack>,
    strings: Strings,
    /// The beginning of a character whose other bytes have not come yet.
    cut: Vec<u8>,
    pub(crate) own: Own,
    pub(crate) selecting: Selecting,
}

/// What `Term` does not keep.
pub(crate) struct Own {
    answers: Arc<Input>,
    pub(crate) theme: Theme,
    pub(crate) tracking: Tracking,
    pub(crate) encoding: Encoding,
    /// Until when nothing of the grid is shown, because the program said that
    /// it is drawing a new picture.
    pub(crate) picture: Option<Instant>,
    /// A picture was finished since this was last asked.
    pub(crate) finished: bool,
    pub(crate) pictures: Pictures,
    pub(crate) focused: bool,
    pub(crate) sizing: Sizing,
    /// First and last line that scroll, of the screen in use.
    pub(crate) region: (usize, usize),
    /// The same of the main screen, while the other is in use.
    pub(crate) main_region: (usize, usize),
    /// The main screen as it was when the other one came into use, if the
    /// size has changed since.
    pub(crate) main: Option<Grid<Cell>>,
    /// The cursor it had saved.
    main_saved: Cursor<Cell>,
    /// Characters that may still be printed by the bytes at hand.
    allowed: usize,
    extras: Extras,
    /// All output, for tests that ask for it.
    #[cfg(test)]
    pub(crate) heard: Option<Vec<u8>>,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }
    fn screen_lines(&self) -> usize {
        usize::from(self.rows)
    }
    fn columns(&self) -> usize {
        usize::from(self.columns)
    }
}

impl Emulator {
    pub(crate) fn new(size: Size, theme: Theme, answers: Arc<Input>) -> Emulator {
        let config = Config {
            scrolling_history: HISTORY,
            default_cursor_style: CursorStyle { shape: CursorShape::Block, blinking: true },
            vi_mode_cursor_style: None,
            semantic_escape_chars: String::new(),
            kitty_keyboard: false,
            // Output, also that of a remote computer, never reaches the clipboard.
            osc52: Osc52::Disabled,
        };
        let whole = (0, size.screen_lines().saturating_sub(1));
        Emulator {
            term: Term::new(config, &size, Answers(Arc::clone(&answers))),
            parser: Processor::new(),
            strings: Strings::default(),
            cut: Vec::new(),
            own: Own {
                answers,
                theme,
                tracking: Tracking::Off,
                encoding: Encoding::Default,
                picture: None,
                finished: false,
                pictures: Pictures::default(),
                focused: false,
                sizing: Sizing::default(),
                region: whole,
                main_region: whole,
                main: None,
                main_saved: Cursor::default(),
                allowed: 0,
                extras: Extras::default(),
                #[cfg(test)]
                heard: None,
            },
            selecting: Selecting::default(),
        }
    }

    /// Takes in output, at most a few hundred bytes so that the caller can
    /// give up the lock in between.
    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        #[cfg(test)]
        if let Some(heard) = &mut self.own.heard {
            heard.extend(bytes);
        }
        // Ten bytes can ask to repeat a character 65,535 times. Real programs
        // repeat it along a line, which this leaves room for.
        let (columns, rows) = (self.term.columns(), self.term.screen_lines());
        self.own.allowed = bytes.len() + (columns * rows).max(columns * 128);
        self.follow(bytes);
    }

    /// `vte` can keep a character that is cut in two by itself, but 0.15.0
    /// then loses what follows it. So it never gets one that is not whole.
    pub(crate) fn parse(&mut self, mut bytes: &[u8]) {
        if !self.cut.is_empty() {
            bytes = self.finish_character(bytes);
        }
        let (whole, rest) = bytes.split_at(bytes.len() - unfinished(bytes));
        self.parse_whole(whole);
        if !rest.is_empty() {
            self.hold_back(rest, whole);
        }
    }

    fn parse_whole(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            match self.strings.next(&mut bytes) {
                Some(Part::Pass(part)) => {
                    self.parser.advance(&mut Rules { term: &mut self.term, own: &mut self.own }, part);
                }
                Some(Part::Close(end)) => self.parser.advance(&mut Nowhere, end),
                None => {}
            }
        }
    }

    /// Parses the character that was cut together with its other bytes, and
    /// returns what comes after them.
    #[cold]
    fn finish_character<'a>(&mut self, mut bytes: &'a [u8]) -> &'a [u8] {
        let mut character = std::mem::take(&mut self.cut);
        while let Some((&byte, rest)) = bytes.split_first() {
            bytes = rest;
            character.push(byte);
            let next = character.split_off(character.len() - unfinished(&character));
            if character.is_empty() {
                character = next;
                continue;
            }
            self.parse_whole(&character);
            if next.is_empty() {
                return bytes;
            }
            // It was none, because another one begins.
            self.hold_back(&next, &character);
            character = std::mem::take(&mut self.cut);
        }
        self.cut = character;
        bytes
    }

    /// Keeps `rest`, the beginning of a character, for later.
    #[cold]
    fn hold_back(&mut self, rest: &[u8], before: &[u8]) {
        self.cut.extend_from_slice(rest);
        if unfinished(before) > 0 {
            // `rest` proves that this one never ends, which `vte` sees only
            // with the next byte. This one means nothing.
            self.parse_whole(&[0]);
        }
    }

    pub(crate) fn mode(&self, mode: TermMode) -> bool {
        self.term.mode().contains(mode)
    }

    pub(crate) fn size(&self) -> Size {
        let small = |number: usize| u16::try_from(number).unwrap_or(u16::MAX);
        Size { columns: small(self.term.columns()), rows: small(self.term.screen_lines()) }
    }

    /// An empty one like this, with the last size that was asked for.
    pub(crate) fn blank(&self) -> Emulator {
        let size = self.own.sizing.last().unwrap_or(self.size());
        Emulator::new(size, self.own.theme.clone(), Arc::clone(&self.own.answers))
    }

    /// Changes the size at once; see [`Emulator::ask`] while a shell runs.
    pub(crate) fn resize(&mut self, size: Size) {
        if self.size() != size {
            crate::resize::resize(&mut self.term, &mut self.own, size);
        }
    }

    /// Whether a new picture is still being drawn.
    pub(crate) fn drawing(&self, now: Instant) -> bool {
        self.own.picture.is_some_and(|until| now < until)
    }

    /// Gets the screen ready for another shell: what is on it goes up into
    /// the history, and nothing the last program set stays.
    pub(crate) fn start_over(&mut self) {
        let mut rules = Rules { term: &mut self.term, own: &mut self.own };
        rules.leave_other_screen();
        rules.unset_private_mode(PrivateMode::Named(ansi::NamedPrivateMode::Origin));
        rules.set_scrolling_region(1, None);
        let term = &mut self.term;
        let used = (0..term.screen_lines())
            .rev()
            .find(|&row| !crate::copy::is_blank(term.grid(), Line(row as i32)))
            .map_or(0, |row| row + 1);
        term.terminal_attribute(Attr::Reset);
        term.set_hyperlink(None);
        term.scroll_up(used);
        term.clear_tabs(TabulationClearMode::All);
        for column in (0..term.columns()).step_by(8) {
            term.goto(0, column);
            term.set_horizontal_tabstop();
        }
        term.goto(0, 0);
        (0..color::COUNT).for_each(|index| term.reset_color(index));
        term.selection = None;
        for mode in [1u16, 1004, 2004] {
            unset(term, mode);
        }
        term.unset_mode(Mode::Named(ansi::NamedMode::Insert));
        term.unset_mode(Mode::Named(ansi::NamedMode::LineFeedNewLine));
        term.set_private_mode(PrivateMode::Named(ansi::NamedPrivateMode::ShowCursor));
        term.set_private_mode(PrivateMode::Named(ansi::NamedPrivateMode::LineWrap));
        term.set_cursor_style(None);
        term.set_active_charset(CharsetIndex::G0);
        for index in [CharsetIndex::G0, CharsetIndex::G1, CharsetIndex::G2, CharsetIndex::G3] {
            term.configure_charset(index, StandardCharset::Ascii);
        }
        // Over the one that the last program saved.
        term.save_cursor_position();
        (self.own.tracking, self.own.encoding) = (Tracking::Off, Encoding::Default);
        self.own.picture = None;
        self.own.pictures.forget();
        self.parser = Processor::new();
        self.strings = Strings::default();
        self.cut.clear();
    }
}

/// How many bytes at the end are the beginning of a character in UTF-8. Bytes
/// that cannot become one do not count.
fn unfinished(bytes: &[u8]) -> usize {
    if bytes.last().is_none_or(u8::is_ascii) {
        return 0;
    }
    let begins = |&length: &usize| {
        let end = bytes.get(bytes.len() - length..).unwrap_or_default();
        std::str::from_utf8(end).is_err_and(|error| error.valid_up_to() == 0 && error.error_len().is_none())
    };
    (1..=bytes.len().min(3)).find(begins).unwrap_or(0)
}

fn unset(term: &mut Term<Answers>, mode: u16) {
    let named = match mode {
        1 => ansi::NamedPrivateMode::CursorKeys,
        1004 => ansi::NamedPrivateMode::ReportFocusInOut,
        _ => ansi::NamedPrivateMode::BracketedPaste,
    };
    term.unset_private_mode(PrivateMode::Named(named));
}

/// Bounds the memory for what most cells do not have: combining characters,
/// links and coloured underlines. Each costs an allocation, so that a few
/// bytes of output for each of millions of cells would add up to gigabytes.
#[derive(Default)]
struct Extras {
    /// Allocated since the grid was last weighed.
    since: usize,
    full: bool,
}

/// What one allocation costs besides the text in it.
const EXTRA: usize = 128;

impl Extras {
    /// How much may be in the grid, and after how much more it is weighed.
    const LIMIT: usize = 64 << 20;
    const EVERY: usize = 32 << 20;

    fn allow(&mut self, term: &Term<Answers>, bytes: usize) -> bool {
        self.since += EXTRA + bytes;
        if self.since > Extras::EVERY {
            self.since = 0;
            self.full = Extras::weigh(term) > Extras::LIMIT;
        }
        !self.full
    }

    fn weigh(term: &Term<Answers>) -> usize {
        let grid = term.grid();
        let (mut weight, mut last, mut last_link) = (0, std::ptr::null(), None);
        for line in grid.topmost_line().0..=grid.bottommost_line().0 {
            for cell in &grid[Line(line)][..] {
                let Some(extra) = &cell.extra else { continue };
                // Neighbours share what they have in common.
                if last == Arc::as_ptr(extra) {
                    continue;
                }
                last = Arc::as_ptr(extra);
                weight += EXTRA;
                let link = cell.hyperlink();
                if link != last_link {
                    weight += link.as_ref().map_or(0, |link| link.uri().len());
                    last_link = link;
                }
            }
        }
        weight
    }
}

/// Passes everything on to `Term`, except where a comment says otherwise.
struct Rules<'a> {
    term: &'a mut Term<Answers>,
    own: &'a mut Own,
}

impl Rules<'_> {
    fn answer(&self, text: String) {
        self.own.answers.answer(text.into_bytes());
    }

    fn at_end(&self) -> bool {
        self.term.grid().cursor.input_needs_wrap
    }

    /// Runs `change` and keeps the selection, which `Term` would drop. A shell
    /// that redraws its line would otherwise take away what the user selected.
    fn keeping_selection(&mut self, change: impl FnOnce(&mut Term<Answers>)) {
        let selection = self.term.selection.take();
        change(self.term);
        self.term.selection = selection;
    }

    /// Marks the cursor's line as going on in the next one, or not.
    fn set_wrapped(&mut self, line: Line, on: bool) {
        let last = self.term.last_column();
        if line >= self.term.topmost_line() {
            self.term.grid_mut()[line][last].flags.set(Flags::WRAPLINE, on);
        }
    }

    /// Runs `change` on the cursor's line. That the line goes on in the next
    /// one is noted in its last cell and would go with that; for xterm.js the
    /// next line knows, until something starts there anew.
    fn keeping_wrap(&mut self, change: impl FnOnce(&mut Term<Answers>)) {
        let line = self.term.grid().cursor.point.line;
        let wrapped = is_wrapped(&self.term.grid()[line]);
        change(self.term);
        if wrapped {
            self.set_wrapped(line, true);
        }
        // Half of a wide character may be left. `Term` would later clear a
        // neighbour that has nothing to do with it.
        let row = &mut self.term.grid_mut()[line][..];
        for at in 0..row.len() {
            if width(row, at).is_none() {
                if let Some(cell) = row.get_mut(at) {
                    cell.clear_wide();
                    cell.flags.remove(Flags::WIDE_CHAR_SPACER);
                }
            }
        }
    }

    /// The same for what works on characters, which brings a cursor that is
    /// behind the last column back onto it.
    fn changing_line(&mut self, change: impl FnOnce(&mut Term<Answers>)) {
        self.keeping_wrap(change);
        self.term.grid_mut().cursor.input_needs_wrap = false;
    }

    /// The cursor's line was cleared from its beginning.
    fn starts_anew(&mut self) {
        let above = self.term.grid().cursor.point.line - 1i32;
        self.set_wrapped(above, false);
    }

    /// Runs `change`, which moves the lines from `first` on by `by`, and
    /// moves along with them whether they belong to the line before.
    fn moving_wraps(&mut self, first: usize, by: isize, change: impl FnOnce(&mut Self)) {
        // The first line behind those that move keeps what it has.
        let lines = first..self.own.region.1 + 2;
        let above = |line: usize| Line(line as i32 - 1);
        let grid = self.term.grid();
        let known = |line: usize| above(line) >= grid.topmost_line() && is_wrapped(&grid[above(line)]);
        let before: Vec<bool> = lines.clone().map(known).collect();
        change(self);
        let Some((&behind, moved)) = before.split_last() else { return };
        for line in lines.clone() {
            let from = (line - first).checked_add_signed(-by);
            let on = if line + 1 == lines.end {
                behind
            } else {
                from.and_then(|from| moved.get(from)) == Some(&true)
            };
            self.set_wrapped(above(line), on);
        }
    }

    /// Moves the cursor down, and the lines up when it is on the last one.
    fn next_line(&mut self) {
        let (first, last) = self.own.region;
        if self.line() != last || last + 1 == self.term.screen_lines() && first == 0 {
            self.term.linefeed();
        } else if first > 0 {
            self.remove_lines(first, 1);
        } else {
            // Into the history, and the lines below stay as they are.
            let last = Line(last as i32);
            let wrapped = is_wrapped(&self.term.grid()[last]);
            self.term.linefeed();
            self.set_wrapped(last - 1i32, false);
            self.set_wrapped(last, wrapped);
        }
    }

    fn scrolls(&self, line: usize) -> bool {
        (self.own.region.0..=self.own.region.1).contains(&line)
    }

    fn line(&self) -> usize {
        self.term.grid().cursor.point.line.0 as usize
    }

    fn at_start(&self) -> bool {
        self.term.grid().cursor.point.column == 0
    }

    /// Clears the other halves of wide characters that the next one, of so many
    /// columns, is about to cover in part.
    fn split_wide(&mut self, columns: usize) {
        let grid = self.term.grid_mut();
        if grid.cursor.input_needs_wrap {
            return;
        }
        let (line, start) = (grid.cursor.point.line, grid.cursor.point.column.0);
        let last = start + columns - 1;
        let row = &grid[line][..];
        let is = |at: usize, half| row.get(at).is_some_and(|cell| cell.flags.contains(half));
        let left = is(start, Flags::WIDE_CHAR_SPACER).then(|| start.saturating_sub(1));
        let right = is(last, Flags::WIDE_CHAR).then_some(last + 1);
        if left.is_some() || right.is_some() {
            let blank = Cell { c: ' ', ..grid.cursor.template.clone() };
            for at in left.into_iter().chain(right) {
                if let Some(cell) = grid[line][..].get_mut(at) {
                    // That the line goes on is noted in its last cell.
                    let kept = cell.flags & Flags::WRAPLINE;
                    *cell = blank.clone();
                    cell.flags.insert(kept);
                }
            }
        }
    }

    /// A wide character does not fit into the last column and goes into the
    /// next line.
    fn leave_last_column(&mut self) {
        let last = self.term.last_column();
        let cursor = &mut self.term.grid_mut().cursor;
        if cursor.point.column == last && !cursor.input_needs_wrap {
            cursor.input_needs_wrap = true;
            let gap = Cell { c: ' ', ..cursor.template.clone() };
            let cell = self.term.grid_mut().cursor_cell();
            let kept = cell.flags & Flags::WRAPLINE;
            *cell = gap;
            cell.flags.insert(Flags::LEADING_WIDE_CHAR_SPACER | kept);
        }
    }

    /// Adds a combining character to the cell before the cursor.
    fn combine(&mut self, c: char) {
        let grid = self.term.grid();
        let point = grid.cursor.point;
        let mut column = point.column.0;
        if !grid.cursor.input_needs_wrap {
            column = column.saturating_sub(1);
        }
        let row = &grid[point.line][..];
        if row.get(column).is_some_and(|cell| cell.flags.contains(Flags::WIDE_CHAR_SPACER)) {
            column = column.saturating_sub(1);
        }
        let marks = row.get(column).and_then(Cell::zerowidth).map_or(0, <[char]>::len);
        if marks < MARKS && self.own.extras.allow(self.term, 0) {
            self.term.input(c);
        }
    }

    fn enter_other_screen(&mut self) {
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        self.own.main_saved = self.term.grid().saved_cursor.clone();
        self.term.swap_alt();
        self.own.main_region = self.own.region;
        self.scroll_between(0, self.term.screen_lines().saturating_sub(1));
    }

    fn leave_other_screen(&mut self) {
        if !self.term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        self.term.swap_alt();
        // `Term` puts the cursor there. The size may be another one by now.
        let mut saved = self.own.main_saved.clone();
        if let Some(main) = self.own.main.take() {
            put_main(self.term, main, &mut saved.point);
        }
        saved.point.line = saved.point.line.clamp(Line(0), self.term.bottommost_line());
        saved.point.column = saved.point.column.min(self.term.last_column());
        self.term.grid_mut().saved_cursor = saved;
        let (first, last) = self.own.main_region;
        self.scroll_between(first, last);
    }

    /// Sets the lines that scroll and leaves the cursor where it is.
    fn scroll_between(&mut self, first: usize, last: usize) {
        let cursor = self.term.grid().cursor.clone();
        self.term.set_scrolling_region(first + 1, Some(last + 1));
        self.term.grid_mut().cursor = cursor;
        self.own.region = (first, last);
    }

    fn track(&mut self, tracking: Tracking) {
        self.own.tracking = tracking;
        if tracking != Tracking::Off {
            self.term.selection = None;
        }
    }

    fn finish_picture(&mut self) {
        if self.own.picture.take().is_some() {
            self.own.finished = true;
            self.own.pictures.unseen.set(true);
        }
    }

    /// Modes that `Term` does not know or treats differently. Returns whether
    /// `mode` was one.
    fn private_mode(&mut self, mode: PrivateMode, on: bool) -> bool {
        match (mode.raw(), on) {
            // A change to 132 columns. xterm.js ignores it, alacritty clears
            // the screen. The other two have no use here.
            (3 | 1005 | 1007, _) => {}
            (6, false) => {
                self.term.unset_private_mode(mode);
                self.term.goto(0, 0);
            }
            (9, true) => self.track(Tracking::Presses),
            (1000, true) => self.track(Tracking::Clicks),
            (1002, true) => self.track(Tracking::Drags),
            (1003, true) => self.track(Tracking::Moves),
            (9 | 1000 | 1002 | 1003, false) => self.track(Tracking::Off),
            (1004, true) => {
                self.term.set_private_mode(mode);
                self.answer(focus(self.own.focused).into());
            }
            (1006, true) => self.own.encoding = Encoding::Cells,
            (1016, true) => self.own.encoding = Encoding::Pixels,
            (1006 | 1016, false) => self.own.encoding = Encoding::Default,
            (47 | 1047, true) => self.enter_other_screen(),
            (47 | 1047, false) => {
                // Unlike with 1049 the cursor stays where it is.
                let cursor = self.term.grid().cursor.clone();
                self.leave_other_screen();
                self.term.grid_mut().cursor = cursor;
            }
            (1048, true) => self.term.save_cursor_position(),
            (1048, false) => self.restore_cursor_position(),
            (1049, true) => {
                self.term.save_cursor_position();
                self.enter_other_screen();
            }
            (1049, false) => {
                self.leave_other_screen();
                self.restore_cursor_position();
            }
            (2026, true) => {
                if self.own.picture.is_none() {
                    keep_picture(self.term, self.own);
                    self.own.picture = Some(Instant::now() + PICTURE);
                }
            }
            (2026, false) => self.finish_picture(),
            _ => return false,
        }
        true
    }
}

/// What a program is told when it asked to hear about the focus.
pub(crate) fn focus(focused: bool) -> &'static str {
    if focused {
        "\x1b[I"
    } else {
        "\x1b[O"
    }
}

impl Handler for Rules<'_> {
    fn input(&mut self, c: char) {
        if c == '\u{feff}' {
            // Begins files; xterm.js leaves it out as well.
            return;
        }
        // Inserting moves the rest of the row each time.
        let inserts = self.term.mode().contains(TermMode::INSERT);
        let cost = if inserts { 1 + self.term.columns() / 100 } else { 1 };
        let Some(allowed) = self.own.allowed.checked_sub(cost) else { return };
        self.own.allowed = allowed;
        if c >= '\u{80}' && c.width() == Some(0) {
            self.combine(c);
            return;
        }
        // `Term` gives none more than two.
        let columns = if c < '\u{300}' { 1 } else { c.width().unwrap_or(1).min(2) };
        if columns == 2 && self.term.mode().contains(TermMode::LINE_WRAP) {
            self.leave_last_column();
        }
        let last = self.line() == self.own.region.1 || self.line() + 1 == self.term.screen_lines();
        if last && self.at_end() && self.term.mode().contains(TermMode::LINE_WRAP) {
            self.next_line();
            self.set_wrapped(self.term.grid().cursor.point.line - 1i32, true);
            self.term.carriage_return();
        }
        if inserts && !self.at_end() {
            // `Term` takes what it pushes out for a neighbour of the cursor.
            let insert = Mode::Named(ansi::NamedMode::Insert);
            self.keeping_wrap(|term| {
                term.insert_blank(columns);
                term.unset_mode(insert);
                term.input(c);
                term.set_mode(insert);
            });
            return;
        }
        self.split_wide(columns);
        let cursor = &self.term.grid().cursor;
        if cursor.point.column + 1 >= self.term.last_column() && !cursor.input_needs_wrap {
            self.keeping_wrap(|term| term.input(c));
        } else {
            self.term.input(c);
        }
    }

    // A title is shown nowhere, and could be of any length.
    fn set_title(&mut self, _: Option<String>) {}
    fn push_title(&mut self) {}
    fn pop_title(&mut self) {}

    // Programs neither read nor write the clipboard.
    fn clipboard_store(&mut self, _: u8, _: &[u8]) {}
    fn clipboard_load(&mut self, _: u8, _: &str) {}

    // xterm.js does not tell its size either.
    fn text_area_size_pixels(&mut self) {}
    fn text_area_size_chars(&mut self) {}

    /// Answers as xterm.js does.
    fn identify_terminal(&mut self, intermediate: Option<char>) {
        match intermediate {
            None => self.answer("\x1b[?1;2c".into()),
            Some('>') => self.answer("\x1b[>0;276;0c".into()),
            Some(_) => {}
        }
    }

    fn dynamic_color_sequence(&mut self, prefix: String, index: usize, _: &str) {
        let colour = Palette { theme: &self.own.theme, changed: self.term.colors() }.number(index);
        let [r, g, b] = [colour.r, colour.g, colour.b];
        self.answer(format!("\x1b]{prefix};rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}\x1b\\"));
    }

    fn set_hyperlink(&mut self, link: Option<Hyperlink>) {
        let link = link.filter(|link| {
            let web = ["http://", "https://"].iter().any(|start| {
                link.uri.get(..start.len()).is_some_and(|begin| begin.eq_ignore_ascii_case(start))
            });
            web && link.uri.len() <= ADDRESS && !link.uri.chars().any(char::is_control)
        });
        let link = link.map(|link| Hyperlink { id: link.id.filter(|id| id.len() <= 256), uri: link.uri });
        let link = link.filter(|link| self.own.extras.allow(self.term, link.uri.len()));
        self.term.set_hyperlink(link);
    }

    fn terminal_attribute(&mut self, attribute: Attr) {
        match attribute {
            // 21 is a double underline in xterm.js; `Attr::CancelBold` comes
            // from nothing else.
            Attr::CancelBold => self.term.terminal_attribute(Attr::DoubleUnderline),
            Attr::UnderlineColor(Some(_)) if !self.own.extras.allow(self.term, 0) => {}
            other => self.term.terminal_attribute(other),
        }
    }

    fn set_private_mode(&mut self, mode: PrivateMode) {
        if !self.private_mode(mode, true) {
            self.term.set_private_mode(mode);
        }
    }

    fn unset_private_mode(&mut self, mode: PrivateMode) {
        if !self.private_mode(mode, false) {
            self.term.unset_private_mode(mode);
        }
    }

    fn report_private_mode(&mut self, mode: PrivateMode) {
        let number = mode.raw();
        let on = match number {
            9 => self.own.tracking == Tracking::Presses,
            1000 => self.own.tracking == Tracking::Clicks,
            1002 => self.own.tracking == Tracking::Drags,
            1003 => self.own.tracking == Tracking::Moves,
            1006 => self.own.encoding == Encoding::Cells,
            1016 => self.own.encoding == Encoding::Pixels,
            47 | 1047 => self.term.mode().contains(TermMode::ALT_SCREEN),
            2026 => self.own.picture.is_some(),
            _ => return self.term.report_private_mode(mode),
        };
        self.answer(format!("\x1b[?{number};{}$y", if on { 1 } else { 2 }));
    }

    fn reset_state(&mut self) {
        self.leave_other_screen();
        self.term.reset_state();
        (self.own.tracking, self.own.encoding) = (Tracking::Off, Encoding::Default);
        self.finish_picture();
        let whole = (0, self.term.screen_lines().saturating_sub(1));
        (self.own.region, self.own.main_region) = (whole, whole);
    }

    /// Ignores a region of less than two lines or outside the screen, which
    /// `Term` takes as it comes.
    fn set_scrolling_region(&mut self, top: usize, bottom: Option<usize>) {
        let rows = self.term.screen_lines();
        let bottom = bottom.unwrap_or(rows).min(rows);
        if bottom > top {
            self.own.region = (top - 1, bottom - 1);
            self.term.set_scrolling_region(top, Some(bottom));
        }
    }

    fn linefeed(&mut self) {
        // On the last line, below those that scroll, it does nothing.
        let moves = self.scrolls(self.line()) || self.line() + 1 < self.term.screen_lines();
        self.next_line();
        if self.term.mode().contains(TermMode::LINE_FEED_NEW_LINE) {
            self.term.carriage_return();
        }
        self.term.grid_mut().cursor.input_needs_wrap = false;
        if moves {
            self.starts_anew();
        }
    }

    /// Only moves the cursor. `Term` stores the tab in the cell, and wraps
    /// at the end of a line.
    fn put_tab(&mut self, count: u16) {
        self.move_forward_tabs(count);
    }

    fn move_forward_tabs(&mut self, count: u16) {
        if !self.at_end() {
            self.term.move_forward_tabs(count);
        }
    }

    /// To the first column when there is no stop before the cursor, where
    /// `Term` stays.
    fn move_backward_tabs(&mut self, count: u16) {
        for _ in 0..count {
            let before = self.term.grid().cursor.point.column;
            if self.at_end() || before == 0 {
                return;
            }
            self.term.move_backward_tabs(1);
            if self.term.grid().cursor.point.column == before {
                self.term.grid_mut().cursor.point.column = Column(0);
            }
        }
    }

    /// Alone among these the new lines do not take the colour in use.
    fn scroll_down(&mut self, count: usize) {
        let template = std::mem::take(&mut self.term.grid_mut().cursor.template);
        self.insert_lines(self.own.region.0, count);
        self.term.grid_mut().cursor.template = template;
    }

    fn reverse_index(&mut self) {
        if self.line() == self.own.region.0 {
            self.insert_lines(self.own.region.0, 1);
        } else {
            self.term.reverse_index();
        }
        self.term.grid_mut().cursor.input_needs_wrap = false;
    }

    fn insert_blank_lines(&mut self, count: usize) {
        self.term.grid_mut().cursor.input_needs_wrap = false;
        if self.scrolls(self.line()) {
            self.insert_lines(self.line(), count);
            self.return_to_start();
        }
    }

    fn delete_lines(&mut self, count: usize) {
        self.term.grid_mut().cursor.input_needs_wrap = false;
        if self.scrolls(self.line()) {
            self.remove_lines(self.line(), count);
            self.return_to_start();
        }
    }

    fn scroll_up(&mut self, count: usize) {
        self.remove_lines(self.own.region.0, count);
    }

    fn clear_line(&mut self, mode: LineClearMode) {
        let from_start = match mode {
            LineClearMode::All => true,
            LineClearMode::Right => self.at_start(),
            LineClearMode::Left => false,
        };
        self.keeping_wrap(|term| {
            let selection = term.selection.take();
            term.clear_line(mode);
            term.selection = selection;
        });
        if from_start {
            self.starts_anew();
        }
    }

    fn clear_screen(&mut self, mode: ClearMode) {
        match mode {
            ClearMode::Below if self.at_start() => self.starts_anew(),
            ClearMode::Above | ClearMode::All => self.set_wrapped(Line(-1), false),
            _ => {}
        }
        match mode {
            // `Term` moves the lines into the history. xterm.js, and Windows'
            // console behind it, clear them where they are.
            ClearMode::All => self.keeping_selection(|term| term.grid_mut().reset_region(..)),
            // The cursor is behind the last character, which stays.
            ClearMode::Below if self.at_end() => {
                let line = self.term.grid().cursor.point.line;
                self.set_wrapped(line, false);
                if line < self.term.bottommost_line() {
                    self.keeping_selection(|term| term.grid_mut().reset_region(line + 1..));
                }
            }
            // `Term` forgets the first line when the cursor is on the second.
            ClearMode::Above => self.keeping_selection(|term| {
                if term.grid().cursor.point.line == 1 {
                    term.grid_mut().reset_region(..Line(1));
                }
                term.clear_screen(ClearMode::Above);
            }),
            // `Term` drops a selection that reaches into the history.
            ClearMode::Saved => self.term.clear_screen(ClearMode::Saved),
            ClearMode::Below => self.keeping_selection(|term| term.clear_screen(ClearMode::Below)),
        }
    }

    fn decaln(&mut self) {
        self.set_wrapped(Line(-1), false);
        let grid = self.term.grid_mut();
        let letter = Cell { c: 'E', ..grid.cursor.template.clone() };
        for line in 0..=grid.bottommost_line().0 {
            grid[Line(line)][..].fill(letter.clone());
        }
        self.term.goto(0, 0);
    }

    fn set_cursor_style(&mut self, style: Option<CursorStyle>) {
        self.term.set_cursor_style(style);
    }
    fn set_cursor_shape(&mut self, shape: CursorShape) {
        self.term.set_cursor_shape(shape);
    }
    fn goto(&mut self, line: i32, column: usize) {
        self.term.goto(line, column);
    }
    fn goto_line(&mut self, line: i32) {
        self.term.goto_line(line);
    }
    fn goto_col(&mut self, column: usize) {
        self.term.goto_col(column);
    }
    fn insert_blank(&mut self, count: usize) {
        self.changing_line(|term| term.insert_blank(count));
    }
    fn move_up(&mut self, count: usize) {
        self.move_lines(-(count.min(9999) as i32));
    }
    fn move_down(&mut self, count: usize) {
        self.move_lines(count.min(9999) as i32);
    }
    fn device_status(&mut self, kind: usize) {
        self.term.device_status(kind);
    }
    fn move_forward(&mut self, count: usize) {
        self.term.move_forward(count);
    }
    fn move_backward(&mut self, count: usize) {
        self.term.move_backward(count);
    }
    fn move_down_and_cr(&mut self, count: usize) {
        self.move_down(count);
        self.term.carriage_return();
    }
    fn move_up_and_cr(&mut self, count: usize) {
        self.move_up(count);
        self.term.carriage_return();
    }
    fn backspace(&mut self) {
        self.term.backspace();
    }
    fn carriage_return(&mut self) {
        self.term.carriage_return();
    }
    fn set_horizontal_tabstop(&mut self) {
        self.term.set_horizontal_tabstop();
    }
    fn erase_chars(&mut self, count: usize) {
        self.changing_line(|term| term.erase_chars(count));
    }
    fn delete_chars(&mut self, count: usize) {
        // With more than there are `Term` clears those before the cursor too.
        let cursor = &self.term.grid().cursor;
        let count = count.min(self.term.columns() - cursor.point.column.0);
        self.changing_line(|term| term.delete_chars(count));
    }
    fn save_cursor_position(&mut self) {
        self.term.save_cursor_position();
    }
    fn restore_cursor_position(&mut self) {
        self.term.restore_cursor_position();
        self.term.grid_mut().cursor.input_needs_wrap = false;
    }
    fn clear_tabs(&mut self, mode: TabulationClearMode) {
        self.term.clear_tabs(mode);
    }
    fn set_mode(&mut self, mode: Mode) {
        self.term.set_mode(mode);
    }
    fn unset_mode(&mut self, mode: Mode) {
        self.term.unset_mode(mode);
    }
    fn report_mode(&mut self, mode: Mode) {
        self.term.report_mode(mode);
    }
    fn set_active_charset(&mut self, index: CharsetIndex) {
        self.term.set_active_charset(index);
    }
    fn configure_charset(&mut self, index: CharsetIndex, charset: StandardCharset) {
        self.term.configure_charset(index, charset);
    }
    fn set_color(&mut self, index: usize, colour: ansi::Rgb) {
        self.term.set_color(index, colour);
    }
    fn reset_color(&mut self, index: usize) {
        self.term.reset_color(index);
    }
}

impl Rules<'_> {
    /// Takes lines out and moves up what is below them, as far as it scrolls.
    /// `Term` would put those at the top of the screen into the history.
    fn remove_lines(&mut self, first: usize, count: usize) {
        let end = self.own.region.1 + 1;
        let count = count.min(end - first);
        self.moving_wraps(first, -(count as isize), |rules| rules.move_up_over(first, count, end));
    }

    fn move_up_over(&mut self, first: usize, count: usize, end: usize) {
        let line = |at: usize| Line(at as i32);
        let grid = self.term.grid_mut();
        let mut spare = Row::new(1);
        for at in first..end - count {
            // Exchanges the two.
            std::mem::swap(&mut spare, &mut grid[line(at)]);
            std::mem::swap(&mut spare, &mut grid[line(at + count)]);
            std::mem::swap(&mut spare, &mut grid[line(at)]);
        }
        grid.reset_region(line(end - count)..line(end));
    }

    /// Moves the cursor up or down, and not out of the lines that scroll when
    /// it is in them, which `Term` leaves out.
    fn move_lines(&mut self, by: i32) {
        let (first, last) = self.own.region;
        let line = self.line();
        let top = if line >= first { first } else { 0 };
        let bottom = if line <= last { last } else { self.term.screen_lines() - 1 };
        let line = (line as i32 + by).clamp(top as i32, bottom as i32);
        let cursor = &mut self.term.grid_mut().cursor;
        cursor.point.line = Line(line);
        cursor.input_needs_wrap = false;
    }

    fn insert_lines(&mut self, first: usize, count: usize) {
        let count = count.min(self.own.region.1 + 1 - first);
        self.moving_wraps(first, count as isize, |rules| {
            rules.keeping_selection(|term| {
                let cursor = std::mem::replace(&mut term.grid_mut().cursor.point.line, Line(first as i32));
                term.insert_blank_lines(count);
                term.grid_mut().cursor.point.line = cursor;
            });
        });
    }

    /// Where the cursor goes when lines were inserted or deleted.
    fn return_to_start(&mut self) {
        let cursor = &mut self.term.grid_mut().cursor;
        cursor.point.column = Column(0);
        cursor.input_needs_wrap = false;
    }
}
