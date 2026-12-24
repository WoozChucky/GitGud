//! Other sizes. `tests/shell.rs` does the same with Windows' real console.

use std::time::Instant;

use super::{fed, Fed};
use crate::resize::LIMIT;
use crate::Size;

impl Fed {
    fn resize(&mut self, columns: u16, rows: u16) {
        self.emulator.resize(Size { columns, rows });
    }
}

fn numbered(lines: std::ops::RangeInclusive<u32>) -> String {
    lines.map(|line| format!("line {line}")).collect::<Vec<_>>().join("\r\n")
}

/// The first line on the screen stays the first, which is where Windows'
/// console puts it when it draws everything again.
#[test]
fn the_first_line_stays_the_first() {
    let mut fed = fed(80, 24, &numbered(1..=60));
    let first = fed.rows()[0].clone();
    let everything = numbered(1..=60).replace("\r\n", "\n");
    for (columns, rows) in [(80, 30), (80, 24), (60, 24), (100, 24), (80, 24), (120, 50), (80, 24)] {
        fed.resize(columns, rows);
        assert_eq!(fed.rows()[0], first, "{columns}x{rows}");
        assert_eq!(fed.cursor().0, 23);
        assert_eq!(fed.all_rows().join("\n").trim_end(), everything);
    }
}

#[test]
fn a_smaller_screen_keeps_the_cursor_and_loses_nothing() {
    let mut fed = fed(80, 24, &numbered(1..=60));
    let everything = numbered(1..=60).replace("\r\n", "\n");
    fed.resize(80, 18);
    assert_eq!((fed.rows()[17].as_str(), fed.cursor().0), ("line 60", 17));
    fed.resize(80, 24);
    assert_eq!((fed.rows()[17].as_str(), fed.cursor().0), ("line 60", 17));
    assert_eq!(fed.all_rows().join("\n").trim_end(), everything);
}

#[test]
fn wrapped_lines_are_counted_once() {
    let long = "0123456789".repeat(3);
    let output: Vec<_> = (1..=20).map(|line| format!("{line} {long}")).collect();
    let mut fed = fed(40, 10, &output.join("\r\n"));
    let first = fed.rows()[0].clone();
    for (columns, rows) in [(20, 30), (40, 30), (10, 60), (40, 10)] {
        fed.resize(columns, rows);
        let rows = fed.rows();
        assert!(rows.concat().starts_with(&first), "{columns}: {rows:?}");
        // In one piece again.
        assert_eq!(fed.all_rows().concat().replace(' ', ""), output.concat().replace(' ', ""));
    }
}

/// The console knows nothing of what is above its screen. When the first row
/// is the rest of a line, it is where the console begins to draw.
#[test]
fn a_screen_that_starts_within_a_line_keeps_its_first_row() {
    let line = |number: u32| format!("line {number} {} end", "0123456789".repeat(8));
    let output: Vec<_> = (1..=60).map(line).collect();
    // With how many lines are still in one piece to copy. The one that was
    // cut stays cut unless the part above fills its rows.
    for (sizes, whole) in [
        (&[(80, 30), (80, 25)][..], 60),
        (&[(80, 18), (80, 25), (80, 50)], 60),
        (&[(40, 25)], 60),
        (&[(100, 25), (80, 25)], 59),
        (&[(60, 25), (80, 25)], 59),
    ] {
        let mut fed = fed(80, 25, &output.join("\r\n"));
        fed.feed("\r\n\r\n$");
        assert!(fed.rows()[0].ends_with(" end") && !fed.rows()[0].starts_with("line"));
        for &(columns, rows) in sizes {
            let before = fed.snapshot();
            fed.resize(columns, rows);
            // Unless it had to make room for the cursor.
            if usize::from(rows) >= before.rows.len() && usize::from(columns) >= before.columns {
                assert!(fed.rows()[0].starts_with(&super::rows(&before)[0]), "{columns}x{rows}");
            }
            assert_eq!(fed.all_rows().concat().replace(' ', ""), output.concat().replace(' ', "") + "$");
        }
        fed.emulator.select(crate::Select::All);
        let copied = fed.emulator.selected_text().unwrap();
        let found = copied.lines().filter(|line| output.iter().any(|whole| whole == line)).count();
        assert_eq!(found, whole, "{sizes:?}");
    }
}

#[test]
fn a_program_that_fills_the_screen_keeps_its_picture() {
    let mut fed = fed(80, 24, &numbered(1..=60));
    let shell = fed.rows();
    fed.feed("\x1b[?1049h\x1b[H\x1b[2Jtop\x1b[24;1Hbottom");
    fed.resize(80, 30);
    assert_eq!(fed.rows()[0], "top");
    assert_eq!(fed.rows()[23], "bottom");
    assert!(fed.snapshot().modes.other_screen);
    fed.feed("\x1b[?1049l");
    assert_eq!(fed.rows()[..24], shell);
    assert_eq!(fed.cursor(), (23, 7));
}

