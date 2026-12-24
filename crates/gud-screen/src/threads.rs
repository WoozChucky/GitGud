//! The threads behind a terminal. One takes the output in, one passes input
//! on; the interface waits for neither.

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use alacritty_terminal::sync::FairMutex;
use gud_terminal::{Output, PtySession};

use crate::emulator::Emulator;
use crate::screen::Ended;
use crate::Size;

/// Input that waits while the program does not take any. Far more than the
/// clipboard usually holds; what goes beyond it is refused.
pub(crate) const INPUT: usize = 64 << 20;

/// The part of it that answers to the program's own questions may take. A
/// program that asks without end and never reads the answers gets no more.
pub(crate) const ANSWERS: usize = 64 << 10;

/// Bytes parsed at once.
const PIECE: usize = 512;

/// After how long the parser lets others at the grid. The interface needs it
/// for each picture.
const SLICE: Duration = Duration::from_millis(2);

/// What is on its way to the program: typed and pasted text and answers to
/// questions, in the order in which they came.
#[derive(Default)]
pub(crate) struct Input {
    waiting: Mutex<Waiting>,
    filled: Condvar,
}

#[derive(Default)]
struct Waiting {
    /// With whether it is an answer.
    pieces: VecDeque<(Vec<u8>, bool)>,
    bytes: usize,
    answers: usize,
    /// The shell all this is for; 0 when there is none.
    shell: u64,
    shells: u64,
}

impl Input {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts collecting for a new shell and returns its number.
    pub(crate) fn open(&self) -> u64 {
        let mut now = self.lock();
        let shells = now.shells + 1;
        *now = Waiting { shell: shells, shells, ..Waiting::default() };
        self.filled.notify_all();
        shells
    }

    /// Drops what waits for `shell`, and all that still comes.
    pub(crate) fn close(&self, shell: u64) {
        let mut now = self.lock();
        if now.shell == shell {
            *now = Waiting { shells: now.shells, ..Waiting::default() };
        }
        self.filled.notify_all();
    }

    /// Whether `bytes` will be sent. Not a part of them: half of a paste
    /// would be worse than nothing.
    pub(crate) fn send(&self, bytes: Vec<u8>) -> bool {
        self.push(bytes, false)
    }

    pub(crate) fn answer(&self, bytes: Vec<u8>) {
        self.push(bytes, true);
    }

    fn push(&self, bytes: Vec<u8>, answer: bool) -> bool {
        let mut now = self.lock();
        let full = if answer { now.answers + bytes.len() > ANSWERS } else { now.bytes + bytes.len() > INPUT };
        if now.shell == 0 || full {
            return false;
        }
        now.bytes += bytes.len();
        now.answers += if answer { bytes.len() } else { 0 };
        now.pieces.push_back((bytes, answer));
        drop(now);
        self.filled.notify_all();
        true
    }

    /// Waits for the next piece; `None` when the shell is gone.
    fn next(&self, shell: u64) -> Option<Vec<u8>> {
        let nothing = |now: &mut Waiting| now.shell == shell && now.pieces.is_empty();
        let mut now = self.filled.wait_while(self.lock(), nothing).unwrap_or_else(PoisonError::into_inner);
        if now.shell != shell {
            return None;
        }
        let (bytes, answer) = now.pieces.pop_front()?;
        now.bytes -= bytes.len();
        now.answers -= if answer { bytes.len() } else { 0 };
        Some(bytes)
    }

    #[cfg(test)]
    pub(crate) fn taken(&self) -> Vec<u8> {
        let mut now = self.lock();
        (now.bytes, now.answers) = (0, 0);
        now.pieces.drain(..).flat_map(|(bytes, _)| bytes).collect()
    }
}

/// What the interface and the threads share for as long as the terminal is
/// open, also when one shell follows another.
pub(crate) struct Shared {
    pub(crate) emulator: FairMutex<Emulator>,
    pub(crate) input: Arc<Input>,
    pub(crate) wake: Box<dyn Fn() + Send + Sync>,
    /// The interface was woken and has not taken a snapshot since.
    pub(crate) pending: AtomicBool,
    pub(crate) visible: AtomicBool,
}

impl Shared {
    /// Asks for one snapshot, however often this is called until it is taken.
    fn wake_if_visible(&self) {
        if self.visible.load(Ordering::Acquire) && !self.pending.swap(true, Ordering::AcqRel) {
            (self.wake)();
        }
    }

    /// The same when the interface was woken before. It may have been hidden
    /// since, and then never took the snapshot.
    pub(crate) fn wake(&self) {
        self.pending.store(true, Ordering::Release);
        (self.wake)();
    }
}

