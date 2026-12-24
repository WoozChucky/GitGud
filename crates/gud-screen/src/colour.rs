//! From what a program asked for to the colour that is drawn.

use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Rgb {
        Rgb { r, g, b }
    }
}

const fn hex(value: u32) -> Rgb {
    let [_, r, g, b] = value.to_be_bytes();
    Rgb { r, g, b }
}

/// The colours a terminal starts with. Programs can change each of them for
/// the terminal they run in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
    /// Black, red, green, yellow, blue, magenta, cyan, white, then the bright
    /// ones in the same order.
    pub ansi: [Rgb; 16],
}

impl Default for Theme {
    /// GitGud's own colours, and xterm.js' for the 16 that it does not set.
    fn default() -> Theme {
        Theme {
            foreground: hex(0xe8eaec),
            background: hex(0x1c1e23),
            cursor: hex(0x45c4b0),
            ansi: [
                hex(0x2e3436),
                hex(0xcc0000),
                hex(0x4e9a06),
                hex(0xc4a000),
                hex(0x3465a4),
                hex(0x75507b),
                hex(0x06989a),
                hex(0xd3d7cf),
                hex(0x555753),
                hex(0xef2929),
                hex(0x8ae234),
                hex(0xfce94f),
                hex(0x729fcf),
                hex(0xad7fa8),
                hex(0x34e2e2),
                hex(0xeeeeec),
            ],
        }
    }
}

const FOREGROUND: usize = NamedColor::Foreground as usize;
const BACKGROUND: usize = NamedColor::Background as usize;
const CURSOR: usize = NamedColor::Cursor as usize;

/// A theme and what programs changed in it.
#[derive(Clone, Copy)]
pub(crate) struct Palette<'a> {
    pub(crate) theme: &'a Theme,
    pub(crate) changed: &'a Colors,
}

impl Palette<'_> {
    /// By the numbers programs use: 0 to 255, then foreground, background
    /// and cursor.
    pub(crate) fn number(&self, number: usize) -> Rgb {
        if number <= CURSOR {
            if let Some(colour) = self.changed[number] {
                return Rgb::new(colour.r, colour.g, colour.b);
            }
        }
        match number {
            0..16 => self.theme.ansi.get(number).copied().unwrap_or(self.theme.foreground),
            16..232 => {
                let step = |by: usize| match (number - 16) / by % 6 {
                    0 => 0,
                    level => (55 + 40 * level) as u8,
                };
                Rgb::new(step(36), step(6), step(1))
            }
            232..=255 => {
                let level = (8 + 10 * (number - 232)) as u8;
                Rgb::new(level, level, level)
            }
            BACKGROUND => self.theme.background,
            CURSOR => self.theme.cursor,
            _ => self.theme.foreground,
        }
    }

    fn get(&self, colour: Color, bold: bool) -> Rgb {
        let number = match colour {
            Color::Spec(colour) => return Rgb::new(colour.r, colour.g, colour.b),
            Color::Indexed(number) => usize::from(number),
            Color::Named(name) => name as usize,
        };
        self.number(if bold && number < 8 { number + 8 } else { number })
    }

    /// The colour of a cell's text and of its background, which is `None`
    /// when it is the terminal's own.
    pub(crate) fn cell(&self, text: Color, back: Color, bold: bool, inverse: bool) -> (Rgb, Option<Rgb>) {
        if inverse {
            // The background becomes the text, and is then brightened as such.
            return (self.get(back, bold), Some(self.get(text, false)));
        }
        let own = back == Color::Named(NamedColor::Background);
        (self.get(text, bold), (!own).then(|| self.get(back, false)))
    }

    pub(crate) fn underline(&self, colour: Color, bold: bool) -> Rgb {
        self.get(colour, bold)
    }

    pub(crate) fn cursor(&self) -> Rgb {
        self.number(CURSOR)
    }

    pub(crate) fn foreground(&self) -> Rgb {
        self.number(FOREGROUND)
    }

    pub(crate) fn background(&self) -> Rgb {
        self.number(BACKGROUND)
    }
}