/// The console changes the shell's screen once, when the editor ends.
#[test]
fn the_shells_screen_waits_while_a_program_fills_the_other() {
    let everything = numbered(1..=60).replace("\r\n", "\n");
    for (sizes, first) in [
        (&[(80, 12), (80, 24)][..], "line 37"),
        (&[(80, 12), (30, 40)], "line 37"),
        (&[(120, 40), (80, 12)], "line 49"),
        (&[(80, 12)], "line 49"),
    ] {
        // Left as programs do, and also with what they rarely use.
        for (enter, leave) in [("\x1b[?1049h", "\x1b[?1049l"), ("\x1b[?47h", "\x1b[?47l")] {
            let mut fed = fed(80, 24, &numbered(1..=60));
            fed.feed(&format!("{enter}\x1b[H\x1b[2Jeditor"));
            for &(columns, rows) in sizes {
                fed.resize(columns, rows);
                assert_eq!(fed.rows()[0], "editor");
                assert_eq!((fed.snapshot().history, fed.rows().len()), (0, rows.into()));
            }
            fed.feed(leave);
            assert_eq!(fed.rows()[0], first, "{sizes:?}");
            assert_eq!(fed.all_rows().join("\n").trim_end(), everything, "{sizes:?}");
            if enter == "\x1b[?1049h" {
                fed.feed("!");
                assert_eq!(fed.rows()[fed.cursor().0], "line 60!");
            }
        }
    }
    // Nothing of it comes back when the program starts all over.
    let mut fed = fed(80, 24, &numbered(1..=60));
    fed.feed("\x1b[?1049heditor");
    fed.resize(80, 12);
    fed.feed("\x1bcnew");
    assert_eq!((fed.all_rows().join("\n").trim_end(), fed.rows().len()), ("new", 12));
}

/// As the console draws lines, after its own beginning.
fn drawn(lines: &str) -> String {
    format!("\x1b[H{}\x1b[K\x1b[?25h", lines.replace("\r\n", "\x1b[K\r\n"))
}

const SMALL: Size = Size { columns: 80, rows: 24 };
const LARGE: Size = Size { columns: 80, rows: 40 };

/// What comes before the console draws again was meant for the old size.
#[test]
fn the_size_changes_when_the_console_draws() {
    let mut fed = fed(80, 24, &numbered(1..=60));
    assert_eq!(fed.emulator.ask(SMALL, Instant::now()), None);
    assert_eq!(fed.emulator.ask(LARGE, Instant::now()), Some(LARGE));
    fed.feed("\r\nline 61\r\nline 62\x1b[5;1H\x1b[24;8H");
    assert_eq!((fed.rows().len(), fed.rows()[0].as_str()), (24, "line 39"));
    // Two that it is not told yet, and the first is never.
    assert_eq!(fed.emulator.ask(Size { columns: 9, rows: 9 }, Instant::now()), None);
    assert_eq!(fed.emulator.ask(Size { columns: 70, rows: 30 }, Instant::now()), None);
    assert_eq!(fed.emulator.go_on(Instant::now()), None);
    // As recorded while cmd.exe printed: one more line goes up first.
    let screen = drawn(&numbered(40..=62));
    fed.feed(&format!("\x1b[8;40;80t\x1b[?25l\x1b[40;1H\n{screen}"));
    assert_eq!((fed.rows().len(), fed.rows()[0].as_str()), (40, "line 40"));
    assert_eq!(fed.emulator.awaited(), None);
    let now = Instant::now();
    assert_eq!(fed.emulator.go_on(now), Some(Size { columns: 70, rows: 30 }));
    assert_eq!(fed.emulator.awaited(), Some(now + LIMIT));
    // One byte at a time, after others that look like it.
    for byte in format!("\x1b[?25l\x1b[?25l\x1b[5;1H\x1b[?25l\r\x1b[1\x1b[?25l{screen}").chars() {
        assert_eq!(fed.rows().len(), if fed.emulator.awaited().is_some() { 40 } else { 30 });
        fed.feed(byte.encode_utf8(&mut [0; 4]));
    }
    assert_eq!((fed.snapshot().columns, fed.rows().len()), (70, 30));
    assert_eq!(fed.all_rows().join("\n").trim_end(), numbered(1..=62).replace("\r\n", "\n"));
    assert_eq!((fed.emulator.go_on(now), fed.emulator.awaited()), (None, None));
}

