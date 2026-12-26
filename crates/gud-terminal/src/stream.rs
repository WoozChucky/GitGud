//! What lies between the console's pipe and whoever shows the output.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::Output;

/// Bytes read at once, and the most that one [`Output::Data`] holds.
pub(crate) const PIECE: usize = 64 * 1024;

/// Bytes that may wait. When they are not fetched, reading stops, the
/// console's pipe fills up and the program waits, as in any other terminal.
pub(crate) const LIMIT: usize = 4 * 1024 * 1024;

/// Output that was read and not yet fetched.
#[derive(Default)]
pub(crate) struct Queue {
    waiting: Mutex<Waiting>,
    filled: Condvar,
    emptied: Condvar,
}

#[derive(Default)]
struct Waiting {
    pieces: VecDeque<Vec<u8>>,
    bytes: usize,
    ended: bool,
    given_up: bool,
    interrupted: bool,
}

impl Queue {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds output, once there is room for it.
    pub(crate) fn push(&self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        let full = |now: &mut Waiting| !now.given_up && now.bytes > 0 && now.bytes + data.len() > LIMIT;
        let mut now = self.emptied.wait_while(self.lock(), full).unwrap_or_else(PoisonError::into_inner);
        if now.given_up {
            return;
        }
        now.bytes += data.len();
        match now.pieces.back_mut() {
            Some(last) if last.len() + data.len() <= PIECE => last.extend_from_slice(data),
            _ => now.pieces.push_back(data.to_vec()),
        }
        drop(now);
        self.filled.notify_one();
    }

    /// The next output, waiting for it at most `timeout` or until
    /// [`Queue::interrupt`].
    pub(crate) fn pop(&self, timeout: Duration) -> Option<Output> {
        let nothing = |now: &mut Waiting| now.pieces.is_empty() && !now.ended && !now.interrupted;
        let (mut now, _) = self
            .filled
            .wait_timeout_while(self.lock(), timeout, nothing)
            .unwrap_or_else(PoisonError::into_inner);
        now.interrupted = false;
        let Some(piece) = now.pieces.pop_front() else {
            return now.ended.then_some(Output::Eof);
        };
        now.bytes -= piece.len();
        drop(now);
        self.emptied.notify_one();
        Some(Output::Data(piece))
    }

    /// Ends the wait in [`Queue::pop`], or the next one.
    pub(crate) fn interrupt(&self) {
        self.lock().interrupted = true;
        self.filled.notify_all();
    }

    /// Nothing comes after what waits now.
    pub(crate) fn end(&self) {
        self.lock().ended = true;
        self.filled.notify_all();
    }

    /// Forgets what waits and all that still comes, so that reading goes on
    /// and the console can close.
    pub(crate) fn give_up(&self) {
        let mut now = self.lock();
        now.given_up = true;
        now.bytes = 0;
        now.pieces = VecDeque::new();
        drop(now);
        self.emptied.notify_all();
    }

    #[cfg(test)]
    fn bytes(&self) -> usize {
        self.lock().bytes
    }
}

/// The console asks where the cursor is before it does anything else.
#[cfg(any(windows, test))]
const QUESTION: &[u8] = b"\x1b[6n";

/// Finds the console's own question in the output and takes it out. Whoever
/// shows the output would answer it a second time, and the shell takes that
/// answer for a key. Later questions come from programs and stay in.
#[cfg(any(windows, test))]
#[derive(Default)]
pub(crate) struct Question {
    /// How many of its bytes were seen at the end of the last piece.
    seen: usize,
    found: bool,
}

#[cfg(any(windows, test))]
impl Question {
    /// What to pass on of `data`, and whether the question ended in it.
    pub(crate) fn take(&mut self, data: &[u8]) -> (Vec<u8>, bool) {
        if self.found {
            return (data.to_vec(), false);
        }
        let mut out = Vec::with_capacity(data.len() + self.seen);
        for (at, &byte) in data.iter().enumerate() {
            if QUESTION.get(self.seen) != Some(&byte) {
                out.extend(self.rest());
            }
            if QUESTION.get(self.seen) != Some(&byte) {
                out.push(byte);
                continue;
            }
            self.seen += 1;
            if self.seen == QUESTION.len() {
                self.found = true;
                out.extend(data.iter().skip(at + 1));
                return (out, true);
            }
        }
        (out, false)
    }

    /// The bytes held back because they could have been its beginning.
    pub(crate) fn rest(&mut self) -> &'static [u8] {
        let seen = if self.found { 0 } else { std::mem::take(&mut self.seen) };
        QUESTION.get(..seen).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Instant;

