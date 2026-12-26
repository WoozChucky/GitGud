//! Keeps input from being left waiting in Windows' console.
//!
//! The console looks whether there is input for a program, and only then notes
//! that the program waits for some. Input that comes in between is kept, but
//! nobody tells the program, until something else comes: typically Enter right
//! behind text, which then does nothing until another key is pressed. Nothing
//! can be done about it with the bytes that are sent, or when. Microsoft fixed
//! it in microsoft/terminal#18816, but the console of Windows 11 did not have
//! that yet in version 10.0.26100.10248.
//!
//! So shortly after the last input the terminal says once more whether it has
//! the focus. That makes the console look again. It is no key; the console
//! asks for these reports when it starts, and programs are told to ignore what
//! it makes of them (`FOCUS_EVENT`). What else was tried:
//!
//! - A key of Windows' own kind (`ESC[…_`) that is released and has no code:
//!   from then on the console keeps the Escape key back until the next one.
//! - The size it has already: the console does not look.
//! - Input that is one piece with the last: Escape and the next key would
//!   become Alt and that key, and the next piece can come too early as well.
//!
//! Not helped are programs that read escape sequences, such as vim and ssh.
//! The console does not look for them unless they ask for these reports
//! themselves, and then they would act on each, so they get none. Their next
//! key helps, as before.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How long after the last input. The console needs far less to note that a
/// program waits, and nobody sees a delay this short.
const DELAY: Duration = Duration::from_millis(50);

const FOCUSED: &[u8] = b"\x1b[I";
const NOT_FOCUSED: &[u8] = b"\x1b[O";

/// When to send the report, and which.
pub(crate) struct Wake {
    now: Mutex<State>,
    changed: Condvar,
}

struct State {
    due: Option<Instant>,
    /// The last one the interface sent. Who types has the focus.
    report: &'static [u8],
    wanted: bool,
    ended: bool,
}

impl Default for Wake {
    fn default() -> Self {
        let now = State { due: None, report: FOCUSED, wanted: false, ended: false };
        Wake { now: Mutex::new(now), changed: Condvar::new() }
    }
}

impl Wake {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Call it before `input` is written, and [`Wake::after`] behind it, both
    /// while nobody else can write.
    pub(crate) fn before(&self, input: &[u8]) {
        let mut now = self.lock();
        now.due = None;
        let known = |part: &[u8]| [FOCUSED, NOT_FOCUSED].into_iter().find(|report| *report == part);
        if let Some(report) = input.windows(FOCUSED.len()).rev().find_map(known) {
            now.report = report;
        }
    }

    pub(crate) fn after(&self, input: &[u8]) {
        let mut now = self.lock();
        if now.wanted && !is_open(input) {
            now.due = Some(Instant::now() + DELAY);
            drop(now);
            self.changed.notify_all();
        }
    }

    /// Whether the console wants reports, and the program does not.
    pub(crate) fn set_wanted(&self, wanted: bool) {
        let mut now = self.lock();
        now.wanted = wanted;
        now.due = now.due.filter(|_| wanted);
    }

    /// No more input can be sent.
    pub(crate) fn end(&self) {
        self.lock().ended = true;
        self.changed.notify_all();
    }

    /// Waits until a report may be due. `false` when there will be none.
    pub(crate) fn wait(&self) -> bool {
        let mut now = self.lock();
        loop {
            if now.ended {
                return false;
            }
            let left = now.due.map(|due| due.saturating_duration_since(Instant::now()));
            now = match left {
                Some(Duration::ZERO) => return true,
                Some(left) => self.changed.wait_timeout(now, left).unwrap_or_else(PoisonError::into_inner).0,
                None => self.changed.wait(now).unwrap_or_else(PoisonError::into_inner),
            };
        }
    }

    /// The report to write now, unless there was new input since
    /// [`Wake::wait`]. Call it while nobody else can write.
    pub(crate) fn take(&self) -> Option<&'static [u8]> {
        let mut now = self.lock();
        now.due.take_if(|due| *due <= Instant::now())?;
        Some(now.report)
    }
}

