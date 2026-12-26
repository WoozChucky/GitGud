//! A shell in Windows' console, and waiting for it. Also for the tests within
//! the crate, which see more of it.
#![allow(dead_code)] // each of the two uses something else

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use gud_screen::{Code, Ended, Key, Screen, Select, Size, Snapshot, SpawnOptions, Width};

/// How long a shell may take on a busy computer.
pub const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Bell {
    rung: Mutex<usize>,
    changed: Condvar,
}

impl Bell {
    pub fn count(&self) -> usize {
        *self.rung.lock().unwrap()
    }
}

pub struct Open {
    pub screen: Screen,
    pub bell: Arc<Bell>,
}

pub fn size(columns: u16, rows: u16) -> Size {
    Size { columns, rows }
}

pub fn options(shell: &str, args: &[&str]) -> SpawnOptions {
    SpawnOptions {
        shell: Some(shell.into()),
        args: args.iter().map(|arg| arg.to_string()).collect(),
        ..SpawnOptions::default()
    }
}

pub fn open(options: SpawnOptions, size: Size) -> Open {
    let bell = Arc::new(Bell::default());
    let ring = Arc::clone(&bell);
    let wake = move || {
        *ring.rung.lock().unwrap() += 1;
        ring.changed.notify_all();
    };
    Open { screen: Screen::open(options, size, wake).unwrap(), bell }
}

/// cmd.exe with a prompt that is the same everywhere.
pub fn cmd(size: Size) -> Open {
    open(options("cmd.exe", &["/d", "/k", "prompt $$$s"]), size)
}

pub fn text(snapshot: &Snapshot) -> Vec<String> {
    let row = |row: &gud_screen::Row| {
        let cells = row.cells.iter().filter(|cell| cell.width != Width::Rest);
        cells.map(|cell| cell.character).collect::<String>().trim_end().to_owned()
    };
    snapshot.rows.iter().map(row).collect()
}

impl Open {
    pub fn rows(&self) -> Vec<String> {
        let mut snapshot = Snapshot::default();
        self.screen.snapshot(&mut snapshot);
        text(&snapshot)
    }

    /// As an interface does it: takes a snapshot whenever it is woken.
    #[track_caller]
    pub fn until(&self, mut done: impl FnMut(&[String]) -> bool) -> Vec<String> {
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
    pub fn until_ended(&self) -> Ended {
        self.until(|_| self.screen.ended().is_some());
        self.screen.ended().unwrap()
    }

    pub fn run(&self, command: &str) {
        self.screen.text(command);
        assert!(self.screen.key(&Key::plain(Code::Enter)));
    }

    /// Everything there is, history included.
    pub fn everything(&self) -> String {
        self.screen.select(Select::All);
        let text = self.screen.copy().unwrap_or_default();
        self.screen.select(Select::Clear);
        text
    }
}

/// Waits until the console has drawn everything again after a new size,
/// which nothing announces: until nothing has come for a while.
pub fn settle(open: &Open) {
    loop {
        let before = open.bell.count();
        open.rows();
        std::thread::sleep(Duration::from_millis(400));
        if open.bell.count() == before {
            return;
        }
    }
}

/// The numbers of the lines that are just `line` and a number.
pub fn numbered(text: &str) -> Vec<usize> {
    text.lines().filter_map(|line| line.strip_prefix("line ")?.trim().parse().ok()).collect()
}