/// The line feed before it draws belongs to the size in which it scrolled.
#[test]
fn a_line_feed_before_the_console_draws() {
    let long = "0123456789".repeat(9);
    let mut fed = fed(80, 3, &format!("{long}.1\r\nline 2\r"));
    fed.emulator.ask(Size { columns: 120, rows: 6 }, Instant::now());
    fed.feed(&format!("\x1b[?25l\x1b[6;1H\n{}", drawn("0123456789.1\r\nline 2\r\n")));
    assert_eq!(fed.all_rows().concat(), format!("{long}.1line 2"));
    assert_eq!(fed.rows()[..3], ["0123456789.1", "line 2", ""]);
    // The same behind a wide character, with the blank that did not fit.
    let long = "漢字".repeat(25);
    let mut fed = super::fed(81, 3, &format!("{long}.1\r\nline 2\r"));
    fed.emulator.ask(Size { columns: 120, rows: 6 }, Instant::now());
    let rest = format!("{}.1\r\nline 2\r\n", "漢字".repeat(5));
    fed.feed(&format!("\x1b[?25l\x1b[6;1H\n{}", drawn(&rest)));
    assert_eq!(fed.all_rows().concat(), format!("{long}.1line 2"));
    // One line feed is told, but three rows went, and one of them twice.
    let mut fed = super::fed(80, 6, "same\r\nsame\r\none\r\nsame\r\nlast\r\n");
    fed.emulator.ask(Size { columns: 60, rows: 6 }, Instant::now());
    fed.feed(&format!("\x1b[?25l\n{}", drawn("one\r\nsame\r\nlast\r\nnew\r\n\r\nnewer")));
    assert_eq!(fed.all_rows().join(" "), "same same one same last new  newer");
    // To the row below, which is the last one, and from there.
    let mut fed = super::fed(80, 24, &numbered(1..=60));
    fed.emulator.ask(Size { columns: 80, rows: 25 }, Instant::now());
    fed.feed(&format!("\x1b[?25l\r\n\n{}", drawn(&numbered(38..=60))));
    assert_eq!((fed.rows()[0].as_str(), fed.snapshot().history), ("line 38", 37));
    // Here the screen was not full, and is only with the new size.
    let mut fed = super::fed(80, 40, &numbered(1..=30));
    fed.emulator.ask(SMALL, Instant::now());
    fed.feed(&format!("\x1b[?25l\x1b[24;1H\n{}", drawn(&(numbered(8..=30) + "\r\n"))));
    assert_eq!(fed.all_rows().join("\n").trim_end(), numbered(1..=30).replace("\r\n", "\n"));
}

/// cmd.exe draws what is typed so far again, in rows of the new size, before
/// the console announces that size and draws the screen. As recorded.
#[test]
fn a_half_typed_command_is_drawn_first() {
    let text = "echo abcdefgh a b cdefgh ".to_owned() + &"0123456789 ".repeat(5) + "end";
    let (two, three, full) = (text.clone(), text.repeat(2), text[..78].to_owned());
    // The command, the new size, the row it is drawn in and how much of it.
    for (command, columns, row, part, feed) in [
        (&two, 80, 12, 78, "\r\n"),
        (&two, 60, 12, 58, "\r\n"),
        (&three, 80, 11, 158, "\r\n"),
        (&three, 60, 11, 118, "\r\n"),
        (&three, 120, 12, 118, "\r\n"),
        (&full, 80, 12, 78, "\r\n"),
        (&full, 60, 12, 58, "\r\n"),
        // It fills its row, and the cursor waits below. With other columns the
        // console forgets that row.
        (&full, 120, 0, 0, ""),
    ] {
        for same in [false, true] {
            // Of lines that are all the same the places have to tell.
            let line = |number: usize| if same { "line".into() } else { format!("line {number}") };
            let lines = |from: usize| (from..=70).map(line).collect::<Vec<_>>().join("\r\n") + "\r\n\r\n";
            let mut before = lines(1) + "$ ";
            for (at, character) in command.char_indices() {
                before.push(character);
                if at + 3 == 80 * (at / 80 + 1) && at + 1 < command.len() {
                    // How the console says that a line goes on.
                    before += &format!("\r\n\x1b[39;80H{character}");
                }
            }
            if command == &full {
                before += "\r\n";
            }
            let rows = (command.len() + 2).div_ceil(columns) + usize::from(command == &full && columns == 80);
            let end = if command == &full && columns == 80 { "\r\n" } else { "" };
            let screen = drawn(&(lines(60 + rows) + "$ " + command + end));
            let begin = if part > 0 { format!("\x1b[{row};3H{}", &command[..part]) } else { String::new() };
            let announced = format!("\x1b[8;12;{columns}t");
            let size = Size { columns: columns as u16, rows: 12 };
            // The console does not always say the size.
            for (output, piece) in [
                (&announced, 512),
                (&announced, 1),
                (&announced, 7),
                (&String::new(), 512),
                (&String::new(), 1),
            ] {
                let output = format!("\x1b[?25l{begin}{output}{feed}{screen}");
                let mut fed = fed(80, 40, &before);
                fed.emulator.ask(size, Instant::now());
                fed.feed_cut(output.as_bytes(), piece);
                assert_eq!((fed.emulator.size(), fed.emulator.awaited()), (size, None));
                let all = fed.all_rows();
                let expected = lines(1).replace("\r\n", " ") + "$ " + command;
                let what = format!("{columns} columns, {} typed, same {same}", command.len());
                assert_eq!(all.concat().replace(' ', ""), expected.replace(' ', ""), "{what}");
            }
        }
    }
}