/// Whether the console may still wait for the rest of `input`: Escape, or Alt
/// and a key that is also how a sequence begins. It takes them for keys when
/// nothing follows at once, so nothing may.
fn is_open(input: &[u8]) -> bool {
    matches!(input, [.., 0x1b] | [.., 0x1b, b'[' | b'O' | b']' | b'P' | b'X' | b'^' | b'_'])
}

/// Finds out from the output who wants to know about the focus.
#[derive(Default)]
pub(crate) struct Listener {
    /// An escape sequence that is not whole yet.
    sequence: Vec<u8>,
    console: Console,
    program: bool,
}

/// What the console said when it started. It asks for its own kind of keys and
/// for these reports, one right after the other. An older one asks only for
/// the keys, and would type reports as text.
#[derive(Default, PartialEq)]
enum Console {
    #[default]
    Silent,
    /// The first of the two came just now.
    Begun(&'static [u8]),
    Wants,
    DoesNot,
}

impl Listener {
    const KEYS: &'static [u8] = b"\x1b[?9001h";
    const FOCUS: &'static [u8] = b"\x1b[?1004h";
    /// Longer ones ask for something else.
    const LONGEST: usize = 64;

    /// Takes output, and returns whether reports are welcome.
    pub(crate) fn take(&mut self, mut data: &[u8]) -> bool {
        while let Some((&byte, rest)) = data.split_first() {
            if self.sequence.is_empty() && byte != 0x1b {
                if matches!(self.console, Console::Begun(_)) {
                    self.console = Console::DoesNot;
                }
                // Most output is text.
                let next = data.iter().position(|&byte| byte == 0x1b).unwrap_or(data.len());
                data = data.get(next..).unwrap_or_default();
                continue;
            }
            data = rest;
            if byte == 0x1b {
                self.sequence.clear();
            }
            self.sequence.push(byte);
            let goes_on = match self.sequence.len() {
                1 => true,
                2 => byte == b'[',
                length => matches!(byte, 0x20..=0x3f) && length < Self::LONGEST,
            };
            if !goes_on {
                let sequence = std::mem::take(&mut self.sequence);
                self.sequence(&sequence);
            }
        }
        self.console == Console::Wants && !self.program
    }

    fn sequence(&mut self, sequence: &[u8]) {
        self.console = match std::mem::take(&mut self.console) {
            Console::Silent if sequence == Self::KEYS => Console::Begun(Self::FOCUS),
            Console::Silent if sequence == Self::FOCUS => Console::Begun(Self::KEYS),
            Console::Begun(other) if sequence == other => Console::Wants,
            Console::Begun(_) => Console::DoesNot,
            Console::Wants => {
                self.program_asks(sequence);
                Console::Wants
            }
            console => console,
        };
    }

