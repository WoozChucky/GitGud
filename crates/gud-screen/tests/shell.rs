//! Real shells in Windows' console.
#![cfg(windows)]

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use gud_screen::{
    prepare_paste, Code, Ended, Key, Paste, Screen, Scroll, Select, Size, Snapshot, SpawnOptions, Width,
};

/// How long a shell may take on a busy computer.
const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Bell {
    rung: Mutex<usize>,
    changed: Condvar,
}

impl Bell {
    fn count(&self) -> usize {
        *self.rung.lock().unwrap()
    }
}

struct Open {
    screen: Screen,
    bell: Arc<Bell>,
}

fn size(columns: u16, rows: u16) -> Size {
    Size { columns, rows }
}

fn options(shell: &str, args: &[&str]) -> SpawnOptions {
    SpawnOptions {
        shell: Some(shell.into()),
        args: args.iter().map(|arg| arg.to_string()).collect(),
        ..SpawnOptions::default()
    }
}

fn open(options: SpawnOptions, size: Size) -> Open {
    let bell = Arc::new(Bell::default());
    let ring = Arc::clone(&bell);
    let wake = move || {
        *ring.rung.lock().unwrap() += 1;
        ring.changed.notify_all();
    };
    Open { screen: Screen::open(options, size, wake).unwrap(), bell }
}

/// cmd.exe with a prompt that is the same everywhere.
fn cmd(size: Size) -> Open {
    open(options("cmd.exe", &["/d", "/k", "prompt $$$s"]), size)
}

fn text(snapshot: &Snapshot) -> Vec<String> {
    let row = |row: &gud_screen::Row| {
        let cells = row.cells.iter().filter(|cell| cell.width != Width::Rest);
        cells.map(|cell| cell.character).collect::<String>().trim_end().to_owned()
    };
    snapshot.rows.iter().map(row).collect()
}

impl Open {
    fn rows(&self) -> Vec<String> {
        let mut snapshot = Snapshot::default();
        self.screen.snapshot(&mut snapshot);
        text(&snapshot)
    }

    /// As an interface does it: takes a snapshot whenever it is woken.
    #[track_caller]
    fn until(&self, mut done: impl FnMut(&[String]) -> bool) -> Vec<String> {
        let start = Instant::now();
        loop {
            let before = self.bell.count();
            let rows = self.rows();
            if done(&rows) {
                return rows;
            }
            assert!(start.elapsed() < PATIENCE, "never came:\n{}", rows.join("\n"));
            let rung = self.bell.rung.lock().unwrap();
            let waited = self.bell.changed.wait_timeout_while(rung, PATIENCE, |now| *now == before).unwrap();
            assert!(!waited.1.timed_out(), "nobody was woken:\n{}", rows.join("\n"));
        }
    }

    #[track_caller]
    fn until_ended(&self) -> Ended {
        self.until(|_| self.screen.ended().is_some());
        self.screen.ended().unwrap()
    }

    fn run(&self, command: &str) {
        self.screen.text(command);
        assert!(self.screen.key(&Key::plain(Code::Enter)));
    }

    /// Everything there is, history included.
    fn everything(&self) -> String {
        self.screen.select(Select::All);
        let text = self.screen.copy().unwrap_or_default();
        self.screen.select(Select::Clear);
        text
    }
}

/// Waits until the console has drawn everything again after a new size,
/// which nothing announces: until nothing has come for a while.
fn settle(open: &Open) {
    loop {
        let before = open.bell.count();
        open.rows();
        std::thread::sleep(Duration::from_millis(400));
        if open.bell.count() == before {
            return;
        }
    }
}

/// Waits until a program that prints numbered lines has filled the screen more
/// than once. With a new size before that, the console itself leaves lines out.
fn until_scrolled(open: &Open) {
    open.until(|rows| numbered(&rows.join("\n")).iter().any(|&line| line >= 100));
}

