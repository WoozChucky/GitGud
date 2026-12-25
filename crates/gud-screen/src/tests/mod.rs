//! Tests of what cannot be seen from outside. Only those in `console` need a
//! shell.

mod behaviour;
#[cfg(windows)]
mod console;
mod copy;
mod limits;
mod mouse;
mod resize;
mod select;
mod xterm;

use std::sync::Arc;
use std::time::Instant;

use crate::emulator::Emulator;
use crate::threads::Input;
use crate::{Size, Snapshot, Theme, Width};

/// How many bytes come at once: as the parser thread cuts them, and so that
/// each character and each sequence is cut everywhere.
pub(super) const PIECES: [usize; 5] = [512, 1, 2, 3, 7];

/// An emulator that was given `output`.
pub(super) struct Fed {
    pub(super) emulator: Emulator,
    pub(super) input: Arc<Input>,
}

pub(super) fn fed(columns: u16, rows: u16, output: &str) -> Fed {
    let input = Arc::new(Input::default());
    input.open();
    let emulator = Emulator::new(Size { columns, rows }, Theme::default(), Arc::clone(&input));
    let mut fed = Fed { emulator, input };
    fed.feed(output);
    fed
}

impl Fed {
    pub(super) fn feed(&mut self, output: &str) {
        self.feed_bytes(output.as_bytes());
    }

    /// Cut as the parser thread cuts it.
    pub(super) fn feed_bytes(&mut self, output: &[u8]) {
        self.feed_cut(output, 512);
    }

    pub(super) fn feed_cut(&mut self, output: &[u8], piece: usize) {
        output.chunks(piece).for_each(|piece| self.emulator.feed(piece));
    }

    /// What was sent back to the program since the last call.
    pub(super) fn answers(&self) -> String {
        String::from_utf8(self.input.taken()).unwrap()
    }

    pub(super) fn snapshot(&self) -> Snapshot {
        let mut snapshot = Snapshot::default();
        self.emulator.snapshot(&mut snapshot, Instant::now());
        snapshot
    }

    /// The visible rows without blanks at their ends.
    pub(super) fn rows(&self) -> Vec<String> {
        rows(&self.snapshot())
    }

    /// The same with everything above them.
    pub(super) fn all_rows(&mut self) -> Vec<String> {
        use alacritty_terminal::grid::{Dimensions, Scroll};
        let mut all = Vec::new();
        for offset in (0..=self.emulator.term.history_size() as i32).rev() {
            self.emulator.term.scroll_display(Scroll::Bottom);
            self.emulator.term.scroll_display(Scroll::Delta(offset));
            let rows = self.rows();
            all.extend(rows.into_iter().take(if offset > 0 { 1 } else { usize::MAX }));
        }
        all
    }

    /// Row and column.
    pub(super) fn cursor(&self) -> (usize, usize) {
        self.snapshot().cursor.map(|cursor| (cursor.row, cursor.column)).unwrap()
    }
}

pub(super) fn rows(snapshot: &Snapshot) -> Vec<String> {
    let row = |row: &crate::Row| {
        let mut text = String::new();
        for cell in row.cells.iter().filter(|cell| cell.width != Width::Rest) {
            text.push(cell.character);
            text.extend(cell.more.iter().flat_map(|more| &more.marks));
        }
        text.trim_end().to_owned()
    };
    snapshot.rows.iter().map(row).collect()
}
