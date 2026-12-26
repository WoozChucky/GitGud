//! What programs get to see and to change.

use std::time::{Duration, Instant};

use super::{fed, rows};
use crate::{Rgb, Shape, Snapshot, Underline, Width};

const RED: Rgb = Rgb::new(0xcc, 0, 0);
const BRIGHT_RED: Rgb = Rgb::new(0xef, 0x29, 0x29);
const FOREGROUND: Rgb = Rgb::new(0xe8, 0xea, 0xec);
const BACKGROUND: Rgb = Rgb::new(0x1c, 0x1e, 0x23);

#[test]
fn the_clipboard_is_out_of_reach() {
    let fed = fed(20, 3, "\x1b]52;c;aGVsbG8=\x07\x1b]52;c;?\x07\x1b]52;p;?\x1b\\text");
    assert_eq!(fed.answers(), "");
    assert_eq!(fed.rows()[0], "text");
}

#[test]
fn questions_are_answered_as_xterm_does() {
    for (question, answer) in [
        ("\x1b[c", "\x1b[?1;2c"),
        ("\x1b[>c", "\x1b[>0;276;0c"),
        ("\x1b[=c", ""),
        ("\x1b[5n", "\x1b[0n"),
        ("\x1b[2;3H\x1b[6n", "\x1b[2;3R"),
        ("\x1b[14t\x1b[18t\x1b[21t", ""),
        ("\x1b]10;?\x07", "\x1b]10;rgb:e8e8/eaea/ecec\x1b\\"),
        ("\x1b]11;?\x1b\\", "\x1b]11;rgb:1c1c/1e1e/2323\x1b\\"),
        ("\x1b]12;?\x07", "\x1b]12;rgb:4545/c4c4/b0b0\x1b\\"),
        ("\x1b]4;1;?\x07", "\x1b]4;1;rgb:cccc/0000/0000\x1b\\"),
        ("\x1b]4;1;#010203\x07\x1b]4;1;?\x07", "\x1b]4;1;rgb:0101/0202/0303\x1b\\"),
        ("\x1b[?2026$p", "\x1b[?2026;2$y"),
        ("\x1b[?2026h\x1b[?2026$p", "\x1b[?2026;1$y"),
        ("\x1b[?1002h\x1b[?1002$p\x1b[?1000$p", "\x1b[?1002;1$y\x1b[?1000;2$y"),
        ("\x1b[?1h\x1b[?1$p", "\x1b[?1;1$y"),
        ("\x1b[?u", ""),
    ] {
        assert_eq!(fed(20, 5, question).answers(), answer, "{question:?}");
    }
}

#[test]
fn colours_are_worked_out() {
    let fed = fed(
        20,
        2,
        "a\x1b[31mb\x1b[1mc\x1b[7md\x1b[0;7me\x1b[0;48;5;196mf\x1b[0;38;2;1;2;3mg\x1b[0;1;38;5;1mh\x1b[0;41mi\x1b[0;38;5;240mj",
    );
    let cells = fed.snapshot().rows[0].cells.clone();
    let colours: Vec<_> = cells.iter().take(10).map(|cell| (cell.foreground, cell.background)).collect();
    assert_eq!(
        colours,
        [
            (FOREGROUND, None),
            (RED, None),
            (BRIGHT_RED, None),
            (BACKGROUND, Some(RED)),
            (BACKGROUND, Some(FOREGROUND)),
            (FOREGROUND, Some(Rgb::new(255, 0, 0))),
            (Rgb::new(1, 2, 3), None),
            (BRIGHT_RED, None),
            (FOREGROUND, Some(RED)),
            (Rgb::new(88, 88, 88), None),
        ]
    );
}

#[test]
fn programs_change_colours_until_they_take_them_back() {
    let mut fed = fed(10, 2, "\x1b]4;1;#0a0b0c\x07\x1b]11;#102030\x07\x1b]12;#111111\x07\x1b[31mx");
    let snapshot = fed.snapshot();
    assert_eq!(snapshot.rows[0].cells[0].foreground, Rgb::new(10, 11, 12));
    assert_eq!(snapshot.background, Some(Rgb::new(16, 32, 48)));
    assert_eq!(snapshot.cursor.unwrap().colour, Rgb::new(17, 17, 17));
    fed.feed("\x1b]104\x07\x1b]111\x07\x1b]112\x07");
    let snapshot = fed.snapshot();
    assert_eq!(snapshot.rows[0].cells[0].foreground, RED);
    assert_eq!(snapshot.background, Some(BACKGROUND));
}

