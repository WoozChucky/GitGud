//! How fast and how large: `cargo run --release -p gud-screen --example measure`
//!
//! Prints each run, because other work on the computer changes them.

use std::time::{Duration, Instant};

use gud_screen::{Code, Key, Screen, Scroll, Size, Snapshot, SpawnOptions};
use gud_terminal::{Output, PtySession, SpawnOpts};

const RUNS: usize = 5;

fn main() {
    let folder = std::env::temp_dir().join(format!("gud-screen-measure-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let file = folder.join("output.txt");
    let line = "\x1b[32m0123456789\x1b[0m abcdefghijklmnopqrstuvwxyz \x1b[1;31mred\x1b[0m and some more words in a line\r\n";
    std::fs::write(&file, line.repeat((100 << 20) / line.len())).unwrap();

    println!("100 MB of output, 120x40, the terminal alone");
    let output = std::fs::read_to_string(&file).unwrap();
    for _ in 0..RUNS {
        let screen = open(Size { columns: 120, rows: 40 });
        let start = Instant::now();
        screen.print(&output);
        println!("  {:?}", start.elapsed());
    }
    std::fs::write(&file, &output[..1 << 20]).unwrap();
    drop(output);

    println!(
        "1 MB of it, through Windows' console, with nobody to show it, and then with a snapshot each 16 ms"
    );
    for _ in 0..RUNS {
        let session = PtySession::spawn(SpawnOpts {
            cols: 120,
            rows: 40,
            shell: Some("cmd.exe".into()),
            args: vec!["/d".into(), "/c".into(), "type".into(), file.display().to_string()],
            ..SpawnOpts::default()
        });
        let (session, start) = (session.unwrap(), Instant::now());
        while !matches!(session.recv(Duration::from_secs(60)), Some(Output::Eof)) {}
        println!("  {:?}", start.elapsed());
    }
    let before = memory();
    let mut open_ones = Vec::new();
    for _ in 0..RUNS {
        let screen = open(Size { columns: 120, rows: 40 });
        let start = Instant::now();
        run(&screen, &format!("type {} & exit", file.display()));
        let mut snapshot = Snapshot::default();
        let mut slowest = Duration::ZERO;
        while screen.ended().is_none() {
            let start = Instant::now();
            screen.snapshot(&mut snapshot);
            slowest = slowest.max(start.elapsed());
            std::thread::sleep(Duration::from_millis(16));
        }
        screen.snapshot(&mut snapshot);
        println!("  {:?}, {} lines kept, slowest snapshot {slowest:?}", start.elapsed(), snapshot.history);
        open_ones.push(screen);
    }
    println!("memory for each with 10,000 lines above it: {} KB", (memory() - before) / 1024 / RUNS);
    drop(open_ones);
    std::fs::remove_file(&file).unwrap();
    std::fs::remove_dir(&folder).unwrap();

    large();
}

/// A window over the whole of a large monitor.
fn large() {
    let screen = open(Size { columns: 300, rows: 60 });
    let before = memory();
    for piece in 0..200 {
        let text: String =
            (0..60).map(|row| format!("\x1b[3{}m{:0299}\x1b[0m\r\n", row % 8, piece * 60 + row)).collect();
        screen.print(&text);
    }
    let mut snapshot = Snapshot::default();
    screen.snapshot(&mut snapshot);
    println!("{} lines of 300 columns: {} KB", snapshot.history, (memory() - before) / 1024);
    times("a new snapshot of 300x60", || screen.snapshot(&mut Snapshot::default()));
    let mut to = 0;
    times("the same snapshot with every row changed", || {
        to = if to == 0 { 7 } else { 0 };
        screen.scroll(Scroll::To(to));
        screen.snapshot(&mut snapshot);
    });
    times("the same snapshot without a change", || screen.snapshot(&mut snapshot));
    let link = format!("\x1b]8;;https://example.com/{:0>3980}\x07", 0);
    screen.print(&format!("\x1b[2J\x1b[H{link}{}\x1b]8;;\x07", "x".repeat(300 * 60)));
    times("the same with one link of 4,000 characters in all of it", || screen.snapshot(&mut snapshot));
    let mut rows = 60;
    times("until the console has drawn for another size and a snapshot has it", || {
        rows = if rows == 60 { 50 } else { 60 };
        screen.resize(Size { columns: 300, rows });
        while snapshot.rows.len() != usize::from(rows) {
            std::thread::sleep(Duration::from_micros(100));
            screen.snapshot(&mut snapshot);
        }
    });
    // Without a shell there is no console to wait for.
    run(&screen, "exit");
    while screen.ended().is_none() {
        std::thread::sleep(Duration::from_millis(16));
    }
    for (one, other) in [(300, 200), (120, 100)] {
        let mut columns = one;
        times(&format!("from {one} to {other} columns and back, with 10,000 lines"), || {
            columns = if columns == one { other } else { one };
            screen.resize(Size { columns, rows: 60 });
        });
    }
    times("from 60 to 50 rows and back", || {
        rows = if rows == 60 { 50 } else { 60 };
        screen.resize(Size { columns: 120, rows });
    });
}

fn times(what: &str, mut work: impl FnMut()) {
    let mut times: Vec<_> = (0..40)
        .map(|_| {
            let start = Instant::now();
            work();
            let took = start.elapsed();
            std::thread::sleep(Duration::from_millis(16));
            took
        })
        .collect();
    times.sort();
    println!("{what}: median {:?}, {:?} to {:?}", times[times.len() / 2], times[0], times[times.len() - 1]);
}

fn open(size: Size) -> Screen {
    let options = SpawnOptions {
        shell: Some("cmd.exe".into()),
        args: vec!["/d".into(), "/k".into()],
        ..SpawnOptions::default()
    };
    let screen = Screen::open(options, size, || {}).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    screen
}

fn run(screen: &Screen, command: &str) {
    screen.text(command);
    screen.key(&Key::plain(Code::Enter));
}

/// What this process uses, in bytes.
fn memory() -> usize {
    let filter = format!("PID eq {}", std::process::id());
    let output =
        std::process::Command::new("tasklist").args(["/fo", "csv", "/nh", "/fi", &filter]).output().unwrap();
    let line = String::from_utf8_lossy(&output.stdout).into_owned();
    let field = line.trim().rsplit("\",\"").next().unwrap_or_default().to_owned();
    field.chars().filter(char::is_ascii_digit).collect::<String>().parse::<usize>().unwrap_or(0) * 1024
}