/// The first character typed into PowerShell used to get lost.
#[test]
fn nothing_typed_gets_lost() {
    let open = open(options("powershell.exe", &["-NoLogo", "-NoProfile"]), size(80, 24));
    open.until(|rows| rows.iter().any(|row| row.starts_with("PS ")));
    open.run("echo ('first'+'last')");
    open.until(|rows| rows.iter().any(|row| row == "firstlast"));
}

/// Characters of more than one byte used to get lost, or the blank behind them,
/// where a read or a piece of it ended.
#[test]
fn text_in_every_language_arrives() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("text.txt");
    let words =
        "Correção à função é não данных и файлов в окне α β 日本 ─ ok ő".split(' ').collect::<Vec<_>>();
    let line = |number: usize| {
        let word = |at: usize| words[(number * 7 + at * 5 + number / 13) % words.len()];
        format!("{number} {}", (0..8).map(word).collect::<Vec<_>>().join(" "))
    };
    let lines: Vec<_> = (0..2000).map(line).collect();
    std::fs::write(&file, lines.join("\r\n") + "\r\n").unwrap();
    // cmd.exe's own `type` cuts characters in two.
    let command = format!(
        "[Console]::OutputEncoding = [Text.Encoding]::UTF8; \
         [Console]::Write([IO.File]::ReadAllText('{}'))",
        file.display()
    );
    let shell = options("powershell.exe", &["-NoLogo", "-NoProfile", "-Command", &command]);
    let open = open(shell, size(120, 30));
    open.until_ended();
    let all = open.everything();
    let shown: Vec<_> = all.lines().skip_while(|line| *line != lines[0]).take(lines.len()).collect();
    let wrong: Vec<_> = lines.iter().zip(&shown).filter(|(line, shown)| line != shown).collect();
    assert!(shown.len() == lines.len() && wrong.is_empty(), "{} wrong: {wrong:#?}", wrong.len());
}

/// The numbers of the lines that are just `line` and a number.
fn numbered(text: &str) -> Vec<usize> {
    text.lines().filter_map(|line| line.strip_prefix("line ")?.trim().parse().ok()).collect()
}

/// Windows' console draws its screen again after each change; lines that came
/// back from the history by then would be drawn over.
#[test]
fn no_line_gets_lost_when_the_size_changes() {
    for sizes in [
        &[(80, 30)][..],
        &[(80, 18), (80, 24)],
        &[(60, 24), (80, 24)],
        &[(100, 24), (80, 24)],
        &[(100, 40), (60, 12), (80, 24)],
    ] {
        let open = cmd(size(80, 24));
        open.until(|rows| rows.iter().any(|row| row == "$"));
        open.run("cls & for /l %i in (1,1,60) do @echo line %i");
        open.until(|rows| {
            rows.iter().any(|row| row == "line 60") && rows.last().is_some_and(|row| row == "$")
        });
        for &(columns, rows) in sizes {
            open.screen.resize(size(columns, rows));
            settle(&open);
        }
        assert_eq!(numbered(&open.everything()), (1..=60).collect::<Vec<_>>(), "{sizes:?}");
        // The shell is where the screen shows it.
        open.run("echo still here");
        open.until(|rows| rows.iter().any(|row| row == "still here"));
    }
}

