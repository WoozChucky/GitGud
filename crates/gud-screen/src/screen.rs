//! A shell with everything around it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Instant;

use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::TermMode;
use gud_terminal::{PtySession, SpawnOpts};

use crate::emulator::{focus, Emulator};
use crate::keys::{encode, shortcut, Key, Shortcut};
use crate::mouse::{Mouse, Pointer, Scroll};
use crate::select::Select;
use crate::snapshot::{Modes, Snapshot};
use crate::threads::{read, write, Input, Run, Shared};
use crate::Theme;

/// What to run. Without a shell it is the user's default one.
#[derive(Debug, Clone, Default)]
pub struct SpawnOptions {
    pub cwd: Option<PathBuf>,
    pub shell: Option<String>,
    pub args: Vec<String>,
    pub theme: Theme,
}

/// Columns and rows. Too small or too large ones become the closest that
/// works, from 2 by 2 to 2000 by 1000.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub columns: u16,
    pub rows: u16,
}

impl Size {
    pub(crate) fn usable(self) -> Size {
        Size { columns: self.columns.clamp(2, 2000), rows: self.rows.clamp(2, 1000) }
    }
}

/// How a shell ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    /// `None` when Windows did not say.
    pub code: Option<u32>,
    /// GitGud could not deal with its output and ended it. The screen is
    /// blank then.
    pub crashed: bool,
}