#[test]
fn attributes() {
    let fed = fed(
        20,
        2,
        "\x1b[2ma\x1b[0;3mb\x1b[0;8mc\x1b[0;9md\x1b[0;4me\x1b[0;21mf\x1b[4:3mg\x1b[4:4mh\x1b[4:5mi\x1b[4:0mj\x1b[4;58;5;1mk",
    );
    let snapshot = fed.snapshot();
    let at = |column: usize| snapshot.rows[0].cells[column].attributes;
    assert!(at(0).dim && at(1).italic && at(2).hidden && at(3).struck);
    let lines: Vec<_> = (4..10).map(|column| at(column).underline).collect();
    use Underline::*;
    assert_eq!(lines, [Single, Double, Wavy, Dotted, Dashed, None]);
    assert_eq!(snapshot.rows[0].cells[10].more.as_ref().unwrap().underline, Some(RED));
}

#[test]
fn only_web_addresses_become_links() {
    let link = |address: &str| {
        let fed = fed(20, 2, &format!("\x1b]8;;{address}\x07x\x1b]8;;\x07y"));
        let snapshot = fed.snapshot();
        assert!(snapshot.rows[0].cells[1].more.is_none());
        snapshot.rows[0].cells[0]
            .more
            .as_ref()
            .and_then(|more| more.link.clone())
            .map(|link| link.address().to_owned())
    };
    for address in ["https://example.com/a?b=1;c", "HTTP://example.com"] {
        assert_eq!(link(address).as_deref(), Some(address));
    }
    let long = format!("https://example.com/{}", "x".repeat(5000));
    for address in
        ["file:///C:/Windows/System32/calc.exe", "javascript:alert(1)", "ms-word:x", "https:/a", &long]
    {
        assert_eq!(link(address), None, "{address:.40}");
    }
}

#[test]
fn wide_characters_and_marks() {
    let fed = fed(10, 2, "日e\u{301}😀x\x1b[1;2H");
    let snapshot = fed.snapshot();
    let row = &snapshot.rows[0].cells;
    let widths: Vec<_> = row.iter().take(6).map(|cell| cell.width).collect();
    assert_eq!(widths, [Width::Two, Width::Rest, Width::One, Width::Two, Width::Rest, Width::One]);
    assert_eq!(row[2].more.as_ref().unwrap().marks, ['\u{301}']);
    let cursor = snapshot.cursor.unwrap();
    assert_eq!((cursor.column, cursor.wide), (0, true));
}

#[test]
fn the_cursor_takes_the_shape_asked_for() {
    for (style, shape, blinking) in [
        ("", Shape::Block, true),
        ("\x1b[2 q", Shape::Block, false),
        ("\x1b[3 q", Shape::Underline, true),
        ("\x1b[4 q", Shape::Underline, false),
        ("\x1b[5 q", Shape::Bar, true),
        ("\x1b[6 q", Shape::Bar, false),
        ("\x1b[6 q\x1b[0 q", Shape::Block, true),
    ] {
        let cursor = fed(5, 2, style).snapshot().cursor.unwrap();
        assert_eq!((cursor.shape, cursor.blinking), (shape, blinking), "{style:?}");
    }
    assert!(fed(5, 2, "\x1b[?25l").snapshot().cursor.is_none());
}

#[test]
fn programs_that_fill_the_screen_leave_it_as_it_was() {
    for (enter, leave) in [("1049", "1049"), ("1047", "1047"), ("47", "47")] {
        let mut fed = fed(10, 3, "one\r\ntwo");
        fed.feed(&format!("\x1b[?{enter}h\x1b[H\x1b[2Jeditor"));
        assert_eq!(fed.rows(), ["editor", "", ""]);
        assert!(fed.snapshot().modes.other_screen);
        fed.feed(&format!("\x1b[?{leave}l"));
        assert_eq!(fed.rows(), ["one", "two", ""], "{enter}");
        assert_eq!(fed.snapshot().history, 0);
        // Only 1049 also puts the cursor back.
        assert_eq!(fed.cursor(), if enter == "1049" { (1, 3) } else { (0, 6) });
    }
}

