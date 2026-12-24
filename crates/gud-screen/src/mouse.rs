//! The mouse in programs that use it, and the wheel.

use crate::emulator::Emulator;
use alacritty_terminal::grid::{Dimensions, Scroll as Move};
use alacritty_terminal::term::TermMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Press(Button),
    Release(Button),
    /// With the button that is down, if any.
    Move(Option<Button>),
}

/// The side buttons go back and forward in GitGud's history, never here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

/// Something the mouse did over the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mouse {
    pub action: Action,
    /// The cell, from 0. Outside the text nothing is reported.
    pub column: u16,
    pub row: u16,
    /// The same in pixels.
    pub x: u32,
    pub y: u32,
    pub modifiers: Modifiers,
}

/// Moving what is visible.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scroll {
    /// One event of the wheel or a touchpad. `lines` is positive away from
    /// the user, and can be a fraction. Goes to the program if it uses the
    /// mouse, and as an arrow key if it fills the screen without using it.
    Wheel {
        lines: f32,
        column: u16,
        row: u16,
        x: u32,
        y: u32,
        modifiers: Modifiers,
    },
    /// Up when positive.
    Lines(i32),
    Pages(i32),
    /// So that this many lines are below what is visible, for a scrollbar.
    To(usize),
    Top,
    Bottom,
}

/// Lines to scroll every 50 ms while the mouse selects above or below the
/// text; `outside` is how many pixels it is outside, negative above.
/// The result is for [`Scroll::Lines`].
pub fn drag_scroll(outside: f32) -> i32 {
    if outside == 0.0 || outside.is_nan() {
        return 0;
    }
    let part = outside.clamp(-50.0, 50.0) / 50.0;
    -(part.signum() as i32 + (part * 14.0).round() as i32)
}

/// What a program wants to hear of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tracking {
    Off,
    Presses,
    Clicks,
    Drags,
    Moves,
}

/// How it wants to be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Encoding {
    Default,
    Cells,
    Pixels,
}

/// What is remembered between events.
#[derive(Default)]
pub(crate) struct Pointer {
    /// Buttons whose press the program was told, as bits.
    down: u8,
    /// The last movement it was told, to report each cell once.
    last: Option<Mouse>,
    /// The part of a line the wheel has moved so far.
    wheel: f32,
}

/// The numbers of the wheel's two directions.
const UP: u8 = 64;
const DOWN: u8 = 65;

impl Emulator {
    /// What to send to the program; `None` when the event is not for it.
    pub(crate) fn mouse(&mut self, pointer: &mut Pointer, event: Mouse) -> Option<Vec<u8>> {
        let tracking = self.own.tracking;
        if tracking == Tracking::Off {
            *pointer = Pointer { wheel: pointer.wheel, ..Pointer::default() };
            return None;
        }
        let bit = |button: Button| 1u8 << button as u8;
        match event.action {
            // Shift selects, also in a program that uses the mouse.
            Action::Press(_) if event.modifiers.shift => return None,
            Action::Press(button) => pointer.down |= bit(button),
            Action::Release(button) => {
                if pointer.down & bit(button) == 0 {
                    return None;
                }
                pointer.down &= !bit(button);
            }
            Action::Move(Some(_)) if pointer.down == 0 => return None,
            Action::Move(_) => {}
        }
        let wanted = match event.action {
            Action::Press(_) => true,
            Action::Release(_) => tracking != Tracking::Presses,
            Action::Move(Some(_)) => matches!(tracking, Tracking::Drags | Tracking::Moves),
            Action::Move(None) => tracking == Tracking::Moves,
        };
        if !wanted {
            return Some(Vec::new());
        }
        if matches!(event.action, Action::Move(_))
            && pointer.last.is_some_and(|last| self.same_place(last, event))
        {
            return Some(Vec::new());
        }
        pointer.last = Some(event);
        let button = match event.action {
            Action::Press(button) | Action::Release(button) | Action::Move(Some(button)) => button as u8,
            Action::Move(None) => 3,
        };
        let moved = if matches!(event.action, Action::Move(_)) { 32 } else { 0 };
        let modifiers = if tracking == Tracking::Presses { Modifiers::default() } else { event.modifiers };
        let released = matches!(event.action, Action::Release(_));
        Some(self.report(button | moved, released, modifiers, (event.column, event.row), (event.x, event.y)))
    }

