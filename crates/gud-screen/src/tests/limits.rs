//! Output that means harm. Each of these has to stay small and quick.

use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::Line;

use super::{fed, Fed};
use crate::Size;

/// Well above what a slow computer needs with a debug build.
const QUICK: Duration = Duration::from_secs(20);

fn marks(fed: &Fed) -> usize {
    let grid = fed.emulator.term.grid();
    let lines = grid.topmost_line().0..=grid.bottommost_line().0;
    lines.flat_map(|line| &grid[Line(line)][..]).filter_map(|cell| cell.zerowidth()).map(<[char]>::len).sum()
}

#[test]
fn a_million_combining_characters() {
    let start = Instant::now();
    let mut fed = fed(80, 24, "a");
    fed.feed(&"\u{301}".repeat(1_000_000));
    assert_eq!(marks(&fed), 16);
    // Also on a wide character and at the end of a line.
    fed.feed("\r\n日");
    fed.feed(&"\u{301}".repeat(100));
    fed.feed("\x1b[80Gx");
    fed.feed(&"\u{301}".repeat(100));
    assert_eq!(marks(&fed), 48);
    assert!(start.elapsed() < QUICK);
}

/// Four bytes for a cell that then takes a hundred: without a limit the
/// history of a wide terminal would take gigabytes.
#[test]
fn marks_and_links_in_every_cell() {
    for cell in ["x\u{301}", "\x1b]8;;https://example.com/%\x07x"] {
        let mut fed = fed(1000, 50, "");
        let row = cell.repeat(1000);
        for turn in 0..700 {
            fed.feed(&row.replace('%', &turn.to_string()));
        }
        let grid = fed.emulator.term.grid();
        let lines = grid.topmost_line().0..=grid.bottommost_line().0;
        let kept = lines.flat_map(|line| &grid[Line(line)][..]).filter(|cell| cell.extra.is_some()).count();
        assert!(kept > 100_000, "ordinary output keeps them: {kept}");
        assert!(kept * 128 <= 100 << 20, "{kept}");
    }
}

/// A snapshot is taken for each picture, on the thread of the interface. It
/// must not copy an address of 4,000 characters for each of 18,000 cells.
#[test]
fn snapshots_of_long_links_share_them() {
    let address = |number: usize| format!("https://example.com/{number:0>3980}");
    let cells = "x".repeat(300);
    for own_link_in_each_row in [false, true] {
        let mut fed = fed(300, 60, "");
        for row in 0..60 {
            if row == 0 || own_link_in_each_row {
                fed.feed(&format!("\x1b]8;id=same;{}\x07", address(row)));
            }
            fed.feed(&cells);
        }
        let first = fed.snapshot();
        let mut again = fed.snapshot();
        fed.emulator.snapshot(&mut again, Instant::now());
        let mut different = Vec::new();
        for (row, same) in first.rows.iter().zip(&again.rows) {
            assert_eq!(same.changed, 1);
            for (cell, same) in row.cells.iter().zip(&same.cells) {
                let (more, same) = (cell.more.as_ref().unwrap(), same.more.as_ref().unwrap());
                let (link, same) = (more.link.as_ref().unwrap(), same.link.as_ref().unwrap());
                assert_eq!(link.address().len(), 4000);
                // The one in the grid, not a copy.
                assert!(std::ptr::eq(link.address(), same.address()));
                if !different.last().is_some_and(|last| std::sync::Arc::ptr_eq(last, more)) {
                    different.push(std::sync::Arc::clone(more));
                }
            }
        }
        assert_eq!(different.len(), if own_link_in_each_row { 60 } else { 1 });
    }
}

/// Announced pictures are kept while the next is drawn. A few bytes each must
/// not make a copy of the whole screen each time.
#[test]
fn pictures_without_end() {
    let start = Instant::now();
    let mut fed = fed(1000, 200, "");
    fed.feed(&"\x1b[?2026h\x1b[?2026l".repeat(200_000));
    assert!(start.elapsed() < QUICK, "{:?}", start.elapsed());
}

/// Output that looks like the console drawing is held back until it is known.
#[test]
fn a_new_size_among_endless_output() {
    let start = Instant::now();
    let size = Size { columns: 1000, rows: 500 };
    let first_cell = "\x1b[?25l\x1b[H";
    for (before, output) in [
        ("", "\x1b[?25l\x1b[H".to_owned() + &"x".repeat(1 << 20)),
        (first_cell, "x".repeat(1 << 20)),
        (first_cell, "\x1b[31m".repeat(1 << 17)),
        (first_cell, "\x1b[K\r\n\x1b[?25l".repeat(1 << 13)),
        (first_cell, "\x1b]8;;".to_owned() + &"\x1b".repeat(1 << 20)),
        ("\x1b[?25l", "\r\n".repeat(1 << 14)),
        ("", "\x1b[?25l".to_owned() + &"\r".repeat(1 << 20)),
        ("", "\x1b[?25l\x1b[8;".repeat(1 << 17)),
        ("", "\x1b[?25l\x1b[H".to_owned() + &"\u{301}".repeat(1 << 19)),
        ("", "\x1b[".to_owned() + &"1;".repeat(1 << 19)),
    ] {
        let mut fed = super::fed(999, 499, &("xx".repeat(999 * 499) + before));
        fed.emulator.ask(size, start);
        fed.feed(&output);
        fed.emulator.go_on(start + crate::resize::LIMIT);
        assert_eq!(fed.emulator.size(), size);
    }
    assert!(start.elapsed() < QUICK, "{:?}", start.elapsed());
}