/// One shell.
pub(crate) struct Run {
    pub(crate) session: PtySession,
    pub(crate) shell: u64,
    pub(crate) closing: AtomicBool,
    pub(crate) ended: Mutex<Option<Ended>>,
}

impl Run {
    pub(crate) fn close(&self, shared: &Shared) {
        self.closing.store(true, Ordering::Release);
        shared.input.close(self.shell);
        // It fails when the shell has already ended, which is as good.
        let _ = self.session.kill();
    }

    /// Tells the console a new size.
    pub(crate) fn tell(&self, size: Size) {
        // It fails when the shell has already ended, and then nobody asks.
        let _ = self.session.resize(size.columns, size.rows);
    }

    pub(crate) fn ended(&self) -> Option<Ended> {
        *self.ended.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Passes input on until the shell is gone.
pub(crate) fn write(shared: &Shared, run: &Run) {
    while let Some(bytes) = shared.input.next(run.shell) {
        if run.session.send(&bytes).is_err() {
            return shared.input.close(run.shell);
        }
    }
}

/// Takes output in until the shell is gone. `feed` is [`Emulator::feed`],
/// except in tests.
pub(crate) fn read(shared: &Shared, run: &Run, feed: fn(&mut Emulator, &[u8])) {
    let done = catch_unwind(AssertUnwindSafe(|| {
        let mut until = None;
        loop {
            let wait = until.map_or(Duration::from_secs(3600), |until: Instant| {
                until.saturating_duration_since(Instant::now()) + Duration::from_millis(1)
            });
            match run.session.recv(wait) {
                _ if run.closing.load(Ordering::Acquire) => return,
                Some(Output::Eof) => return shared.emulator.lock().settle(),
                Some(Output::Data(bytes)) => until = take(shared, run, &bytes, feed),
                None => until = take(shared, run, &[], feed),
            }
        }
    }));
    let crashed = done.is_err();
    if crashed {
        // Whatever led to this is in the grid, and could do it again for
        // whoever draws it.
        let mut emulator = shared.emulator.lock();
        let blank = emulator.blank();
        *emulator = blank;
        drop(emulator);
        run.close(shared);
    }
    shared.input.close(run.shell);
    let ended = Ended { code: if crashed { None } else { run.session.exit_code() }, crashed };
    {
        // Together, so that no new size comes in between and then waits for a
        // console that is gone.
        let mut emulator = shared.emulator.lock();
        emulator.settle();
        *run.ended.lock().unwrap_or_else(PoisonError::into_inner) = Some(ended);
    }
    if crashed || !run.closing.load(Ordering::Acquire) {
        // Also while hidden, so that nobody waits for a shell that is gone.
        shared.wake();
    }
}

/// Parses `bytes` and wakes the interface if there is something to show.
/// Returns when to call this again even if there is no output: a picture that
/// is being drawn has to be finished by then, or a new size taken over.
fn take(shared: &Shared, run: &Run, bytes: &[u8], feed: fn(&mut Emulator, &[u8])) -> Option<Instant> {
    let mut pieces = bytes.chunks(PIECE);
    let mut more = true;
    while more && !run.closing.load(Ordering::Acquire) {
        let mut emulator = shared.emulator.lock();
        let start = Instant::now();
        while more && start.elapsed() < SLICE {
            match pieces.next() {
                Some(piece) => feed(&mut emulator, piece),
                None => more = false,
            }
        }
    }
    let mut emulator = shared.emulator.lock();
    let now = Instant::now();
    let mut news = !bytes.is_empty();
    if emulator.own.picture.is_some_and(|until| now >= until) {
        // It was not finished in time.
        emulator.own.picture = None;
        news = true;
    }
    let size = emulator.size();
    let tell = emulator.go_on(now);
    news |= emulator.size() != size;
    let (picture, awaited) = (emulator.own.picture, emulator.awaited());
    let finished = std::mem::take(&mut emulator.own.finished);
    if let Some(size) = tell {
        // Before anybody can ask for a newer one, which has to come last.
        run.tell(size);
    }
    drop(emulator);
    if finished || news && picture.is_none() {
        shared.wake_if_visible();
    }
    picture.into_iter().chain(awaited).min()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_keeps_its_order_and_ends_with_its_shell() {
        let input = Input::default();
        assert!(!input.send(b"nobody".to_vec()));
        let first = input.open();
        assert!(input.send(b"typed".to_vec()));
        input.answer(b"answer".to_vec());
        assert_eq!(input.next(first), Some(b"typed".to_vec()));
        assert_eq!(input.next(first), Some(b"answer".to_vec()));
        assert!(input.send(b"left over".to_vec()));
        let second = input.open();
        assert_eq!(input.next(first), None);
        input.close(first);
        assert!(input.send(b"new".to_vec()));
        assert_eq!(input.next(second), Some(b"new".to_vec()));
        input.close(second);
        assert_eq!(input.next(second), None);
        assert!(!input.send(b"late".to_vec()));
    }

    #[test]
    fn input_is_limited_and_answers_leave_room_for_typing() {
        let input = Input::default();
        input.open();
        for _ in 0..100_000 {
            input.answer(b"\x1b[1;1R".to_vec());
        }
        assert!(input.lock().bytes <= ANSWERS);
        assert!(input.send(vec![b'x'; INPUT - ANSWERS]));
        assert!(!input.send(vec![b'x'; ANSWERS + 1]));
        assert!(input.lock().bytes <= INPUT);
    }

    /// A real shell that says nothing, and how often the interface was woken.
    #[cfg(windows)]
    fn quiet() -> (Arc<Shared>, Arc<Run>, Arc<std::sync::atomic::AtomicUsize>) {
        use crate::{Size, Theme};
        let size = Size { columns: 20, rows: 3 };
        let input = Arc::new(Input::default());
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = Arc::clone(&woken);
        let shared = Arc::new(Shared {
            emulator: FairMutex::new(Emulator::new(size, Theme::default(), Arc::clone(&input))),
            input,
            wake: Box::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
            }),
            pending: AtomicBool::new(false),
            visible: AtomicBool::new(true),
        });
        let session = PtySession::spawn(gud_terminal::SpawnOpts {
            shell: Some("cmd.exe".into()),
            args: vec!["/d".into(), "/k".into()],
            ..Default::default()
        });
        let run = Run {
            session: session.unwrap(),
            shell: shared.input.open(),
            closing: AtomicBool::new(false),
            ended: Mutex::default(),
        };
        (shared, Arc::new(run), woken)
    }