/// On a computer with far too much to do the rest can come late.
#[test]
fn a_half_typed_command_is_waited_for_longer() {
    let now = Instant::now();
    let screen = "\r\n".to_owned() + &drawn(&(numbered(52..=60) + "\r\n$ typed"));
    for late in [false, true] {
        let mut fed = fed(80, 24, &(numbered(1..=60) + "\r\n$ typed"));
        fed.emulator.ask(Size { columns: 80, rows: 10 }, now);
        fed.feed("\x1b[?25l\x1b[10;3Htyped");
        assert_eq!((fed.emulator.go_on(now + LIMIT), fed.rows().len()), (None, 24));
        assert_eq!(fed.emulator.awaited(), Some(now + LIMIT * 2));
        if late {
            // Then the screen is as it was, and nothing is lost.
            fed.emulator.go_on(now + LIMIT * 2);
            let expected = numbered(1..=60).replace("\r\n", "\n") + "\n$ typed";
            assert_eq!((fed.rows().len(), fed.all_rows().join("\n")), (10, expected));
        } else {
            fed.feed(&screen);
            assert_eq!((fed.rows().len(), fed.rows()[0].as_str(), fed.all_rows().len()), (10, "line 52", 61));
        }
    }
}

/// The console now and then forgets the empty row below a full one, in which the
/// cursor waits, also when the columns stay. Recorded: Home was pressed there.
#[test]
fn the_row_below_a_full_one_may_be_gone() {
    let full = "$ ".to_owned() + &"0123456789".repeat(8)[2..];
    let lines = |from: usize| numbered(from as u32..=70) + "\r\n";
    for (rows, first, end) in [(20, 52, ""), (20, 53, "\r\n"), (50, 33, ""), (50, 33, "\r\n")] {
        for columns in [80, 100] {
            let mut fed = fed(80, 40, &(lines(1) + &full + "\r\n"));
            fed.emulator.ask(Size { columns, rows }, Instant::now());
            let screen = drawn(&(lines(first) + &full + end));
            fed.feed(&format!("\x1b[?25l\x1b[8;{rows};{columns}t{screen}"));
            let expected = (lines(1) + &full).replace("\r\n", "\n");
            assert_eq!(fed.all_rows().join("\n").trim_end(), expected, "{columns}x{rows}, {end:?}");
        }
    }
    // Where all lines are the same, only the places tell.
    for (rows, first, end) in [(20, 53, "\r\n"), (50, 33, "\r\n")] {
        let same = |from: usize| (from..=70).map(|_| full.clone() + "\r\n").collect::<String>();
        let mut fed = fed(80, 40, &(same(1) + &full + "\r\n"));
        fed.emulator.ask(Size { columns: 80, rows }, Instant::now());
        fed.feed(&format!("\x1b[?25l\x1b[H{}{full}{end}\x1b[K\x1b[?25h", same(first)));
        assert_eq!(fed.all_rows().iter().filter(|row| **row == full).count(), 71, "{rows}");
    }
}

/// The console does not say again which style is in use.
#[test]
fn a_half_typed_command_leaves_its_style() {
    for rest in
        ["\x1b[8;10;80t\r\n\x1b[Hline 51\r\n", "\r\n\x1b[Hline 51\r\n", "\x1b[8;10;80t\x1b[1;1Hline 51"]
    {
        let mut fed = fed(80, 24, &(numbered(1..=60) + "\r\n$ typed"));
        fed.emulator.ask(Size { columns: 80, rows: 10 }, Instant::now());
        fed.feed(&format!("\x1b[?25l\x1b[10;3H\x1b[32mtyped{rest}\x1b[?25h"));
        let first = fed.snapshot().rows[0].cells[0].clone();
        assert_eq!((fed.rows().len(), first.character), (10, 'l'), "{rest:?}");
        assert_ne!(first.foreground, crate::Theme::default().foreground, "{rest:?}");
    }
}

/// Output that only looks like that stays, also what the console no longer has
/// on its screen.
#[test]
fn what_a_program_prints_is_no_half_typed_command() {
    let more = numbered(61..=90);
    for (sent, output) in [
        (numbered(1..=60), format!("\x1b[24;1Hline 60\r\n{more}")),
        (numbered(1..=60) + "\r\n", format!("\x1b[24;1H{more}")),
        (numbered(1..=60) + "\r\n", "\x1b[24;1Hline 61".into()),
        // One line of 30 rows.
        (numbered(1..=60) + "\r\n", format!("\x1b[24;1H{}", more.replace("\r\n", &"-".repeat(75)))),
        // The last line is the one with the cursor.
        (numbered(1..=60), format!("\x1b[24;1Hline 60\r\n{more}\r\nline 60")),
    ] {
        for announced in ["\x1b[8;10;80t", ""] {
            let mut same = fed(80, 24, &sent);
            same.feed(&output);
            let rows = same.rows();
            let mut fed = fed(80, 24, &sent);
            let size = Size { columns: 80, rows: 10 };
            fed.emulator.ask(size, Instant::now());
            fed.feed(&format!(
                "\x1b[?25l{output}{announced}{}",
                drawn(&rows[14..].join(if rows[20].len() == 80 { "" } else { "\r\n" }))
            ));
            assert_eq!(fed.emulator.size(), size);
            assert_eq!(fed.all_rows(), same.all_rows(), "{output:?}");
        }
    }
}