/// cmd.exe draws a command that is not finished again before the console draws
/// the screen, and the console treats the row behind a full one in its own way.
#[test]
fn no_line_gets_lost_above_a_half_typed_command() {
    let text = "echo abcdefgh a b cdefgh ".to_owned() + &"0123456789 ".repeat(5) + "end";
    // Of two rows, of three, and of one that is full.
    let commands = [text.clone(), text.repeat(2), text[..78].to_owned()];
    let sizes = [&[(80, 12)][..], &[(80, 20)], &[(60, 12)], &[(120, 12)], &[(80, 30), (80, 10), (80, 40)]];
    std::thread::scope(|scope| {
        for command in &commands {
            for sizes in sizes {
                for home in [false, true] {
                    scope.spawn(move || {
                        let open = cmd(size(80, 40));
                        open.until(|rows| rows.iter().any(|row| row == "$"));
                        open.run("cls & for /l %i in (1,1,70) do @echo line %i");
                        open.until(|rows| {
                            rows.iter().any(|row| row == "line 70")
                                && rows.last().is_some_and(|row| row == "$")
                        });
                        open.screen.text(command);
                        let typed = open.until(|rows| rows.concat().ends_with(&command[command.len() - 5..]));
                        assert_eq!(typed.len(), 40);
                        if home {
                            open.screen.key(&Key::plain(Code::Home));
                        }
                        settle(&open);
                        for &(columns, rows) in sizes {
                            open.screen.resize(size(columns, rows));
                            settle(&open);
                        }
                        let all = open.everything();
                        let what = format!("{} typed, {sizes:?}, {home}", command.len());
                        assert_eq!(numbered(&all), (1..=70).collect::<Vec<_>>(), "{what}");
                        let flat = |text: &str| text.replace([' ', '\r', '\n'], "");
                        let wanted = flat(&format!("line 70 $ {command}"));
                        assert!(flat(&all).ends_with(&wanted), "{what}: {all}");
                    });
                }
            }
        }
    });
}

/// The console goes on printing for the old size until it draws again.
#[test]
fn no_line_gets_lost_when_the_size_changes_while_a_program_prints() {
    let many: Vec<_> = (0..15).map(|turn| (60 + turn * 37 % 50, 12 + turn * 23 % 40)).collect();
    let long = "0123456789".repeat(9);
    // Changes for each picture an interface draws, and all of them at once.
    for (from, sizes, pause) in [
        ((80, 24), &[(80, 40)][..], 0),
        ((80, 12), &[(80, 50)], 0),
        ((80, 40), &[(80, 24)], 0),
        ((80, 24), &[(120, 40), (50, 24)], 16),
        ((80, 24), &many, 16),
        ((80, 24), &many, 0),
    ] {
        for long in ["", &long] {
            let open = cmd(size(from.0, from.1));
            open.until(|rows| rows.iter().any(|row| row == "$"));
            open.run(&format!("for /l %i in (1,1,1000) do @(echo line %i& echo {long}.%i)"));
            until_scrolled(&open);
            for &(columns, rows) in sizes {
                open.screen.resize(size(columns, rows));
                std::thread::sleep(Duration::from_millis(pause));
            }
            open.until(|rows| rows.iter().any(|row| row.ends_with(".1000")));
            settle(&open);
            // A long line that was cut in two may stay cut.
            let all = open.everything().replace([' ', '\r', '\n'], "");
            let printed = &all[all.find("line1").unwrap()..];
            let mut at = 0;
            for number in 1..=1000 {
                let wanted = format!("line{number}{long}.{number}");
                let rest = &printed[at..];
                let shown = &rest[..rest.len().min(300)];
                assert!(rest.starts_with(&wanted), "{from:?} to {sizes:?}, line {number}: {shown}");
                at += wanted.len();
            }
            assert_eq!(&printed[at..], "$", "{from:?} to {sizes:?}");
            let last = sizes.last().unwrap();
            assert_eq!(open.rows().len(), usize::from(last.1));
        }
    }
}

/// An interface knows its size only when it is laid out, and then the shell
/// may have started already. That the size comes with what the console draws is
/// tested in `the_console_draws_with_the_cursor_anywhere`, without a clock.
#[test]
fn a_shell_that_has_just_started_takes_a_new_size() {
    for pause in [0, 5, 10, 20, 40, 80, 160] {
        let open = cmd(size(80, 24));
        std::thread::sleep(Duration::from_millis(pause));
        open.screen.resize(size(100, 30));
        open.until(|rows| rows.len() == 30);
        open.until(|rows| rows.iter().any(|row| row == "$"));
        settle(&open);
        open.run("echo typed");
        let rows = open.until(|rows| rows.iter().any(|row| row == "typed"));
        assert_eq!(rows[..3], ["", "$ echo typed", "typed"], "{pause} ms");
    }
}