    #[cfg(windows)]
    #[test]
    fn half_a_picture_wakes_nobody_until_it_took_too_long() {
        let (shared, run, woken) = quiet();
        let count = || woken.swap(0, Ordering::SeqCst);
        let give = |bytes: &str| {
            shared.pending.store(false, Ordering::SeqCst);
            take(&shared, &run, bytes.as_bytes(), Emulator::feed)
        };
        assert_eq!((give("text"), count()), (None, 1));
        let until = give("\x1b[?2026hhalf").unwrap();
        assert_eq!(count(), 0);
        // More of it changes nothing, however long it goes on.
        assert_eq!((give("\x1b[?2026hmore"), count()), (Some(until), 0));
        assert!(until <= Instant::now() + crate::emulator::PICTURE);
        std::thread::sleep(until.saturating_duration_since(Instant::now()));
        assert_eq!((give(""), count()), (None, 1));
        // And one that is finished in time.
        give("\x1b[?2026h");
        assert_eq!((count(), give("done\x1b[?2026l"), count()), (0, None, 1));
        // One right after the other: the first can be shown, and is whole.
        let mut snapshot = crate::Snapshot::default();
        shared.emulator.lock().snapshot(&mut snapshot, Instant::now());
        give("\x1b[?2026h");
        assert!(give("\x1b[H\x1b[2Jdone\x1b[?2026l\x1b[?2026h\x1b[Hnext").is_some());
        assert_eq!(count(), 1);
        shared.emulator.lock().snapshot(&mut snapshot, Instant::now());
        assert_eq!(crate::tests::rows(&snapshot)[0], "done");
        run.close(&shared);
    }

    #[cfg(windows)]
    #[test]
    fn a_crash_ends_the_shell_and_nothing_else() {
        let (shared, run, woken) = quiet();
        shared.visible.store(false, Ordering::SeqCst);
        shared.emulator.lock().feed(b"what led to it");
        // The shell's first output is enough.
        read(&shared, &run, |_, _| panic!("on purpose"));
        assert_eq!(run.ended(), Some(Ended { code: None, crashed: true }));
        assert_eq!(woken.load(Ordering::SeqCst), 1);
        assert!(!shared.input.send(b"typed".to_vec()));
        let mut snapshot = crate::Snapshot::default();
        shared.emulator.lock().snapshot(&mut snapshot, Instant::now());
        assert_eq!(crate::tests::rows(&snapshot), ["", "", ""]);
        assert!(matches!(run.session.recv(Duration::from_secs(20)), Some(Output::Eof)));
    }
}