/// 60 lines and a shell that waits with a command, on a screen that gets fewer
/// rows.
fn half_typed(rows: u16) -> Fed {
    let mut fed = fed(80, 24, &(numbered(1..=60) + "\r\n$ typed"));
    fed.emulator.ask(Size { columns: 80, rows }, Instant::now());
    fed
}

/// An empty text is part of every line, but erasing is no drawing.
#[test]
fn erasing_is_no_half_typed_command() {
    for erase in ["\x1b[K", "\x1b[J", "\x1b[2X", "\x1b[2C\x1b[K"] {
        let output = format!("\x1b[?25l\x1b[5;1H{erase}");
        let (mut fed, mut same) = (half_typed(10), super::fed(80, 24, &(numbered(1..=60) + "\r\n$ typed")));
        fed.feed(&output);
        fed.emulator.go_on(Instant::now() + LIMIT * 2);
        same.feed(&output);
        same.resize(80, 10);
        assert_eq!(fed.all_rows(), same.all_rows(), "{erase:?}");
        assert!(!same.all_rows().contains(&"line 42".into()));
    }
}

/// With few rows, what a program printed has soon left the screen.
#[test]
fn output_that_scrolls_away_is_no_half_typed_command() {
    for text in ["result", ""] {
        let mut fed = fed(80, 24, &(numbered(1..=60) + "\r\n$ "));
        fed.emulator.ask(Size { columns: 80, rows: 4 }, Instant::now());
        fed.feed(&format!("\x1b[?25l\x1b[24;1H\r\n{text}\r\n\r\n\r\n\r\n$ "));
        fed.feed(&drawn("\r\n\r\n\r\n$ "));
        let expected = numbered(1..=60).replace("\r\n", "\n") + &format!("\n$\n{text}\n\n\n\n$");
        assert_eq!((fed.rows().len(), fed.all_rows().join("\n")), (4, expected));
    }
}

/// Neither is lost when the console draws, which shows no trace of them.
#[test]
fn modes_and_questions_are_no_half_typed_command() {
    let screen = "\r\n".to_owned() + &drawn(&(numbered(52..=60) + "\r\n$ typed"));
    let after = |sequence: &str| {
        let mut fed = half_typed(10);
        fed.emulator.parse(b"\x1b[?2004h\x1b[?1h");
        fed.feed(&format!("\x1b[?25l\x1b[24;8Hd{sequence}{screen}"));
        assert_eq!(fed.rows().len(), 10, "{sequence:?}");
        fed
    };
    let modes = |sequence| {
        let mode = after(sequence).snapshot().modes;
        (mode.bracketed_paste, mode.application_cursor)
    };
    assert_eq!(modes("\x1b[K"), (true, true));
    assert_eq!(modes("\x1b[?2004l"), (false, true));
    assert_eq!(modes("\x1b[?1l"), (true, false));
    assert_eq!(after("\x1b[6n").answers(), "\x1b[24;9R");
    assert!(!after("\x1b[3J").all_rows().contains(&"line 1".into()));
}

/// The console draws what it drew before only if it draws at all. If not, what
/// was taken for a command is shown, where the new size has it.
#[test]
fn a_half_typed_command_that_is_none_is_not_lost() {
    for end in ["", "\x1b[8;10;80t\x1b[?25h", "\x1b[8;10;80t\x1b[?25l"] {
        let mut fed = half_typed(10);
        fed.feed(&format!("\x1b[?25l\x1b[5;3Hty{end}"));
        fed.emulator.go_on(Instant::now() + LIMIT * 2);
        let expected = numbered(1..=60).replace("\r\n", "\n").replace("line 56", "lity 56") + "\n$ typed";
        assert_eq!((fed.rows().len(), fed.all_rows().join("\n")), (10, expected), "{end:?}");
        assert_eq!(fed.emulator.term.grid().cursor.point.column.0, 4);
    }
}

/// Without a prompt it starts in the first column, and with few rows its
/// beginning is above the screen.
#[test]
fn a_half_typed_command_can_start_anywhere() {
    let long = "0123456789".repeat(20);
    for (command, rows, begin, screen) in [
        ("typed", 10, "\x1b[10;1Htyped", numbered(52..=60) + "\r\ntyped"),
        (&*long, 2, &*format!("\x1b[1;1H{long}"), long[80..].into()),
    ] {
        let mut fed = fed(80, 24, &(numbered(1..=60) + "\r\n" + command));
        fed.emulator.ask(Size { columns: 80, rows }, Instant::now());
        fed.feed(&format!("\x1b[?25l{begin}\r\n{}", drawn(&screen)));
        assert_eq!(fed.rows().len(), usize::from(rows));
        assert_eq!(fed.all_rows().concat(), numbered(1..=60).replace("\r\n", "") + command);
    }
}