/// Without the sequences that hide the cursor and move it into the first cell
/// the console's drawing is harder to recognise, see `Beginning`.
#[test]
fn no_line_gets_lost_with_the_cursor_hidden_or_in_the_first_cell() {
    let sizes = [
        &[(80, 40)][..],
        &[(80, 12)],
        &[(80, 40), (80, 24)],
        &[(80, 12), (80, 30)],
        &[(120, 30)],
        &[(60, 24), (80, 24)],
        &[(100, 40), (60, 12), (80, 24)],
    ];
    std::thread::scope(|scope| {
        for (first, last) in [
            ("[?25l", ""),
            ("[?25l", "[H"),
            ("[?25h", "[H"),
            // With a colour, which comes before the cursor moves.
            ("[?25l", "[H$([char]27)[31mline$([char]27)[m"),
            ("[?25h", "[H$([char]27)[31mline$([char]27)[m"),
        ] {
            for sizes in sizes {
                scope.spawn(move || {
                    let command = format!(
                        "[Console]::Write(\"$([char]27){first}\"); 1..60 | % {{ \"line $_\" }}; \
                         [Console]::Write(\"$([char]27){last}\"); Start-Sleep 60"
                    );
                    let shell = options("powershell.exe", &["-NoLogo", "-NoProfile", "-Command", &command]);
                    let open = open(shell, size(80, 24));
                    open.until(|rows| rows.iter().any(|row| row == "line 60"));
                    settle(&open);
                    let resize = |columns: u16, rows: u16| {
                        let start = Instant::now();
                        open.screen.resize(size(columns, rows));
                        open.until(|now| now.len() == usize::from(rows));
                        start.elapsed()
                    };
                    for &(columns, rows) in sizes {
                        resize(columns, rows);
                        settle(&open);
                    }
                    let shown = numbered(&open.everything());
                    // Below a cursor in the first cell the console itself
                    // forgets the lines for which there is no room any more.
                    let below = !last.is_empty() && sizes.iter().any(|size| size.1 < 24);
                    let expected = 1..=if below { shown.len().max(48) } else { 60 };
                    assert_eq!(shown, expected.collect::<Vec<_>>(), "{first} {last} {sizes:?}");
                    // After half a second it is there whatever the console does,
                    // so each time takes that long when its drawing is not
                    // recognised. A busy computer delays only some of them.
                    let quick = (0..20).any(|turn| resize(70, 50 + turn % 2) < Duration::from_millis(400));
                    assert!(quick, "{first} {last} {sizes:?}");
                });
            }
        }
    });
}

/// The same while a program prints that has hidden the cursor.
#[test]
fn no_line_gets_lost_when_the_size_changes_while_a_program_prints_without_a_cursor() {
    let command =
        "[Console]::Write(\"$([char]27)[?25l\"); 1..3000 | % { \"line $_\" }; 'done'; Start-Sleep 60";
    std::thread::scope(|scope| {
        for (from, sizes) in [
            ((80, 24), &[(80, 40)][..]),
            ((80, 12), &[(80, 50)]),
            ((80, 40), &[(80, 24)]),
            ((80, 24), &[(120, 40), (50, 24)]),
            ((80, 24), &[(80, 40), (80, 12), (80, 30), (60, 24), (90, 45)]),
        ] {
            scope.spawn(move || {
                let shell = options("powershell.exe", &["-NoLogo", "-NoProfile", "-Command", command]);
                let open = open(shell, size(from.0, from.1));
                until_scrolled(&open);
                for &(columns, rows) in sizes {
                    open.screen.resize(size(columns, rows));
                    std::thread::sleep(Duration::from_millis(30));
                }
                open.until(|rows| rows.iter().any(|row| row == "done"));
                settle(&open);
                let expected: Vec<_> = (1..=3000).collect();
                assert_eq!(numbered(&open.everything()), expected, "{from:?} {sizes:?}");
            });
        }
    });
}