    fn through(pieces: &[&[u8]]) -> (Vec<u8>, usize) {
        let mut question = Question::default();
        let (mut out, mut found) = (Vec::new(), 0);
        for piece in pieces {
            let (bytes, now) = question.take(piece);
            out.extend(bytes);
            found += usize::from(now);
        }
        out.extend(question.rest());
        (out, found)
    }

    #[test]
    fn the_consoles_question_is_taken_out_wherever_a_read_ends() {
        let stream = b"\x1b[?9001h\x1b[\x1b\x1b[6n\x1b[mhello\x1b[6n";
        let left = b"\x1b[?9001h\x1b[\x1b\x1b[mhello\x1b[6n".to_vec();
        assert_eq!(through(&[stream]), (left.clone(), 1));
        for cut in 0..=stream.len() {
            let (first, second) = stream.split_at(cut);
            assert_eq!(through(&[first, second]), (left.clone(), 1), "cut at {cut}");
        }
        let single: Vec<&[u8]> = stream.chunks(1).collect();
        assert_eq!(through(&single), (left, 1));
    }

    #[test]
    fn output_without_the_question_is_left_as_it_is() {
        for stream in [&b"plain"[..], b"\x1b[6", b"\x1b[61n\x1b[", b"\x1b\x1b\x1b["] {
            let single: Vec<&[u8]> = stream.chunks(1).collect();
            assert_eq!(through(&single), (stream.to_vec(), 0));
        }
    }

    #[test]
    fn a_full_queue_holds_the_reader_until_there_is_room() {
        let queue = Arc::new(Queue::default());
        let writer = {
            let queue = Arc::clone(&queue);
            std::thread::spawn(move || {
                for _ in 0..3 * LIMIT / PIECE {
                    queue.push(&[b'x'; PIECE]);
                }
                queue.end();
            })
        };
        let start = Instant::now();
        while queue.bytes() < LIMIT && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(queue.bytes(), LIMIT);
        assert!(!writer.is_finished());
        let mut got = 0;
        while let Some(Output::Data(data)) = queue.pop(Duration::from_secs(10)) {
            assert!(queue.bytes() <= LIMIT);
            got += data.len();
        }
        assert_eq!(got, 3 * LIMIT);
        assert!(matches!(queue.pop(Duration::ZERO), Some(Output::Eof)));
        assert!(matches!(queue.pop(Duration::ZERO), Some(Output::Eof)));
        writer.join().unwrap();
    }

    #[test]
    fn small_reads_are_joined_in_order() {
        let queue = Queue::default();
        let all: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
        all.chunks(1000).for_each(|chunk| queue.push(chunk));
        queue.end();
        let (mut got, mut pieces) = (Vec::new(), 0);
        while let Some(Output::Data(data)) = queue.pop(Duration::ZERO) {
            assert!(data.len() <= PIECE);
            got.extend(data);
            pieces += 1;
        }
        assert_eq!((got == all, pieces), (true, 4));
    }

    #[test]
    fn giving_up_frees_a_reader_that_waits() {
        let queue = Arc::new(Queue::default());
        let writer = {
            let queue = Arc::clone(&queue);
            std::thread::spawn(move || {
                for _ in 0..4 * LIMIT / PIECE {
                    queue.push(&[b'x'; PIECE]);
                }
                queue.end();
            })
        };
        while queue.bytes() < LIMIT {
            std::thread::sleep(Duration::from_millis(5));
        }
        queue.give_up();
        writer.join().unwrap();
        assert!(matches!(queue.pop(Duration::ZERO), Some(Output::Eof)));
    }

    #[test]
    fn waiting_for_output_ends_with_the_timeout() {
        assert!(Queue::default().pop(Duration::from_millis(20)).is_none());
    }

    #[test]
    fn waiting_for_output_can_be_interrupted() {
        let queue = Arc::new(Queue::default());
        let start = Instant::now();
        let waiting = {
            let queue = Arc::clone(&queue);
            std::thread::spawn(move || queue.pop(Duration::from_secs(60)))
        };
        queue.interrupt();
        assert!(waiting.join().unwrap().is_none());
        assert!(start.elapsed() < Duration::from_secs(30));
        // Once each, and nothing is lost by it.
        assert!(queue.pop(Duration::from_millis(20)).is_none());
        queue.push(b"output");
        queue.interrupt();
        assert!(matches!(queue.pop(Duration::ZERO), Some(Output::Data(data)) if data == b"output"));
    }
}