    fn same_place(&self, last: Mouse, now: Mouse) -> bool {
        let place = |event: Mouse| match self.own.encoding {
            Encoding::Pixels => (event.x, event.y),
            _ => (event.column.into(), event.row.into()),
        };
        last.action == now.action && last.modifiers == now.modifiers && place(last) == place(now)
    }

    fn report(&self, button: u8, up: bool, held: Modifiers, cell: (u16, u16), pixel: (u32, u32)) -> Vec<u8> {
        if usize::from(cell.0) >= self.term.columns() || usize::from(cell.1) >= self.term.screen_lines() {
            return Vec::new();
        }
        let held = u8::from(held.shift) * 4 + u8::from(held.alt) * 8 + u8::from(held.ctrl) * 16;
        let (column, row) = (u32::from(cell.0) + 1, u32::from(cell.1) + 1);
        let end = if up { 'm' } else { 'M' };
        match self.own.encoding {
            Encoding::Cells => format!("\x1b[<{};{column};{row}{end}", button | held).into_bytes(),
            Encoding::Pixels => format!("\x1b[<{};{};{}{end}", button | held, pixel.0, pixel.1).into_bytes(),
            Encoding::Default => {
                // It cannot say which button went up, nor a place beyond 223.
                let button = if up { button | 3 } else { button };
                match (u8::try_from(column + 32), u8::try_from(row + 32)) {
                    (Ok(column), Ok(row)) => vec![0x1b, b'[', b'M', (button | held) + 32, column, row],
                    _ => Vec::new(),
                }
            }
        }
    }

    /// Scrolls, or returns what to send to the program.
    pub(crate) fn scroll(&mut self, pointer: &mut Pointer, by: Scroll) -> Vec<u8> {
        let rows = self.term.screen_lines() as i32;
        let far = self.term.history_size() as i32;
        let lines = match by {
            Scroll::Lines(lines) => lines,
            // One line of the last page stays visible.
            Scroll::Pages(pages) => pages.saturating_mul(rows - 1),
            Scroll::Top => far,
            Scroll::Bottom => -far,
            Scroll::To(below) => {
                i32::try_from(below).unwrap_or(far).min(far) - self.term.grid().display_offset() as i32
            }
            Scroll::Wheel { lines, column, row, x, y, modifiers } => {
                let whole = pointer.turn(lines, modifiers);
                if whole == 0 {
                    return Vec::new();
                }
                if !matches!(self.own.tracking, Tracking::Off | Tracking::Presses) {
                    let button = if whole > 0 { UP } else { DOWN };
                    return self.report(button, false, modifiers, (column, row), (x, y));
                }
                if self.mode(TermMode::ALT_SCREEN) {
                    let start = if self.mode(TermMode::APP_CURSOR) { 'O' } else { '[' };
                    return format!("\x1b{start}{}", if whole > 0 { 'A' } else { 'B' }).into_bytes();
                }
                whole
            }
        };
        self.term.scroll_display(Move::Delta(lines.clamp(-far, far)));
        Vec::new()
    }
}

impl Pointer {
    /// The whole lines the wheel has moved with this event.
    fn turn(&mut self, lines: f32, modifiers: Modifiers) -> i32 {
        if !lines.is_finite() || modifiers.shift {
            return 0;
        }
        self.wheel += lines.clamp(-1000.0, 1000.0) * if modifiers.alt { 5.0 } else { 1.0 };
        let whole = self.wheel.trunc();
        self.wheel -= whole;
        whole as i32
    }
}