    fn program_asks(&mut self, sequence: &[u8]) {
        let Some((&end @ (b'h' | b'l'), begin)) = sequence.split_last() else { return };
        let Some(modes) = begin.strip_prefix(b"\x1b[?") else { return };
        if modes.split(|&byte| byte == b';').any(|mode| mode == b"1004") {
            self.program = end == b'h';
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether reports are welcome after `output`, however it is cut.
    fn welcome(output: &str) -> bool {
        let whole = Listener::default().take(output.as_bytes());
        for piece in [1, 2, 3, 7] {
            let mut listener = Listener::default();
            let last = output.as_bytes().chunks(piece).map(|piece| listener.take(piece)).last();
            assert_eq!(last.unwrap_or(false), whole, "{output:?} in pieces of {piece}");
        }
        whole
    }

    #[test]
    fn only_a_console_that_asks_gets_reports() {
        assert!(welcome("\x1b[?9001h\x1b[?1004h"));
        assert!(welcome("\x1b[?9001h\x1b[?1004h\x1b[m\x1b]0;C:\\cmd.exe\x07\x1b[?25h$ dir"));
        assert!(welcome("\x1b[c\x1b[?1004h\x1b[?9001h"));
        for output in [
            "",
            "\x1b[?9001h",
            // An older console, and then a program that asks.
            "\x1b[?9001h\x1b[m\x1b[?1004h",
            "\x1b[?9001h$ \x1b[?1004h",
            "\x1b[?9001h$ \x1b[?9001h\x1b[?1004h",
            "\x1b[?1004h$ ",
            "\x1b[?1004h\x1b[?1004h",
        ] {
            assert!(!welcome(output), "{output:?}");
        }
    }

    #[test]
    fn a_program_that_asks_gets_no_more_than_there_are() {
        let begin = "\x1b[?9001h\x1b[?1004h$ vim\r\n";
        for (output, expected) in [
            ("\x1b[?1004h", false),
            ("\x1b[?1004h text \x1b[?1004l", true),
            ("\x1b[?2004;1004htext", false),
            ("\x1b[?1004;2004h\x1b[?1004;25l", true),
            ("\x1b[?1\x1b[?1004h", false),
            // None of these asks.
            ("\x1b[?10040h\x1b[1004h\x1b[?1004$p\x1b[?1004\x1b[?2004h", true),
            ("\x1b]0;?1004h\x07 [?1004h \x1b(?1004h", true),
        ] {
            assert_eq!(welcome(&format!("{begin}{output}")), expected, "{output:?}");
        }
        assert!(welcome(&format!("{begin}\x1b[{}\x1b[m", "1;".repeat(10_000))));
    }

    fn given(wake: &Wake, input: &[u8]) {
        wake.before(input);
        wake.after(input);
    }

    /// The report that follows, if any does.
    fn next(wake: &Wake) -> Option<&'static [u8]> {
        let due = wake.lock().due?;
        assert!(due <= Instant::now() + DELAY);
        wake.lock().due = Some(Instant::now());
        assert!(wake.wait());
        wake.take()
    }

    #[test]
    fn a_report_follows_input_once() {
        let wake = Wake::default();
        given(&wake, b"\r");
        assert_eq!(next(&wake), None, "nobody has asked");
        wake.set_wanted(true);
        assert_eq!(next(&wake), None, "there was no input");
        given(&wake, b"text");
        given(&wake, b"\r");
        assert_eq!(wake.take(), None, "too early");
        assert_eq!(next(&wake), Some(FOCUSED));
        assert_eq!(next(&wake), None);
        given(&wake, b"\r");
        wake.set_wanted(false);
        assert_eq!(next(&wake), None);
    }

    #[test]
    fn it_repeats_what_the_interface_said_last() {
        let wake = Wake::default();
        wake.set_wanted(true);
        for (said, report) in [
            (NOT_FOCUSED, NOT_FOCUSED),
            (b"\x1b[A", NOT_FOCUSED),
            (FOCUSED, FOCUSED),
            // The web interface joins what waits.
            (b"x\x1b[I\x1b[Oy", NOT_FOCUSED),
        ] {
            given(&wake, said);
            given(&wake, b"x");
            assert_eq!(next(&wake), Some(report));
        }
    }

    /// Together they would be another key.
    #[test]
    fn nothing_follows_the_escape_key() {
        let wake = Wake::default();
        wake.set_wanted(true);
        for input in [&b"\x1b"[..], b"text\x1b", b"\x1b[", b"\x1bO", b"\x1b\x1b"] {
            given(&wake, b"x");
            given(&wake, input);
            assert_eq!(next(&wake), None, "{input:?}");
        }
        for input in [&b"\x1b[A"[..], b"\x1bOP", b"\x1ba", b"\x1b\r", b"[", b""] {
            given(&wake, input);
            assert_eq!(next(&wake), Some(FOCUSED), "{input:?}");
        }
    }

    #[test]
    fn waiting_ends_with_the_shell() {
        let wake = Wake::default();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| wake.wait());
            wake.end();
            assert!(!waiting.join().unwrap());
        });
    }
}