#[test]
fn repeating_a_character_without_end() {
    let start = Instant::now();
    let mut fed = fed(80, 24, "");
    fed.feed(&"x\x1b[65535b".repeat(4_000));
    assert!(start.elapsed() < QUICK, "{:?}", start.elapsed());
    // Inserting takes longer for each, in proportion to the columns.
    let printed = |start: &str| {
        let mut fed = super::fed(600, 20, start);
        fed.emulator.feed("x\x1b[65535b".as_bytes());
        fed.snapshot().history * 600
    };
    assert!(printed("\x1b[4h") * 5 < printed(""), "{} and {}", printed("\x1b[4h"), printed(""));
    // However narrow it is, all that is typed out arrives.
    let mut narrow = super::fed(2, 2, "\x1b[4h");
    narrow.feed(&"ab".repeat(512));
    assert_eq!(narrow.snapshot().history, 510);
    // What programs do with it works.
    fed.feed("\x1b[2J\x1b[H-\x1b[79b");
    assert_eq!(fed.rows()[0], "-".repeat(80));
}

#[test]
fn strings_without_an_end() {
    let start = Instant::now();
    let mut fed = fed(80, 24, "");
    for begin in ["\x1b]0;", "\x1b]8;;http://", "\x1bP", "\x1b_", "\x1b^", "\x1bX", "\x1b["] {
        fed.feed(begin);
        fed.feed_bytes(&vec![b'1'; 4 << 20]);
        fed.feed("\x1b\\\x18");
    }
    fed.feed("\x1b[2J\x1b[Hstill here");
    assert_eq!(fed.rows()[0], "still here");
    assert!(start.elapsed() < QUICK, "{:?}", start.elapsed());
}

#[test]
fn huge_numbers() {
    let mut fed = fed(80, 24, "text\r\n");
    for letter in "@ABCDEFGHIJKLMPSTXZ`abcdefghilmnqrstu".chars() {
        for numbers in
            ["65535", "99999999999999999999", "65535;65535", "0;0", "?65535", ">65535", "-1", "1:2:3:4"]
        {
            fed.feed(&format!("\x1b[{numbers}{letter}x日"));
        }
    }
    fed.feed(&format!("\x1b[{}mx", "38;5;".repeat(100_000)));
    fed.snapshot();
}

/// Bytes at random, mostly of escape sequences, in a terminal that changes
/// its size meanwhile. Nothing may panic.
#[test]
fn nonsense() {
    const PARTS: &[&str] = &[
        "\x1b[",
        "\x1b]",
        "\x1bP",
        "\x1b",
        "0",
        "1",
        "9",
        ";",
        ":",
        "?",
        ">",
        "!",
        " ",
        "$",
        "\"",
        "#8",
        "(0",
        "h",
        "l",
        "m",
        "J",
        "K",
        "H",
        "r",
        "L",
        "M",
        "P",
        "@",
        "X",
        "S",
        "T",
        "b",
        "g",
        "I",
        "Z",
        "c",
        "7",
        "8",
        "D",
        "E",
        "p",
        "\x1b[?1049h",
        "\x1b[?1049l",
        "\x1b[?47h",
        "\x1b[?47l",
        "\x1b[?6h",
        "\x1b[?2026h",
        "\x1b[3J",
        "\x1b[2J",
        "\x1b[2;5r",
        "\x1b[?7l",
        "\x1b[4h",
        "\r",
        "\n",
        "\t",
        "\x08",
        "\x07",
        "\x1b\\",
        "日",
        "😀",
        "\u{301}",
        "\u{200d}",
        "a",
        "text",
        "8;;http://a",
        "4;1;?",
        "\u{9b}",
        "\u{ad}",
    ];
    let mut seed = 1u32;
    let mut random = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % below
    };
    for _ in 0..60 {
        let mut fed = fed(2 + random(40) as u16, 2 + random(12) as u16, "");
        for _ in 0..60 {
            let mut output = Vec::new();
            for _ in 0..random(60) {
                output.extend(PARTS[random(PARTS.len())].as_bytes());
                if random(20) == 0 {
                    output.push(random(256) as u8);
                }
            }
            fed.feed_bytes(&output);
            use crate::{Select, Size, Spot};
            let at =
                Spot { row: random(20) as i32 - 4, column: random(50) as u16, right_half: random(2) == 0 };
            match random(8) {
                0 => {
                    let size = Size { columns: random(50) as u16, rows: random(15) as u16 };
                    fed.emulator.resize(size.usable());
                }
                1 => drop(fed.emulator.select(Select::Press {
                    at,
                    clicks: random(4) as u8,
                    block: random(4) == 0,
                })),
                2 => drop(fed.emulator.select(Select::Drag { at })),
                3 => drop(fed.emulator.select(Select::MoveCursor { at })),
                4 => drop(fed.emulator.selected_text()),
                5 => drop(
                    fed.emulator.scroll(&mut Default::default(), crate::Scroll::Lines(random(9) as i32 - 4)),
                ),
                6 if random(10) == 0 => fed.emulator.start_over(),
                _ => {}
            }
            fed.snapshot();
        }
    }
}

#[test]
fn questions_without_end_are_not_all_answered() {
    let fed = fed(80, 24, &"\x1b[6n".repeat(100_000));
    let answers = fed.answers();
    assert!(!answers.is_empty() && answers.len() <= crate::threads::ANSWERS);
}