/// A row is also full with a wide character at its end, or with the blank
/// where none fitted any more.
#[test]
fn a_half_typed_command_can_end_with_a_wide_character() {
    for columns in [80, 81] {
        let command = "$ ".to_owned() + &"漢".repeat(39);
        let lines = |from: u32| numbered(from..=70) + "\r\n";
        // The one that did not fit was deleted again.
        let end = if columns == 80 { "\r\n" } else { "漢\x1b[1G\x1b[K" };
        let mut fed = fed(columns, 40, &(lines(1) + &command + end));
        fed.emulator.ask(Size { columns: 100, rows: 10 }, Instant::now());
        fed.feed(&format!("\x1b[?25l\x1b[10;3H{}\r\n{}", &command[2..], drawn(&(lines(62) + &command))));
        let expected = (lines(1) + &command).replace("\r\n", "\n");
        assert_eq!((fed.rows().len(), fed.all_rows().join("\n").trim_end()), (10, &*expected), "{columns}");
    }
}

/// A style behind what turned out to be output is in use when it draws.
#[test]
fn a_style_behind_other_output_stays() {
    let mut fed = half_typed(10);
    fed.feed("\x1b[?25l\x1b[24;1Hother\x1b[32m\r\n\x1b[Hline 51\x1b[?25h");
    let first = fed.snapshot().rows[0].cells[0].clone();
    assert_eq!((fed.rows().len(), first.character), (10, 'l'));
    assert_ne!(first.foreground, crate::Theme::default().foreground);
}

/// The console tells of one line feed at most, however much it has printed
/// since the last bytes it sent. What it draws tells the rest.
#[test]
fn more_went_up_than_the_console_tells() {
    let paragraphs =
        |range: std::ops::RangeInclusive<u32>| range.map(|n| format!("line {n}\r\n\r\n")).collect::<String>();
    for (sent, begin, screen, expected) in [
        // Every other line is empty, and the console begins with one.
        (
            paragraphs(1..=9),
            "\x1b[?25l\x1b[20;1H\n",
            "\r\n".to_owned() + &paragraphs(7..=12),
            paragraphs(1..=12),
        ),
        // It has gone past all that it has sent.
        (
            paragraphs(1..=9),
            "\x1b[?25l\x1b[20;1H\n",
            "\r\n".to_owned() + &paragraphs(11..=14),
            paragraphs(1..=9) + &paragraphs(11..=14),
        ),
        // The program lets only some of the lines scroll.
        (
            numbered(1..=10) + "\x1b[2;4r\x1b[4;1H\r\nline 11",
            "\x1b[?25l",
            ["line 1", "line 3", "line 4", "line 11"].join("\r\n") + "\r\n" + &numbered(5..=10),
            ["line 1", "line 3", "line 4", "line 11"].join("\r\n") + "\r\n" + &numbered(5..=10),
        ),
        // It leaves out a character of the first line.
        (
            numbered(1..=20),
            "\x1b[?25l",
            "lin 15\r\n".to_owned() + &numbered(16..=22),
            numbered(1..=14) + "\r\nlin 15\r\n" + &numbered(16..=22),
        ),
    ] {
        let mut fed = fed(80, 10, &sent);
        fed.emulator.ask(Size { columns: 80, rows: 20 }, Instant::now());
        fed.feed(&(begin.to_owned() + &drawn(&screen)));
        assert_eq!(fed.all_rows().join("\r\n").trim_end(), expected.trim_end());
    }
}

