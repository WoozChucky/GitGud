//! What the console sent and what is shown of it, while the size changes.

#[path = "../../tests/shells/mod.rs"]
mod shells;

use std::collections::BTreeSet;
use std::time::Duration;

use shells::{cmd, open, options, settle, size, Open};

/// A letter and the number of the line it is in.
type Piece = (usize, char);

/// The pieces in `text`, each a letter, a number and a dot. Without its end the
/// number of one that was cut off would go on with what follows.
fn pieces(text: &str) -> Vec<Piece> {
    let piece = |word: &str| {
        let number = word.trim_start_matches(|c: char| !c.is_ascii_digit());
        let letter = word[..word.len() - number.len()].chars().last()?;
        Some((number.parse().ok()?, letter))
    };
    text.split_inclusive('.').filter_map(|word| piece(word.strip_suffix('.')?)).collect()
}

/// The text in the output of a console without blanks, and without what it is
/// drawn with. Where the cursor moves something else begins.
fn sent(output: &[u8]) -> String {
    let output = String::from_utf8_lossy(output);
    let mut text = String::new();
    let mut rest = &*output;
    while let Some(at) = rest.find('\x1b') {
        text += &rest[..at];
        let sequence = &rest[at + 1..];
        // A title, which has the command and so its text as well, or a style,
        // or something with a letter at its end.
        let end = match sequence.strip_prefix(']') {
            Some(title) => title.find('\x07').map(|end| end + 1),
            None => sequence.find(|c: char| c.is_ascii_alphabetic()),
        };
        let Some(end) = end else { return text };
        if sequence[..=end].ends_with(['H', 'C']) {
            text.push('\n');
        }
        rest = &sequence[end + 1..];
    }
    text += rest;
    text.replace(' ', "")
}

#[test]
fn what_was_sent_is_known() {
    let output = b"k20\x1b]0;echo x7.\x079. l209.\r\n\x1b[12;3Hm2\x1b[K\x1b[31m09.n20\x1b[H9.o1.";
    assert_eq!(pieces(&sent(output)), [(209, 'k'), (209, 'l'), (209, 'm'), (1, 'o')]);
    assert_eq!(pieces("a209.09.b209.c20"), [(209, 'a'), (209, 'b')]);
}

/// Changes the size while a program prints, which ends with `done`. Then all
/// pieces are there, once and in their order.
///
/// All that the console sent, that is. It prints into a screen of its own and
/// sends every few milliseconds what is new there. If it gets fewer rows just
/// then, what does not fit any more goes into its history, and it sends only
/// the rows that are left. Recorded from Windows 11: it had drawn everything
/// for 36 rows up to line 209, was given 19 rows after 11 ms, and went on with
/// line 211. Nobody can show what was in between, so it does not count here.
fn while_it_prints(
    open: &Open,
    sizes: &[(u16, u16)],
    pause: u64,
    printed: &[Piece],
    done: impl Fn(&str) -> bool,
) -> String {
    open.screen.emulator().lock().own.heard = Some(Vec::new());
    // With a new size before the screen was full, the console leaves more out.
    open.until(|rows| pieces(&rows.join("\n")).iter().any(|&(line, _)| line >= 100));
    for &(columns, rows) in sizes {
        open.screen.resize(size(columns, rows));
        std::thread::sleep(Duration::from_millis(pause));
    }
    open.until(|rows| rows.iter().any(|row| done(row)));
    settle(open);
    let heard = open.screen.emulator().lock().own.heard.take().unwrap();
    let sent: BTreeSet<_> = pieces(&sent(&heard)).into_iter().collect();
    // A long line that was cut in two may stay cut.
    let all = open.everything().replace([' ', '\r', '\n'], "");
    let known: BTreeSet<_> = printed.iter().copied().collect();
    let shown: Vec<_> = pieces(&all).into_iter().filter(|piece| known.contains(piece)).collect();
    let mut left = shown.iter().peekable();
    for piece in printed {
        if left.next_if_eq(&piece).is_none() {
            assert!(!sent.contains(piece), "to {sizes:?}, {piece:?} is lost, or not in its place");
        }
    }
    assert_eq!(left.next(), None, "to {sizes:?}, and that is there twice");
    let last = sizes.last().unwrap();
    assert_eq!(open.rows().len(), usize::from(last.1));
    all
}

/// The console goes on printing for the old size until it draws again.
#[test]
fn no_line_gets_lost_when_the_size_changes_while_a_program_prints() {
    let many: Vec<_> = (0..15).map(|turn| (60 + turn * 37 % 50, 12 + turn * 23 % 40)).collect();
    // One piece, and more than a row of them.
    let long: Vec<_> = ('a'..='s').collect();
    // Changes for each picture an interface draws, and all of them at once.
    for (from, sizes, pause) in [
        ((80, 24), &[(80, 40)][..], 0),
        ((80, 12), &[(80, 50)], 0),
        ((80, 40), &[(80, 24)], 0),
        ((80, 24), &[(120, 40), (50, 24)], 16),
        ((80, 24), &many, 16),
        ((80, 24), &many, 0),
    ] {
        for letters in [&['b'][..], &long[1..]] {
            let open = cmd(size(from.0, from.1));
            open.until(|rows| rows.iter().any(|row| row == "$"));
            let line: String = letters.iter().map(|letter| format!("{letter}%i.")).collect();
            open.run(&format!("for /l %i in (1,1,1000) do @(echo a%i.& echo {line})"));
            let of_line = |number| std::iter::once(&'a').chain(letters).map(move |&letter| (number, letter));
            let printed: Vec<_> = (1..=1000).flat_map(of_line).collect();
            let last = format!("{}1000.", letters.last().unwrap());
            let all = while_it_prints(&open, sizes, pause, &printed, |row| row.ends_with(&last));
            assert!(all.ends_with(&format!("{last}$")), "{from:?} to {sizes:?}");
        }
    }
}

/// The same when the program has hidden the cursor.
#[test]
fn no_line_gets_lost_when_the_size_changes_while_a_program_prints_without_a_cursor() {
    let command = "[Console]::Write(\"$([char]27)[?25l\"); 1..3000 | % { \"a$_.\" }; 'done'; Start-Sleep 60";
    let printed: Vec<_> = (1..=3000).map(|number| (number, 'a')).collect();
    std::thread::scope(|scope| {
        for (from, sizes) in [
            ((80, 24), &[(80, 40)][..]),
            ((80, 12), &[(80, 50)]),
            ((80, 40), &[(80, 24)]),
            ((80, 24), &[(120, 40), (50, 24)]),
            ((80, 24), &[(80, 40), (80, 12), (80, 30), (60, 24), (90, 45)]),
        ] {
            let printed = &printed;
            scope.spawn(move || {
                let shell = options("powershell.exe", &["-NoLogo", "-NoProfile", "-Command", command]);
                let open = open(shell, size(from.0, from.1));
                while_it_prints(&open, sizes, 30, printed, |row| row == "done");
            });
        }
    });
}
