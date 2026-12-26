//! A server on this computer that announces GitGud 2.0.0 and has a file for it,
//! signed with a key that was thrown away. For the tests of whoever updates.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::json;

use crate::Updater;

pub const VERSION: &str = "2.0.0";
/// The one before it, see [`Feed::go_back`].
pub const OLD_VERSION: &str = "1.0.0";
const KEY: &str = include_str!("../tests/fixtures/key.pub");
/// No program, although it begins like one: Windows does not start it.
const FILE: &[u8] = include_bytes!("../tests/fixtures/new.bin");
const SIGNATURE: &str = include_str!("../tests/fixtures/new.sig");
const OLD_FILE: &[u8] = include_bytes!("../tests/fixtures/old.bin");
const OLD_SIGNATURE: &str = include_str!("../tests/fixtures/old.sig");
/// A test that forgets to let go must not hang.
const LIMIT: Duration = Duration::from_secs(20);

#[derive(Default)]
struct State {
    asked: Vec<String>,
    is_held: bool,
    is_offline: bool,
    is_old: bool,
}

#[derive(Clone)]
pub struct Feed {
    base: String,
    state: Arc<(Mutex<State>, Condvar)>,
}

impl Feed {
    pub fn serve() -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let feed = Self { base: format!("http://{}", listener.local_addr()?), state: Arc::default() };
        let answers = feed.clone();
        std::thread::spawn(move || {
            for connection in listener.incoming().flatten() {
                let feed = answers.clone();
                // Whoever asked may have hung up.
                std::thread::spawn(move || drop(feed.answer(connection)));
            }
        });
        Ok(feed)
    }

    /// The updater of a GitGud of the version `current`.
    pub fn updater(&self, current: &str) -> Updater {
        Updater::new(current).with_feed(&format!("{}/feed", self.base), KEY)
    }

    /// How often the feed was read, and how often the file.
    pub fn asked(&self) -> [usize; 2] {
        let state = self.state();
        ["/feed", "/file"].map(|path| state.asked.iter().filter(|asked| *asked == path).count())
    }

    /// Half of the file comes, and the rest once this is false again.
    pub fn hold(&self, hold: bool) {
        self.state().is_held = hold;
        self.state.1.notify_all();
    }

    /// Hangs up on everybody.
    pub fn go_offline(&self, offline: bool) {
        self.state().is_offline = offline;
    }

    /// As it was before the version 2.0.0 came out.
    pub fn go_back(&self, back: bool) {
        self.state().is_old = back;
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn answer(&self, mut connection: TcpStream) -> std::io::Result<()> {
        let lines = BufReader::new(connection.try_clone()?).lines();
        let request: Vec<String> = lines.map_while(Result::ok).take_while(|line| !line.is_empty()).collect();
        let path = request.first().and_then(|line| line.split(' ').nth(1)).unwrap_or_default();
        self.state().asked.push(path.into());
        if self.state().is_offline {
            return Ok(());
        }
        let (version, content, signature) = match self.state().is_old {
            false => (VERSION, FILE, SIGNATURE),
            true => (OLD_VERSION, OLD_FILE, OLD_SIGNATURE),
        };
        let file = json!({ "url": format!("{}/file", self.base), "signature": signature });
        let feed = json!({ "version": version, "platforms": { "windows-x86_64": file } }).to_string();
        let body = if path == "/file" { content } else { feed.as_bytes() };
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        connection.write_all(head.as_bytes())?;
        let (first, rest) = body.split_at(body.len() / 2);
        connection.write_all(first)?;
        if path == "/file" {
            let held = self.state();
            drop(self.state.1.wait_timeout_while(held, LIMIT, |state| state.is_held));
        }
        connection.write_all(rest)
    }
}