/// A terminal: a shell, what it printed, and what is selected in it.
///
/// Its methods return at once, whatever the shell does, so the interface can
/// call them. Those that change what is visible do not call `wake`; take a
/// new snapshot after them. Dropping it ends the shell.
pub struct Screen {
    shared: Arc<Shared>,
    run: Mutex<Arc<Run>>,
    pointer: Mutex<Pointer>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Screen {
    /// Starts a shell. `wake` is called when there is something new to show,
    /// and then not again before the next snapshot, except when the terminal
    /// is shown again or its shell has ended. That happens on another thread,
    /// or within [`Screen::set_visible`]. It must not wait for the thread that
    /// calls this terminal's methods.
    pub fn open(
        options: SpawnOptions,
        size: Size,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Screen, String> {
        let size = size.usable();
        let input = Arc::new(Input::default());
        let shared = Arc::new(Shared {
            emulator: FairMutex::new(Emulator::new(size, options.theme.clone(), Arc::clone(&input))),
            input,
            wake: Box::new(wake),
            pending: AtomicBool::new(false),
            visible: AtomicBool::new(true),
        });
        let run = start(&shared, options, size)?;
        Ok(Screen { shared, run: Mutex::new(run), pointer: Mutex::default() })
    }

    /// Starts a shell again after the last one has ended, and leaves what is
    /// there above it. Does nothing while one runs.
    pub fn restart(&self, options: SpawnOptions) -> Result<(), String> {
        let mut run = locked(&self.run);
        if run.ended().is_none() {
            return Ok(());
        }
        let size = {
            let mut emulator = self.shared.emulator.lock();
            emulator.settle();
            emulator.start_over();
            emulator.own.theme = options.theme.clone();
            emulator.size()
        };
        *run = start(&self.shared, options, size)?;
        Ok(())
    }

    /// Copies what is visible into `into`. While a program is in the middle
    /// of drawing a new picture, and says so, this is the last whole one, for
    /// at most 150 ms.
    pub fn snapshot(&self, into: &mut Snapshot) {
        // First, so that output that comes from now on wakes again.
        self.shared.pending.store(false, Ordering::Release);
        self.shared.emulator.lock().snapshot(into, Instant::now());
    }

    #[cfg(test)]
    pub(crate) fn emulator(&self) -> &FairMutex<Emulator> {
        &self.shared.emulator
    }

    pub fn modes(&self) -> Modes {
        self.shared.emulator.lock().modes()
    }

    /// Takes a key that was pressed. `false` when it was not for the shell:
    /// then it types a character, which comes as [`Screen::text`]; or it is
    /// to copy or paste, see [`shortcut`]; or it is one of Windows.
    pub fn key(&self, key: &Key) -> bool {
        let mut emulator = self.shared.emulator.lock();
        match shortcut(key, emulator.range().is_some()) {
            Some(Shortcut::Copy | Shortcut::Paste | Shortcut::Window) => return false,
            Some(page @ (Shortcut::PageUp | Shortcut::PageDown)) => {
                let pages = if page == Shortcut::PageUp { 1 } else { -1 };
                emulator.scroll(&mut locked(&self.pointer), Scroll::Pages(pages));
                return true;
            }
            None => {}
        }
        let Some(bytes) = encode(key, emulator.mode(TermMode::APP_CURSOR)) else { return false };
        self.typed(&mut emulator, bytes);
        true
    }

    /// Typed text, also from dead keys, AltGr and input methods. Keys that
    /// type none, such as Enter, come as [`Screen::key`].
    pub fn text(&self, text: &str) {
        let bytes: Vec<u8> = text.chars().filter(|c| !c.is_control()).collect::<String>().into_bytes();
        if !bytes.is_empty() {
            self.typed(&mut self.shared.emulator.lock(), bytes);
        }
    }

    /// Sends what [`crate::prepare_paste`] made of the clipboard. `false` when the
    /// shell has ended or still has too much to read.
    pub fn paste(&self, bytes: Vec<u8>) -> bool {
        self.typed(&mut self.shared.emulator.lock(), bytes)
    }

    fn typed(&self, emulator: &mut Emulator, bytes: Vec<u8>) -> bool {
        let sent = self.shared.input.send(bytes);
        if sent {
            emulator.select(Select::Clear);
            emulator.scroll(&mut locked(&self.pointer), Scroll::Bottom);
        }
        sent
    }

    /// Something the mouse did over the text, for programs that use it.
    /// `false` when this one does not, or Shift is held: then the mouse
    /// selects, see [`Screen::select`].
    pub fn mouse(&self, event: Mouse) -> bool {
        let bytes = self.shared.emulator.lock().mouse(&mut locked(&self.pointer), event);
        bytes.is_some_and(|bytes| {
            self.send(bytes);
            true
        })
    }

    pub fn scroll(&self, by: Scroll) {
        let bytes = self.shared.emulator.lock().scroll(&mut locked(&self.pointer), by);
        self.send(bytes);
    }

    fn send(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            self.shared.input.send(bytes);
        }
    }

    /// Asks for another size. Windows' console then draws everything again,
    /// and with that snapshots have the new size and `wake` is called. That
    /// takes some milliseconds, and a second at most; while a program
    /// fills the other screen, snapshots have it at once. Of sizes that come
    /// faster than the console draws, some are left out, but never the last.
    pub fn resize(&self, size: Size) {
        let size = size.usable();
        // Kept, so that the console is told in the same order.
        let run = locked(&self.run);
        let mut emulator = self.shared.emulator.lock();
        if run.ended().is_some() {
            return emulator.resize(size);
        }
        let tell = emulator.ask(size, Instant::now());
        drop(emulator);
        if let Some(size) = tell {
            run.tell(size);
            // Whoever waits for output now has to wait for the console, too.
            run.session.interrupt();
        }
    }

    /// Output does not wake anybody while the terminal is hidden. Showing it
    /// again always does, once.
    pub fn set_visible(&self, visible: bool) {
        if !self.shared.visible.swap(visible, Ordering::AcqRel) && visible {
            self.shared.wake();
        }
    }

    /// Whether what is typed goes here. Programs can ask to be told.
    pub fn focus(&self, focused: bool) {
        let mut emulator = self.shared.emulator.lock();
        if emulator.own.focused != focused {
            emulator.own.focused = focused;
            if emulator.mode(TermMode::FOCUS_IN_OUT) {
                self.send(focus(focused).into());
            }
        }
    }

    pub fn select(&self, action: Select) {
        let bytes = self.shared.emulator.lock().select(action);
        self.send(bytes.unwrap_or_default());
    }

    /// The selected text, with Windows' line ends.
    pub fn copy(&self) -> Option<String> {
        self.shared.emulator.lock().selected_text()
    }

    /// Shows a line of GitGud's own after the output, such as that the shell
    /// has ended. Not for text from elsewhere: escape sequences work in it.
    pub fn print(&self, text: &str) {
        for piece in text.as_bytes().chunks(512) {
            self.shared.emulator.lock().feed(piece);
        }
    }

    /// How the shell ended; `None` while it runs.
    pub fn ended(&self) -> Option<Ended> {
        locked(&self.run).ended()
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        locked(&self.run).close(&self.shared);
    }
}

fn start(shared: &Arc<Shared>, options: SpawnOptions, size: Size) -> Result<Arc<Run>, String> {
    let session = PtySession::spawn(SpawnOpts {
        cols: size.columns,
        rows: size.rows,
        cwd: options.cwd,
        shell: options.shell,
        args: options.args,
    })
    .map_err(|error| format!("{error:#}"))?;
    let run = Arc::new(Run {
        session,
        shell: shared.input.open(),
        closing: AtomicBool::new(false),
        ended: Mutex::default(),
    });
    let output = |shared: &Shared, run: &Run| read(shared, run, Emulator::feed);
    let started = spawn("terminal output", shared, &run, output)
        .and_then(|()| spawn("terminal input", shared, &run, write));
    if let Err(error) = started {
        run.close(shared);
        return Err(error.to_string());
    }
    Ok(run)
}

fn spawn(name: &str, shared: &Arc<Shared>, run: &Arc<Run>, work: fn(&Shared, &Run)) -> std::io::Result<()> {
    let (shared, run) = (Arc::clone(shared), Arc::clone(run));
    thread::Builder::new().name(name.into()).spawn(move || work(&shared, &run)).map(drop)
}