/// While an editor fills the screen, the console leaves the shell's as it was
/// and changes its size once, when the editor ends.
#[test]
fn no_line_is_there_twice_when_the_size_changed_in_an_editor() {
    let command = "1..60 | % { \"line $_\" }; [Console]::Write(\"$([char]27)[?1049hEDITOR\"); \
        [void][Console]::ReadLine(); [Console]::Write(\"$([char]27)[?1049l\"); 'AFTER'; Start-Sleep 60";
    for sizes in [
        &[(80, 12), (80, 24)][..],
        &[(80, 12), (80, 30)],
        &[(80, 12)],
        &[(80, 40)],
        &[(80, 40), (80, 24)],
        &[(50, 24)],
        &[(120, 12), (50, 45)],
    ] {
        let shell = options("powershell.exe", &["-NoLogo", "-NoProfile", "-Command", command]);
        let open = open(shell, size(80, 24));
        open.until(|rows| rows.iter().any(|row| row.contains("EDITOR")));
        settle(&open);
        for &(columns, rows) in sizes {
            open.screen.resize(size(columns, rows));
            settle(&open);
        }
        assert!(open.screen.modes().other_screen);
        open.screen.key(&Key::plain(Code::Enter));
        open.until(|rows| rows.iter().any(|row| row.contains("AFTER")));
        settle(&open);
        assert_eq!(numbered(&open.everything()), (1..=60).collect::<Vec<_>>(), "{sizes:?}");
    }
}

/// cmd.exe with the programs that Git for Windows brings.
fn tools(folder: &std::path::Path, command: &str) -> SpawnOptions {
    let git = std::process::Command::new("git").arg("--exec-path").output().unwrap();
    let git = String::from_utf8(git.stdout).unwrap();
    let tools = std::path::Path::new(git.trim()).ancestors().nth(3).unwrap().join("usr/bin");
    for program in ["vim.exe", "less.exe", "tig.exe"] {
        assert!(tools.join(program).exists(), "this test needs Git for Windows, with {program}");
    }
    let tools = tools.display().to_string().replace('/', "\\");
    let command = format!(
        "set PATH={tools};%PATH%& set TERM=xterm-256color& set HOME={}& set LESSHISTFILE=-& {command}",
        folder.display()
    );
    SpawnOptions { cwd: Some(folder.into()), ..options("cmd.exe", &["/d", "/q", "/c", &command]) }
}

/// A program that hides the cursor and draws once for each size, as htop and
/// lazygit do.
const FULL_SCREEN: &str = "$e = [char]27; [Console]::Write(\"$e[?1049h$e[?25l\"); $w = 0; $h = 0; \
    while (1) { $c = [Console]::WindowWidth; $r = [Console]::WindowHeight; \
    if ($c -ne $w -or $r -ne $h) { $w = $c; $h = $r; $s = \"$e[2J\"; \
    for ($i = 1; $i -le $r; $i++) { $s += \"$e[$i;1Hrow $i of $r, $c wide\" }; [Console]::Write($s) }; \
    Start-Sleep -Milliseconds 20 }";