#[test]
fn clearing_the_screen_adds_nothing_to_the_history() {
    let fed = fed(10, 3, "one\r\ntwo\r\nthree\x1b[2J");
    assert_eq!(fed.rows(), ["", "", ""]);
    assert_eq!(fed.snapshot().history, 0);
    assert_eq!(fed.cursor(), (2, 5));
}

#[test]
fn a_picture_is_shown_when_it_is_finished() {
    let mut fed = fed(10, 2, "old");
    let start = Instant::now();
    let mut seen = Snapshot::default();
    fed.emulator.snapshot(&mut seen, start);
    fed.feed("\x1b[?2026h\x1b[H\x1b[2Jhalf");
    fed.emulator.snapshot(&mut seen, start + Duration::from_millis(10));
    assert_eq!(rows(&seen), ["old", ""]);
    // Another size cannot wait.
    fed.emulator.resize(crate::Size { columns: 11, rows: 2 });
    fed.emulator.snapshot(&mut seen, start + Duration::from_millis(20));
    assert_eq!(rows(&seen), ["half", ""]);
    fed.feed("+rest\x1b[?2026l");
    fed.emulator.snapshot(&mut seen, start + Duration::from_millis(30));
    assert_eq!(rows(&seen), ["half+rest", ""]);
}

#[test]
fn a_picture_that_is_never_finished_is_shown_all_the_same() {
    let mut fed = fed(10, 2, "old");
    let start = Instant::now();
    let mut seen = Snapshot::default();
    fed.emulator.snapshot(&mut seen, start);
    fed.feed("\x1b[?2026h\x1b[Hnew");
    // Saying it again does not make it last longer.
    std::thread::sleep(Duration::from_millis(30));
    fed.feed("\x1b[?2026h");
    fed.emulator.snapshot(&mut seen, start + Duration::from_millis(100));
    assert_eq!(rows(&seen)[0], "old");
    fed.emulator.snapshot(&mut seen, Instant::now() + Duration::from_millis(125));
    assert_eq!(rows(&seen)[0], "new");
}

/// Most programs that say when they begin and finish a picture begin the next
/// one at once, so that whoever looks always finds one half done.
#[test]
fn pictures_without_a_pause_between_them_are_shown_whole() {
    let mut fed = fed(10, 3, "");
    let mut seen = Snapshot::default();
    fed.emulator.snapshot(&mut seen, Instant::now());
    fed.feed("\x1b[?2026h\x1b[H1");
    let mut shown = Vec::new();
    for number in 1..=50 {
        // Finished, and half of the next one.
        fed.feed(&format!("\x1b[2;1H{number}\x1b[3;1H{number}\x1b[?2026l\x1b[?2026h\x1b[H{}", number + 1));
        // Not everybody looks at each of them.
        if number % 3 > 0 {
            fed.emulator.snapshot(&mut seen, Instant::now());
            let rows = rows(&seen);
            assert!(rows.iter().all(|row| *row == rows[0]), "{rows:?}");
            shown.push(rows[0].parse::<u32>().unwrap());
            // Looking again before the next one changes nothing.
            let number = seen.number;
            fed.emulator.snapshot(&mut seen, Instant::now());
            assert_eq!(seen.number, number);
        }
    }
    // Each time another one, and not from before the last look.
    assert_eq!(shown.len(), 34);
    assert!(shown.windows(2).all(|pair| pair[0] < pair[1]), "{shown:?}");
    assert!(shown[33] >= 49);
    // The last one as soon as it is finished.
    fed.feed("\x1b[2;1H51\x1b[3;1H51\x1b[?2026l");
    fed.emulator.snapshot(&mut seen, Instant::now());
    assert_eq!(rows(&seen), ["51", "51", "51"]);
}