/// What the console sends for a new size starts in many ways, all of them
/// recorded: with the cursor hidden or not, in the first cell or not, with a
/// colour in the first line or not.
#[test]
fn the_console_draws_with_the_cursor_anywhere() {
    let lines = numbered(1..=60);
    let screen = numbered(37..=60).replace("\r\n", "\x1b[K\r\n") + &"\x1b[K\r\n".repeat(16) + "\x1b[K";
    let red = "\x1b[31mline\x1b[m 37".to_owned() + &screen["line 37".len()..];
    let link = "\x1b]8;;https://a.b/c\x1b\\line 37\x1b]8;;\x1b\\".to_owned() + &screen["line 37".len()..];
    let empty = "\x1b[K\r\n".repeat(39) + "\x1b[K";
    let (hidden, announced) = ("\x1b[?25l", "\x1b[8;40;80t");
    for (before, begin, screen) in [
        (format!("{lines}{hidden}"), "\x1b[H".into(), &screen),
        (format!("{lines}{hidden}"), format!("{announced}\x1b[H"), &screen),
        (
            format!("{lines}{hidden}\x1b[40C"),
            format!("{announced}\x1b[31m\x1b[H"),
            &red["\x1b[31m".len()..].into(),
        ),
        (lines.clone(), format!("{hidden}{announced}\x1b[31m\x1b[H"), &red["\x1b[31m".len()..].into()),
        (
            lines.clone(),
            format!("{announced}{hidden}\x1b[31m\x1b[1m\x1b[22m\x1b[H"),
            &red["\x1b[31m".len()..].into(),
        ),
        (format!("{lines}\x1b[H"), hidden.into(), &screen),
        (format!("{lines}\x1b[H"), hidden.into(), &red),
        (format!("{lines}\x1b[H"), hidden.into(), &link),
        (format!("{lines}\x1b[H"), format!("{hidden}{announced}"), &screen),
        (format!("{lines}{hidden}\x1b[H"), String::new(), &screen),
        (format!("{lines}{hidden}\x1b[H"), "\x1b[H".into(), &screen),
        (format!("{lines}{hidden}\x1b[H"), announced.into(), &link),
        // A shell that has only just started.
        (String::new(), format!("\x1b[?9001h{hidden}\x1b[m"), &empty),
        (hidden.into(), String::new(), &empty),
    ] {
        for piece in [512, 1] {
            let mut fed = fed(80, 24, &before);
            fed.emulator.ask(LARGE, Instant::now());
            fed.feed_cut((begin.clone() + screen).as_bytes(), piece);
            let what = format!("{:?}, {begin:?}, {screen:?}", &before[before.len().saturating_sub(20)..]);
            assert_eq!((fed.rows().len(), fed.emulator.awaited()), (40, None), "{what}");
            let expected = if screen == &empty { String::new() } else { lines.replace("\r\n", "\n") };
            assert_eq!(fed.all_rows().join("\n").trim_end(), expected, "{what}");
            let first = fed.snapshot().rows[0].cells[0].clone();
            assert_eq!(first.foreground != crate::Theme::default().foreground, screen.contains("\x1b[m"));
            assert_eq!(first.more.is_some(), screen.contains("https"), "{what}");
        }
    }
}

/// What a program prints can look a little like it.
#[test]
fn the_size_waits_while_a_program_prints() {
    for (before, output) in [
        ("\x1b[?25l", "one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\nseven\r\neight\r\nnine"),
        ("", "\x1b[?25lone\r\ntwo\x1b[K\r\nthree\x1b[?25h"),
        ("\x1b[?25l", "\x1b[31mone\x1b[m\r\n\x1b[5;5Htwo\x1b[8;9;9tthree"),
        ("\x1b[?25l", "\r\n\r\n\x1b[31m\r\n\x1b[Kone\r\n"),
        ("\x1b[?25lone", "\r\ntwo\r\n\r\n\x1b[40C\rthree\r\n"),
        ("one", "\x1b[8;30;80t\x1b[Hthree\r\n"),
        ("one", "\x1b[?25l\x1b[24;1Hone\x1b[?25h"),
        ("one", "\x1b[?25l\x1b[1;1Hone\x1b[5;5Htwo\x1b]0;three\x07"),
    ] {
        for piece in [512, 1] {
            let now = Instant::now();
            let (mut fed, mut same) = (fed(80, 24, before), super::fed(80, 24, before));
            fed.emulator.ask(LARGE, now);
            fed.feed_cut(output.as_bytes(), piece);
            assert_eq!(fed.rows().len(), 24, "{output:?}");
            fed.emulator.go_on(now + LIMIT);
            assert_eq!(fed.rows().len(), 40);
            // Nothing of it is lost.
            same.feed(output);
            assert_eq!(fed.rows()[..24], same.rows(), "{output:?}");
            assert_eq!(fed.snapshot().cursor.is_some(), same.snapshot().cursor.is_some());
        }
    }
}

/// The console has said for which size it goes on, but draws nothing that
/// looks as recorded.
#[test]
fn the_size_changes_when_the_console_announces_it() {
    let mut fed = fed(80, 24, "text");
    fed.emulator.ask(LARGE, Instant::now());
    fed.feed("\x1b[8;40;80t\x1b[40;1Hlast");
    assert_eq!((fed.rows().len(), fed.rows()[39].as_str()), (40, "last"));
    assert_eq!(fed.emulator.awaited(), None);
}