/// Whatever fills the screen looks after a new size as if it had been started
/// with it.
#[test]
fn programs_that_fill_the_screen_look_right_after_a_new_size() {
    let folder = tempfile::tempdir().unwrap();
    let lines: String = (1..=200).map(|line| format!("text line {line}\n")).collect();
    std::fs::write(folder.path().join("a.txt"), lines).unwrap();
    // Both would say at first how the file is called.
    std::fs::write(folder.path().join("vimrc"), "set nocompatible shortmess+=F\n").unwrap();
    let git = |args: &[&str]| {
        let mut git = std::process::Command::new("git");
        git.args(["-c", "user.name=x", "-c", "user.email=x@example.com", "-c", "commit.gpgsign=false"]);
        let date = "2026-01-01T12:00:00Z";
        git.envs([("GIT_AUTHOR_DATE", date), ("GIT_COMMITTER_DATE", date)]);
        assert!(git.current_dir(folder.path()).args(args).status().unwrap().success(), "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["-c", "core.autocrlf=false", "add", "a.txt", "vimrc"]);
    for commit in 1..=60 {
        git(&["commit", "-q", "--allow-empty", "-m", &format!("Commit {commit}")]);
    }
    let powershell = options("powershell.exe", &["-NoLogo", "-NoProfile", "-Command", FULL_SCREEN]);
    let programs = [
        // With the cursor in the first cell, in the last row, and hidden.
        ("vim", tools(folder.path(), "vim -u vimrc -n a.txt"), "text line 9"),
        ("vim at the end", tools(folder.path(), "vim -u vimrc -n +100 a.txt"), "text line 100"),
        ("less", tools(folder.path(), "less -Psprompt a.txt"), "text line 9"),
        ("tig", tools(folder.path(), "tig"), "Commit 52"),
        ("full screen", powershell, "row 9 of"),
    ];
    // Ends each program and all it has started, also when something fails.
    let picture = |open: &Open| {
        let mut snapshot = Snapshot::default();
        open.screen.snapshot(&mut snapshot);
        (text(&snapshot), snapshot.cursor.map(|cursor| (cursor.row, cursor.column)))
    };
    // One after the other: programs of Git for Windows take 128 consoles at most.
    for sizes in [[(100, 20), (100, 34)], [(80, 24), (120, 50)], [(100, 34), (100, 20)], [(80, 24), (70, 24)]]
    {
        std::thread::scope(|scope| {
            for (name, program, sign) in &programs {
                let started = move |(columns, rows): (u16, u16)| {
                    let open = open(program.clone(), size(columns, rows));
                    open.until(|rows| rows.iter().any(|row| row.contains(sign)));
                    settle(&open);
                    assert!(open.screen.modes().other_screen);
                    open
                };
                scope.spawn(move || {
                    let fresh = started(sizes[1]);
                    let open = started(sizes[0]);
                    let to = size(sizes[1].0, sizes[1].1);
                    open.screen.resize(to);
                    let at_once = open.rows().len();
                    // On a busy computer either may need longer for its picture.
                    let start = Instant::now();
                    let mut key = matches!(*name, "vim" | "vim at the end" | "tig");
                    loop {
                        settle(&open);
                        settle(&fresh);
                        let (shown, expected) = (picture(&open), picture(&fresh));
                        if shown == expected {
                            break;
                        }
                        if std::mem::take(&mut key) {
                            // Now and then these see the new size with the next key.
                            open.screen.key(&Key::plain(Code::Escape));
                        } else if start.elapsed() > Duration::from_secs(20) {
                            assert_eq!(shown, expected, "{name}, {sizes:?}");
                        }
                    }
                    // There is nothing to wait for.
                    assert_eq!(at_once, usize::from(to.rows), "{name}, {sizes:?}");
                });
            }
        });
    }
}

/// The console takes the first row of its screen for the beginning of a line,
/// also when it is the rest of one that did not fit.
#[test]
fn no_text_gets_lost_when_the_screen_starts_within_a_line() {
    let line = |number: usize| format!("line {number} {} end", "0123456789".repeat(8));
    let whole: Vec<_> = (1..=60).map(line).collect();
    // A line that was cut in two may stay cut.
    let joined = |lines: &[String]| lines.concat().replace(' ', "");
    for sizes in [
        &[(80, 30)][..],
        &[(80, 30), (80, 25)],
        &[(80, 18), (80, 25)],
        &[(100, 25)],
        &[(100, 25), (80, 25)],
        &[(60, 25)],
        &[(60, 25), (80, 25)],
        &[(130, 40), (43, 12), (80, 25)],
    ] {
        let open = cmd(size(80, 25));
        open.until(|rows| rows.iter().any(|row| row == "$"));
        open.run(&format!("cls & for /l %i in (1,1,60) do @echo {}", line(1).replacen('1', "%i", 1)));
        let rows = open.until(|rows| {
            rows.iter().any(|row| row.starts_with("line 60")) && rows.last().is_some_and(|row| row == "$")
        });
        assert!(rows[0].ends_with(" end") && !rows[0].starts_with("line"), "{rows:?}");
        for &(columns, rows) in sizes {
            open.screen.resize(size(columns, rows));
            settle(&open);
        }
        let all = open.everything();
        let lines: Vec<_> =
            all.lines().skip_while(|line| *line != whole[0] && !whole[0].starts_with(line)).collect();
        let lines: Vec<_> = lines.into_iter().filter(|line| *line != "$").map(str::to_owned).collect();
        assert_eq!(joined(&lines), joined(&whole), "{sizes:?}");
        // With the same columns it is still one line to copy.
        if sizes.iter().all(|size| size.0 == 80) {
            assert!(lines.starts_with(&whole), "{sizes:?}: {lines:#?}");
        }
    }
}

#[test]
fn how_a_shell_ends_is_known_also_while_hidden() {
    let open = open(options("cmd.exe", &["/d", "/c", "exit 7"]), size(80, 24));
    open.screen.set_visible(false);
    assert_eq!(open.until_ended(), Ended { code: Some(7), crashed: false });
    // What comes after goes nowhere, and nothing waits for it.
    open.screen.text("x");
    assert!(open.screen.key(&Key::plain(Code::Enter)));
    assert!(!open.screen.paste(b"x".to_vec()));
    open.screen.resize(size(90, 30));
    assert_eq!(open.rows().len(), 30);
}

#[test]
fn another_shell_goes_on_below() {
    let open = open(options("cmd.exe", &["/d", "/c", "echo before"]), size(80, 24));
    open.until_ended();
    open.screen.print("\r\n\x1b[90m[process ended]\x1b[0m");
    open.screen.restart(options("cmd.exe", &["/d", "/k", "prompt $$$s & echo after"])).unwrap();
    open.until(|rows| rows.iter().any(|row| row == "after") && rows.iter().any(|row| row == "$"));
    assert!(open.screen.ended().is_none());
    // Not while one runs.
    open.screen.restart(options("no such program", &[])).unwrap();
    open.run("echo typed");
    open.until(|rows| rows.iter().any(|row| row == "typed"));
    let all = open.everything();
    let places: Vec<_> =
        ["before", "[process ended]", "after", "typed"].iter().map(|text| all.find(text)).collect();
    assert!(places.iter().all(Option::is_some) && places.is_sorted(), "{all}");
}

#[test]
fn a_shell_that_does_not_exist() {
    let error = Screen::open(options("no such program.exe", &[]), size(80, 24), || {}).err().unwrap();
    assert!(!error.is_empty());
}

#[test]
fn a_view_that_stopped_is_woken_once() {
    let open = cmd(size(80, 24));
    open.until(|rows| rows.iter().any(|row| row == "$"));
    settle(&open);
    let before = open.bell.count();
    open.run("for /l %i in (1,1,3000) do @echo line %i");
    let start = Instant::now();
    // Without a snapshot, which would let it be woken again.
    while !open.everything().contains("line 3000") {
        assert!(start.elapsed() < PATIENCE);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(open.bell.count(), before + 1);
    // Hidden it is not woken at all, and once when it is shown.
    open.rows();
    settle(&open);
    let before = open.bell.count();
    open.screen.set_visible(false);
    open.run("echo hidden");
    while !open.everything().contains("\nhidden") {
        assert!(start.elapsed() < PATIENCE);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(open.bell.count(), before);
    open.screen.set_visible(true);
    assert_eq!(open.bell.count(), before + 1);
}

/// An interface that is hidden before it took the snapshot it was woken for.
#[test]
fn no_wake_gets_lost_when_the_terminal_is_hidden() {
    let hidden = |last: &str| {
        let open = cmd(size(80, 24));
        open.until(|rows| rows.iter().any(|row| row == "$"));
        settle(&open);
        let before = open.bell.count();
        open.run("echo one");
        let start = Instant::now();
        while open.bell.count() == before {
            assert!(start.elapsed() < PATIENCE);
            std::thread::sleep(Duration::from_millis(5));
        }
        open.screen.set_visible(false);
        assert_eq!(open.bell.count(), before + 1);
        open.run(last);
        (open, before + 1)
    };
    // Shown again it is woken once, whatever it missed.
    let (open, before) = hidden("echo two");
    let start = Instant::now();
    while !open.everything().contains("\ntwo") {
        assert!(start.elapsed() < PATIENCE);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(open.bell.count(), before);
    open.screen.set_visible(true);
    assert_eq!(open.bell.count(), before + 1);
    // The end of the shell is told all the same.
    let (open, before) = hidden("exit 3");
    let start = Instant::now();
    while open.bell.count() == before {
        assert!(start.elapsed() < PATIENCE, "nobody was told");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(open.screen.ended(), Some(Ended { code: Some(3), crashed: false }));
    open.screen.set_visible(true);
    assert_eq!(open.bell.count(), before + 2);
}

/// Memory this process uses, in bytes.
fn memory() -> usize {
    let id = std::process::id().to_string();
    let filter = format!("PID eq {id}");
    let output =
        std::process::Command::new("tasklist").args(["/fo", "csv", "/nh", "/fi", &filter]).output().unwrap();
    let line = String::from_utf8_lossy(&output.stdout).into_owned();
    let field = line.trim().rsplit("\",\"").next().unwrap().to_owned();
    field.chars().filter(char::is_ascii_digit).collect::<String>().parse::<usize>().unwrap() * 1024
}

/// A program that prints without end, and nobody looks.
#[test]
fn output_without_end_stays_small_and_closes_at_once() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("much.txt");
    let line = "0123456789 abcdefghijklmnopqrstuvwxyz \u{1b}[31mred\u{1b}[0m and more\r\n";
    std::fs::write(&file, line.repeat((10 << 20) / line.len())).unwrap();
    // At most 200 times, should it survive the test.
    let command = format!("for /l %i in (1,1,200) do @type {}", file.display());
    let open = open(options("cmd.exe", &["/d", "/k", "prompt $$$s"]), size(120, 40));
    open.until(|rows| rows.iter().any(|row| row == "$"));
    open.screen.set_visible(false);
    open.run(&command);
    let mut snapshot = Snapshot::default();
    let start = Instant::now();
    while snapshot.history < 10_000 {
        open.screen.snapshot(&mut snapshot);
        assert!(start.elapsed() < PATIENCE);
        std::thread::sleep(Duration::from_millis(5));
    }
    let before = memory();
    let mut longest = Duration::ZERO;
    for _ in 0..200 {
        let start = Instant::now();
        open.screen.snapshot(&mut snapshot);
        longest = longest.max(start.elapsed());
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(open.screen.ended().is_none());
    let after = memory();
    assert!(after < before + (64 << 20), "{before} to {after}");
    // The parser works all the time, and still lets others in.
    assert!(longest < Duration::from_millis(500), "{longest:?}");
    let start = Instant::now();
    drop(open);
    assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
}

/// A program that never reads what is typed, and a large paste.
#[test]
fn nobody_waits_for_a_program_that_does_not_read() {
    let command = "[Console]::Out.Write('ready'); Start-Sleep 60";
    let open = open(options("powershell.exe", &["-NoLogo", "-NoProfile", "-Command", command]), size(80, 24));
    open.until(|rows| rows.iter().any(|row| row == "ready"));
    let text = "0123456789abcdef\n".repeat(10 * 1024 * 1024 / 17);
    let Paste::Ask { bytes, lines } = prepare_paste(&text, false) else { panic!() };
    assert_eq!(lines, 10 * 1024 * 1024 / 17);
    let start = Instant::now();
    let taken = (0..20).filter(|_| open.screen.paste(bytes.clone())).count();
    assert!((1..20).contains(&taken), "some of it was refused: {taken}");
    for _ in 0..100 {
        open.screen.key(&Key::plain(Code::Up));
        open.screen.text("x");
        open.screen.scroll(Scroll::Pages(1));
        open.screen.resize(size(100, 30));
        open.screen.resize(size(80, 24));
        open.rows();
    }
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    let start = Instant::now();
    drop(open);
    assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
}

/// As when GitGud closes.
#[test]
fn several_terminals_close_at_once() {
    let screens: Vec<_> = (0..4).map(|_| cmd(size(80, 24))).collect();
    let start = Instant::now();
    drop(screens);
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
}