#[test]
fn a_kept_picture_is_never_an_old_one() {
    let mut fed = fed(10, 2, "\x1b[?2026hold\x1b[?2026l\x1b[?2026h\x1b[Hhalf");
    // Another size makes it useless.
    fed.emulator.resize(crate::Size { columns: 11, rows: 2 });
    fed.emulator.resize(crate::Size { columns: 10, rows: 2 });
    let mut seen = Snapshot::default();
    fed.emulator.snapshot(&mut seen, Instant::now());
    assert_eq!(rows(&seen)[0], "half");
    // Nobody looked for a long time.
    fed.feed("\x1b[H1   \x1b[?2026l\x1b[?2026h\x1b[H2");
    std::thread::sleep(crate::emulator::PICTURE);
    fed.emulator.own.picture = None;
    fed.feed("\x1b[H3\x1b[?2026h\x1b[H4");
    fed.emulator.snapshot(&mut seen, Instant::now());
    assert_eq!(rows(&seen)[0], "3");
}

#[test]
fn only_rows_that_changed_say_so() {
    let mut fed = fed(10, 3, "one\r\ntwo\r\nthree");
    let mut seen = Snapshot::default();
    fed.emulator.snapshot(&mut seen, Instant::now());
    assert_eq!(seen.rows.iter().map(|row| row.changed).collect::<Vec<_>>(), [1, 1, 1]);
    fed.emulator.snapshot(&mut seen, Instant::now());
    fed.feed("\x1b[2;1Htwo\x1b[3;1HTHREE");
    fed.emulator.snapshot(&mut seen, Instant::now());
    assert_eq!(seen.rows.iter().map(|row| row.changed).collect::<Vec<_>>(), [1, 1, 3]);
    assert_eq!(seen.number, 3);
}

#[test]
fn another_shell_starts_below_with_nothing_left_over() {
    let mut fed = fed(
        10,
        3,
        "one\r\ntwo\x1b[?1049h\x1b[?1h\x1b[?1003h\x1b[?1006h\x1b[?2004h\x1b[?25l\x1b[?7l\x1b[31;44m\x1b[2;3r\x1b[4h\x1b(0\x1b]0;x",
    );
    fed.emulator.start_over();
    assert_eq!(fed.rows(), ["", "", ""]);
    let snapshot = fed.snapshot();
    assert_eq!(snapshot.modes, Default::default());
    assert_eq!((snapshot.history, fed.cursor()), (2, (0, 0)));
    fed.feed("q\r\nb\r\nc\r\nd");
    assert_eq!(fed.all_rows(), ["one", "two", "q", "b", "c", "d"]);
    let cell = &fed.snapshot().rows[0].cells[0];
    assert_eq!((cell.foreground, cell.background), (FOREGROUND, None));
}

#[test]
fn another_shell_starts_with_its_own_colours_and_tabs() {
    let mut fed = fed(20, 3, "\x1b]11;#ff0000\x07\x1b]4;1;#00ff00\x07\x1b[3g\x1b[5GX\x1bH\x1b(0\x1b7");
    fed.emulator.start_over();
    fed.feed("\ta\tb\x1b8\x1b[31mq");
    assert_eq!(fed.rows()[0], "q       a       b");
    let snapshot = fed.snapshot();
    assert_eq!(snapshot.background, Some(BACKGROUND));
    assert_eq!(snapshot.rows[0].cells[0].foreground, RED);
}

#[test]
fn links_are_dashed_as_xterm_has_them() {
    let fed = fed(20, 2, "\x1b]8;;http://a.b/c\x07a\x1b[4mb\x1b[4:3;58;5;1mc\x1b[0md\x1b]8;;\x07e");
    let cells = &fed.snapshot().rows[0].cells;
    let lines: Vec<_> = cells.iter().take(5).map(|cell| cell.attributes.underline).collect();
    use Underline::*;
    assert_eq!(lines, [Dashed, Dashed, Dashed, Dashed, None]);
    let colours: Vec<_> = cells.iter().take(4).map(|cell| cell.more.as_ref().unwrap().underline).collect();
    assert_eq!(colours, [Option::None, Option::None, Some(RED), Option::None]);
}

#[test]
fn focus_is_told_when_asked_for() {
    let mut fed = fed(10, 2, "\x1b[?1004h");
    assert_eq!(fed.answers(), "\x1b[O");
    fed.emulator.own.focused = true;
    fed.feed("\x1b[?1004l\x1b[?1004h");
    assert_eq!(fed.answers(), "\x1b[I");
}