/// Nothing on the other screen has to be kept, so it does not wait.
#[test]
fn the_other_screen_changes_at_once() {
    let mut fed = fed(80, 24, &(numbered(1..=60) + "\x1b[?1049h\x1b[H\x1b[2Jtop"));
    let now = Instant::now();
    for size in [LARGE, SMALL, LARGE] {
        assert_eq!(fed.emulator.ask(size, now), Some(size));
        assert_eq!((fed.emulator.size(), fed.emulator.awaited()), (size, None));
    }
    assert_eq!((fed.emulator.ask(LARGE, now), fed.emulator.go_on(now)), (None, None));
    fed.feed("\x1b[?1049l");
    // Asked for before the program came, also together with others.
    fed.emulator.ask(SMALL, now);
    fed.emulator.ask(LARGE, now);
    fed.feed("\r\nline 61\x1b[?25l\x1b[?1049h\x1b[Hnew");
    assert_eq!((fed.emulator.size(), fed.emulator.awaited()), (SMALL, None));
    // One that is asked for now is newer than the one that waited.
    assert_eq!(fed.emulator.ask(Size { columns: 90, rows: 30 }, now), Some(Size { columns: 90, rows: 30 }));
    assert_eq!((fed.emulator.go_on(now), fed.rows()[0].as_str()), (None, "new"));
    fed.feed("\x1b[?1049l");
    assert_eq!(fed.all_rows().join("\n").trim_end(), numbered(1..=61).replace("\r\n", "\n"));
}

/// The console leaves a hidden cursor anywhere, and keeps its first line.
#[test]
fn a_hidden_cursor_below_the_text_moves_nothing_up() {
    let screen = |rows: usize, first: u32| {
        let lines = numbered(first..=60).replace("\r\n", "\x1b[K\r\n");
        "\x1b[H".to_owned() + &lines + &"\x1b[K\r\n".repeat(rows + first as usize - 61) + "\x1b[K\x1b[40C"
    };
    let mut fed = fed(80, 24, &(numbered(1..=60) + "\x1b[?25l"));
    for (rows, first) in [(40, 37), (24, 37), (12, 49), (30, 49)] {
        fed.emulator.ask(Size { columns: 80, rows }, Instant::now());
        fed.feed(&screen(rows.into(), first));
        assert_eq!((fed.rows().len(), fed.rows()[0].clone()), (rows.into(), format!("line {first}")));
        assert_eq!(fed.all_rows().join("\n").trim_end(), numbered(1..=60).replace("\r\n", "\n"));
    }
}

#[test]
fn a_console_that_does_not_draw_is_not_waited_for() {
    let mut fed = fed(80, 24, "text");
    let now = Instant::now();
    fed.emulator.ask(LARGE, now);
    fed.emulator.ask(SMALL, now);
    assert_eq!((fed.emulator.go_on(now), fed.rows().len()), (None, 24));
    // Nothing that was held back is lost.
    fed.feed("\x1b[?25l\x1b[5;");
    assert!(fed.snapshot().cursor.is_some());
    assert_eq!((fed.emulator.go_on(now + LIMIT), fed.rows().len()), (Some(SMALL), 40));
    fed.feed("5H");
    assert_eq!(fed.emulator.term.grid().cursor.point.column.0, 4);
    assert!(fed.snapshot().cursor.is_none());
    assert_eq!((fed.emulator.go_on(now + LIMIT * 2), fed.rows().len()), (None, 24));
    // There is none any more, or the terminal was given up.
    fed.emulator.ask(LARGE, now);
    assert_eq!(fed.emulator.blank().size(), LARGE);
    fed.emulator.settle();
    assert_eq!((fed.rows().len(), fed.emulator.awaited()), (40, None));
    // Back again before the console was told.
    fed.emulator.ask(SMALL, now);
    fed.emulator.ask(LARGE, now);
    fed.emulator.ask(SMALL, now);
    assert_eq!((fed.emulator.go_on(now + LIMIT), fed.emulator.awaited()), (None, None));
}

#[test]
fn the_selection_goes_when_the_rows_change() {
    use crate::Select;
    let mut fed = fed(80, 24, "text");
    fed.emulator.select(Select::All);
    fed.resize(80, 24);
    assert!(fed.emulator.selected_text().is_some());
    fed.resize(80, 25);
    assert!(fed.emulator.selected_text().is_none());
}

#[test]
fn every_size_is_survived() {
    let mut fed = fed(80, 24, &format!("{}\r\n日本語日本語日本語", numbered(1..=60)));
    let mut seed = 7u32;
    for turn in 0..600 {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let size = Size { columns: (seed >> 16) as u16 % 130, rows: (seed >> 24) as u16 % 60 }.usable();
        if turn % 3 == 0 {
            fed.emulator.ask(size, Instant::now());
            let typed = if turn % 2 == 0 { "\n\n" } else { "\x1b[7;3H日本\x1b[m語\r\n" };
            fed.feed(&format!("before\r\n\x1b[?25l{typed}\x1b[H\x1b[?25h"));
        } else {
            fed.emulator.resize(size);
        }
        match turn % 5 {
            0 => fed.feed("\x1b[?1049h日本\x1b[5;9r"),
            2 => fed.feed("\x1b[?1049l\r\nmore 😀"),
            _ => fed.feed("\x1b[99;99Hx日\x1b7\x1b[2;2H\x1b8"),
        }
        let snapshot = fed.snapshot();
        assert_eq!((snapshot.columns, snapshot.rows.len()), (size.columns.into(), size.rows.into()));
    }
}