/// What `tests/reference/README.md` says about these.
#[test]
fn differences_that_are_on_purpose() {
    for (output, row, cursor) in [
        ("a\u{ad}b", "a\u{ad}b", 2),
        ("a\u{9b}31mb", "a31mb", 5),
        ("a\x1b[!pb", "ab", 2),
        ("a\x1b[?3hb", "ab", 2),
        ("😀b", "😀b", 3),
        ("\x1b[53ma", "a", 1),
        ("ab\x1b[1;5H\u{301}x", "ab  \u{301}x", 5),
        ("\x1b[?1049h\x1b[3g\x1b[?1049l\ra\tb", "a                  b", 19),
    ] {
        let fed = fed(20, 3, output);
        assert_eq!((fed.rows()[0].as_str(), fed.cursor().1), (row, cursor), "{output:?}");
    }
    for (output, line) in [
        ("\x1b[2;4r\x1b[2;1H\x1b[9e", 3),
        ("\x1b[2;5r\x1b[?6h\x1b[1;1H\x1b[1B", 2),
        ("\x1b[2;5r\x1b[?6h\x1b[3;1H\x1b[1A", 2),
    ] {
        assert_eq!(fed(8, 6, output).cursor().0, line, "{output:?}");
    }
    assert_eq!(fed(20, 3, "\x1b[?6n\x1bP$qm\x1b\\").answers(), "");
    let cell = fed(20, 3, "\x1b[48:2:1:2:3mx").snapshot().rows[0].cells[0].clone();
    assert_eq!(cell.background, Some(Rgb::new(1, 2, 3)));
}

/// Where a read ends has nothing to do with what the program sent.
#[test]
fn a_character_that_is_cut_is_whole_again() {
    for (output, shown) in [
        ("Correção à é".as_bytes(), "Correção à é"),
        ("ß-é─ данных и файлов 日本 😀!".as_bytes(), "ß-é─ данных и файлов 日本 😀!"),
        // Not UTF-8: a character for each part that could have been one.
        (b"a\xffb\xc3\xc3\xa9", "a\u{fffd}b\u{fffd}é"),
        (b"\xe2\x94-\xf0\x9f\x98-\xf0\x9f\xe2\x94\x80", "\u{fffd}-\u{fffd}-\u{fffd}─"),
        (b"\xe0\x80x\xed\xa0\x80y\xc0\xafz", "\u{fffd}x\u{fffd}\u{fffd}y\u{fffd}\u{fffd}z"),
        // Ended by something else, and one that nothing follows.
        (b"\xd0\x1b[1Cx\xe2\x94\rA\xd0", "A x\u{fffd}"),
        (b"a\xc3\xc3", "a\u{fffd}"),
        (b"\xe2\x94\xf0\x9f\xe2\x94", "\u{fffd}\u{fffd}"),
        (b"\x1b]8;;http://a.b/\xc3\xc3\x07a\x1b\xc3\xc3[1Cb", "a b"),
        // Within strings and sequences it is not shown at all.
        (b"\x1b]0;\xc3\xa3\xd0\x07a\x1b[\xd0\xb8mb", "ab"),
    ] {
        for piece in super::PIECES {
            let mut fed = fed(60, 3, "");
            fed.feed_cut(output, piece);
            assert_eq!(fed.rows()[0], shown, "{output:x?}, {piece} at once");
        }
    }
    // The end of another shell's output has nothing to do with this one's.
    let mut fed = fed(20, 3, "a");
    fed.feed_bytes(b"\xd0");
    fed.emulator.start_over();
    fed.feed("éx");
    assert_eq!(fed.rows()[0], "éx");
}

/// The same with bytes at random, most of them parts of characters.
#[test]
fn it_does_not_matter_where_output_is_cut() {
    const BYTES: &[u8] = b"\xc3\xa3\xd0\xb8\xe2\x94\x80\xf0\x9f\x98\x80\xe0\xed\xffa -\x1b[C]\x07\r\n";
    let mut seed = 99u32;
    for _ in 0..500 {
        let mut next = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            BYTES[(seed >> 16) as usize % BYTES.len()]
        };
        let output: Vec<u8> = (0..200).map(|_| next()).collect();
        let shown = |piece| {
            let mut fed = fed(30, 4, "");
            fed.feed_cut(&output, piece);
            (fed.all_rows(), fed.cursor())
        };
        let whole = shown(512);
        for piece in super::PIECES {
            assert_eq!(shown(piece), whole, "{output:x?}, {piece} at once");
        }
    }
}
