//! One shell and what the user does with it: keys, mouse, clipboard, and the
//! times at which it starts and ends.

use std::cell::RefCell;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::StreamExt as _;
use gpui::{
    div, prelude::*, px, App, Bounds, ClipboardEntry, ClipboardItem, Context, CursorStyle, DispatchPhase,
    Entity, EntityInputHandler, FocusHandle, Focusable, Hitbox, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, ScrollDelta, ScrollEvent, SharedString, Subscription,
    Task, UTF16Selection, Window,
};
use gpui_base::TestSupportExt as _;
use gud_screen::{
    drag_scroll, encode, prepare_paste, shortcut, Action, Button, Code, Cursor, Ended, Key, Link, Modifiers,
    Mouse, Paste, Screen, Scroll, Select, Shape, Shortcut, Size, Snapshot, SpawnOptions, Spot, Theme, Width,
};

use super::element::{Caret, Grid, Looks, Picture};
use super::keys;
use super::place::{Bar, Place};
use super::question::Question;
use super::texts::own;
use crate::app::{actions, settings, tell_error};
use crate::overlay::{self, Menu, MenuItem};
use crate::shell::opens_terminal;
use crate::texts::{texts, Translate as _};
use crate::theme::tokens;
use crate::ui::mono;

/// Bindings of the terminal have this name.
pub(super) const CONTEXT: &str = "Terminal";

/// The cursor is there for this long, and then gone for as long.
const BLINK: Duration = Duration::from_millis(500);
/// How long the scrollbar stays after something scrolled.
const BAR_STAYS: Duration = Duration::from_millis(500);
/// How often the text scrolls while the mouse selects above or below it.
const DRAG_STEP: Duration = Duration::from_millis(50);
/// A click with Alt that takes longer moves nothing.
const CLICK: Duration = Duration::from_millis(500);
/// Another program can have the clipboard open for a moment.
const COPY_TRIES: usize = 5;
const COPY_AGAIN: Duration = Duration::from_millis(20);
/// Keys kept for a shell that is still starting.
const EARLY: usize = 4096;

/// Typed before the shell was there.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Early {
    Key(Key),
    Text(String),
    Paste(Vec<u8>),
}

/// What the left button does here while it is down.
enum Pressed {
    /// It selects.
    Select { since: Instant, alt: bool, link: Option<Link>, scroll: Option<Task<()>> },
    /// It holds the scrollbar, this far below its upper end.
    Bar(Pixels),
}

pub(super) struct ScreenView {
    folder: String,
    focus: FocusHandle,
    pub(super) screen: Option<Arc<Screen>>,
    /// While a shell is on its way.
    pub(super) starting: Option<Task<()>>,
    /// As soon as it is known how much room there is.
    needs_shell: bool,
    /// Counts them, so that nothing meant for one arrives in the next.
    shells: u64,
    pub(super) early: Vec<Early>,
    /// Its end was shown.
    is_over: bool,
    /// Why there is none.
    pub(super) failure: Option<SharedString>,
    pub(super) picture: Rc<RefCell<Picture>>,
    pub(super) place: Option<Place>,
    pub(super) size: Option<Size>,
    is_visible: bool,
    /// What is typed goes here: the terminal has the focus, and its window too.
    is_focused: bool,
    blink: Option<Task<()>>,
    is_lit: bool,
    composing: String,
    pressed: Option<Pressed>,
    /// Buttons that are down and that the program was told of. It has to hear
    /// when each goes up.
    told: Vec<Button>,
    mouse: Point<Pixels>,
    is_hovered: bool,
    link: Option<Link>,
    /// The scrollbar is shown for a moment.
    scrolled: Option<Task<()>>,
    pub(super) wake: UnboundedSender<()>,
    _wakes: Task<()>,
    _changes: [Subscription; 4],
}

impl ScreenView {
    pub(super) fn new(folder: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let changes = [
            cx.on_focus(&focus, window, Self::update_focus),
            cx.on_blur(&focus, window, Self::update_focus),
            cx.observe_window_activation(window, Self::update_focus),
            // Its programs end with GitGud.
            cx.on_app_quit(|this, _| {
                this.end();
                async {}
            }),
        ];
        let (wake, mut wakes) = unbounded();
        let hear = cx.spawn(async move |this, cx| {
            while wakes.next().await.is_some() {
                if this.update(cx, Self::on_wake).is_err() {
                    return;
                }
            }
        });
        Self {
            folder,
            focus,
            screen: None,
            starting: None,
            needs_shell: false,
            shells: 0,
            early: Vec::new(),
            is_over: false,
            failure: None,
            picture: Rc::default(),
            place: None,
            size: None,
            is_visible: false,
            is_focused: false,
            blink: None,
            is_lit: true,
            composing: String::new(),
            pressed: None,
            told: Vec::new(),
            mouse: Point::default(),
            is_hovered: false,
            link: None,
            scrolled: None,
            wake,
            _wakes: hear,
            _changes: changes,
        }
    }

    // ---- the shell ----

    /// The panel shows this one now. A shell that has ended is followed by a new
    /// one, below what is there.
    pub(super) fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_visible = true;
        if self.starting.is_none() {
            match &self.screen {
                Some(screen) => {
                    screen.set_visible(true);
                    self.needs_shell = screen.ended().is_some();
                }
                None => self.needs_shell = true,
            }
        }
        if self.needs_shell {
            // It is about to be tried again, and what is typed now is for it.
            self.failure = None;
        }
        if !overlay::is_open(cx) {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    /// The shell goes on.
    pub(super) fn hide(&mut self, cx: &mut Context<Self>) {
        // Nobody hears of the mouse from now on.
        self.release_told(self.mouse, gpui::Modifiers::default());
        self.is_visible = false;
        if std::mem::take(&mut self.needs_shell) {
            // No shell comes for this.
            self.early.clear();
        }
        (self.blink, self.pressed, self.scrolled) = (None, None, None);
        self.is_hovered = false;
        self.composing.clear();
        if let Some(screen) = &self.screen {
            screen.set_visible(false);
        }
        cx.notify();
    }

    /// Ends the shell and forgets what it printed.
    pub(super) fn end(&mut self) {
        (self.screen, self.starting, self.failure) = (None, None, None);
        self.needs_shell = false;
        self.is_over = false;
        self.shells += 1;
        self.early.clear();
        self.told.clear();
        if let Ok(mut picture) = self.picture.try_borrow_mut() {
            picture.snapshot = Snapshot::default();
        }
    }

    fn start(&mut self, size: Size, cx: &mut Context<Self>) {
        self.needs_shell = false;
        self.is_over = false;
        self.failure = None;
        self.shells += 1;
        let folder = PathBuf::from(&self.folder);
        // Nothing but blanks is the shell of Windows too.
        let shell = settings(cx).terminal_shell.clone();
        let (before, wake) = (self.screen.clone(), self.wake.clone());
        // Finding the shell and starting it takes a moment.
        let work = cx.background_executor().spawn(async move {
            let cwd = folder.is_dir().then_some(folder);
            let options = SpawnOptions { cwd, shell, args: Vec::new(), theme: Theme::default() };
            match before {
                Some(screen) => screen.restart(options).map(|()| screen),
                None => {
                    let wake = move || _ = wake.unbounded_send(());
                    Screen::open(options, size, wake).map(Arc::new)
                }
            }
        });
        self.starting = Some(cx.spawn(async move |this, cx| {
            let started = work.await;
            let _ = this.update(cx, |this, cx| this.has_started(started, cx));
        }));
    }

    pub(super) fn has_started(&mut self, started: Result<Arc<Screen>, String>, cx: &mut Context<Self>) {
        self.starting = None;
        cx.notify();
        let screen = match started {
            Ok(screen) => screen,
            Err(error) => {
                self.early.clear();
                self.is_over = true;
                // What another program said must not be taken for commands.
                let error = error.replace(|letter: char| letter.is_control(), " ");
                let text = texts(cx).with("terminal.startFailed", &[("error", &error)]);
                match &self.screen {
                    Some(screen) => screen.print(&format!("{text}\r\n")),
                    None => self.failure = Some(text.into()),
                }
                return;
            }
        };
        if let Some(size) = self.size {
            screen.resize(size);
        }
        screen.set_visible(self.is_visible);
        screen.focus(self.is_focused);
        for early in std::mem::take(&mut self.early) {
            match early {
                Early::Key(key) => _ = screen.key(&key),
                Early::Text(text) => screen.text(&text),
                Early::Paste(bytes) => _ = screen.paste(bytes),
            }
        }
        self.screen = Some(screen);
        self.look_for_end(cx);
    }

    /// The shell has something to show, or has ended.
    fn on_wake(&mut self, cx: &mut Context<Self>) {
        // While another one starts, its end looks again.
        if self.starting.is_none() {
            self.look_for_end(cx);
        }
        if self.is_visible {
            cx.notify();
        }
    }

    fn look_for_end(&mut self, cx: &mut Context<Self>) {
        let Some(screen) = self.screen.as_ref().filter(|_| !self.is_over) else { return };
        let Some(ended) = screen.ended() else { return };
        self.is_over = true;
        if ended.crashed {
            gud_app::problems::note("the output of a terminal could not be dealt with");
        }
        screen.print(&format!("\r\n\x1b[90m[{}]\x1b[0m\r\n", how_it_ended(ended, cx)));
    }

    /// The one that can be told something now.
    fn running(&self) -> Option<&Arc<Screen>> {
        self.screen.as_ref().filter(|_| self.starting.is_none() && !self.needs_shell)
    }

    // ---- drawing ----

    /// Told by the element, which knows its size.
    pub(super) fn set_place(&mut self, place: Place, cx: &mut Context<Self>) {
        self.place = Some(place);
        let Some(size) = place.cells() else { return };
        let changed = self.size.replace(size) != Some(size);
        if self.needs_shell && self.is_visible {
            self.start(size, cx);
        } else if let Some(screen) = self.running().filter(|_| changed) {
            screen.resize(size);
            // It may have the new size already.
            if let Ok(mut picture) = self.picture.try_borrow_mut() {
                screen.snapshot(&mut picture.snapshot);
            }
        }
    }

    fn update_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.focus.is_focused(window) && window.is_window_active();
        if focused == self.is_focused {
            return;
        }
        self.is_focused = focused;
        self.is_lit = true;
        if let Some(screen) = self.running() {
            screen.focus(focused);
        }
        // GPUI is drawing now, and would forget that this has to be drawn again.
        let this = cx.weak_entity();
        cx.defer(move |cx| _ = this.update(cx, |_, cx| cx.notify()));
    }

    /// Takes over what is new, before it is drawn.
    fn look(&mut self, cx: &mut Context<Self>) {
        let Ok(mut picture) = self.picture.try_borrow_mut() else { return };
        let snapshot = &mut picture.snapshot;
        let before = (snapshot.history, snapshot.offset);
        match &self.screen {
            Some(screen) => screen.snapshot(snapshot),
            // An empty screen, until there is a shell.
            None => {
                let shape = Shape::Block;
                let colour = Theme::default().cursor;
                let cursor = Cursor { row: 0, column: 0, wide: false, shape, blinking: true, colour };
                snapshot.cursor = self.failure.is_none().then_some(cursor);
            }
        }
        let has_scrolled = before != (snapshot.history, snapshot.offset);
        let blinks =
            self.is_visible && self.is_focused && snapshot.cursor.is_some_and(|cursor| cursor.blinking);
        drop(picture);
        if has_scrolled {
            self.show_bar(cx);
        }
        if blinks != self.blink.is_some() {
            self.is_lit = true;
            self.blink = blinks.then(|| Self::blink(cx));
        }
    }

    fn blink(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(BLINK).await;
            let turn = |this: &mut Self, cx: &mut Context<Self>| {
                this.is_lit = !this.is_lit;
                cx.notify();
            };
            if this.update(cx, turn).is_err() {
                return;
            }
        })
    }

    fn show_bar(&mut self, cx: &mut Context<Self>) {
        self.scrolled = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BAR_STAYS).await;
            let _ = this.update(cx, |this, cx| {
                this.scrolled = None;
                cx.notify();
            });
        }));
    }

    fn with_snapshot<R>(&self, look: impl FnOnce(&Snapshot) -> R) -> Option<R> {
        self.picture.try_borrow().ok().map(|picture| look(&picture.snapshot))
    }

    pub(super) fn looks(&self, window: &Window) -> Looks {
        let caret = match (self.is_focused, self.blink.is_some() && !self.is_lit) {
            (false, _) => Caret::Hollow,
            (true, true) => Caret::Hidden,
            (true, false) => Caret::Solid,
        };
        let on_bar = self.is_hovered && self.is_on_bar(self.mouse);
        let bar = match self.pressed {
            Some(Pressed::Bar(_)) => Some(0.5),
            _ if on_bar => Some(0.4),
            _ => (self.is_hovered || self.scrolled.is_some()).then_some(0.2),
        };
        let uses_mouse = self.with_snapshot(|snapshot| snapshot.modes.mouse).unwrap_or_default();
        let pointer = if on_bar || matches!(self.pressed, Some(Pressed::Bar(_))) {
            CursorStyle::Arrow
        } else if self.link.is_some() {
            CursorStyle::PointingHand
        } else if uses_mouse {
            CursorStyle::Arrow
        } else if window.modifiers().alt {
            CursorStyle::Crosshair
        } else {
            CursorStyle::IBeam
        };
        Looks { caret, composing: self.composing.clone(), bar, pointer, link: self.link.clone() }
    }

    /// What is visible, a line for each row.
    pub(super) fn text(&self) -> String {
        let row = |row: &gud_screen::Row| {
            let cells = row.cells.iter().filter(|cell| cell.width != Width::Rest);
            cells.map(|cell| cell.character).collect::<String>().trim_end().to_owned()
        };
        let rows = |snapshot: &Snapshot| snapshot.rows.iter().map(row).collect::<Vec<_>>().join("\n");
        self.with_snapshot(rows).unwrap_or_default().trim_end().to_owned()
    }

    // ---- keys and text ----

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        // Something of the keyboard types a character: that comes as text. And
        // the key that hides the panel is not the shell's.
        if event.prefer_character_input || opens_terminal(stroke) || keys::is_on_pad(stroke) {
            return;
        }
        let taken = if stroke.key == "menu" {
            self.open_menu(self.cursor_corner(), window, cx);
            true
        } else {
            keys::key(stroke).is_some_and(|key| self.press_key(key, window, cx))
        };
        if taken {
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    /// Whether the key was for the terminal.
    fn press_key(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(screen) = self.running().cloned() else { return self.press_early(key, window, cx) };
        if screen.key(&key) {
            self.has_typed(cx);
            return true;
        }
        // It was not for the program, so something is selected or none of these.
        match shortcut(&key, true) {
            Some(Shortcut::Copy) => {
                let copied = self.copy(cx);
                // Only blanks were selected: then it interrupts.
                if !copied && !key.shift && key.code != Code::Insert {
                    self.clear_selection(cx);
                    screen.key(&key);
                    self.has_typed(cx);
                }
                true
            }
            Some(Shortcut::Paste) => {
                self.paste(window, cx);
                true
            }
            _ => false,
        }
    }

    fn press_early(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match shortcut(&key, false) {
            Some(Shortcut::Window) => false,
            Some(Shortcut::Paste) => {
                self.paste(window, cx);
                true
            }
            Some(_) => true,
            None if encode(&key, false).is_some() => {
                self.keep(Early::Key(key));
                true
            }
            None => false,
        }
    }

    fn keep(&mut self, early: Early) {
        if self.failure.is_none() && self.early.len() < EARLY {
            self.early.push(early);
        }
    }

    fn write(&mut self, text: &str, cx: &mut Context<Self>) {
        match self.running() {
            Some(screen) => screen.text(text),
            None => self.keep(Early::Text(text.to_owned())),
        }
        self.has_typed(cx);
    }

    /// The cursor shows itself, and typing ends the selection and leads to the
    /// last line. What the shell makes of it comes by itself.
    fn has_typed(&mut self, cx: &mut Context<Self>) {
        let shows = self.with_snapshot(|snapshot| snapshot.selected.is_some() || snapshot.offset > 0);
        if shows == Some(true) || !self.is_lit {
            cx.notify();
        }
        self.is_lit = true;
        if self.blink.is_some() {
            self.blink = Some(Self::blink(cx));
        }
    }

    /// Whether there was something to copy. The selection goes when it is on the
    /// clipboard.
    fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        self.copy_with(put_on_clipboard, cx)
    }

    pub(super) fn copy_with(&mut self, put: fn(&str, &mut App) -> bool, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.running().and_then(|screen| screen.copy()) else { return false };
        if put(&text, cx) {
            self.clear_selection(cx);
            return true;
        }
        let shell = self.shells;
        cx.spawn(async move |this, cx| {
            for _ in 0..COPY_TRIES {
                cx.background_executor().timer(COPY_AGAIN).await;
                let again = this.update(cx, |this, cx| {
                    let is_there = put(&text, cx);
                    if is_there && this.shells == shell {
                        this.clear_selection(cx);
                    }
                    is_there
                });
                if again.unwrap_or(true) {
                    return;
                }
            }
            // It is still selected, for another try.
            cx.update(|cx| tell_error(cx.t("toasts.copyRefused"), cx));
        })
        .detach();
        true
    }

    fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(screen) = self.running() {
            screen.select(Select::Clear);
            cx.notify();
        }
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        if let Some(screen) = self.running() {
            screen.select(Select::All);
            cx.notify();
        }
    }

    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entries = cx.read_from_clipboard().map(|item| item.entries).unwrap_or_default();
        // Files are no text, although GPUI would make some of them.
        let text = entries.iter().find_map(|entry| match entry {
            ClipboardEntry::String(text) => Some(text.text().as_str()),
            _ => None,
        });
        let Some(text) = text.filter(|text| !text.is_empty()) else { return };
        let bracketed = self.running().is_some_and(|screen| screen.modes().bracketed_paste);
        match prepare_paste(text, bracketed) {
            Paste::Send(bytes) => self.send(bytes, cx),
            Paste::Ask { lines, bytes } => {
                let own = own(cx);
                let question = Question {
                    title: own.paste(lines),
                    hint: Some(own.paste_hint.into()),
                    what: preview(&bytes).into(),
                    confirm: cx.t("edit.paste"),
                };
                let shell = self.shells;
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(answer) = cx.update(|window, cx| question.ask(window, cx)) else { return };
                    if answer.await {
                        let _ = this.update(cx, |this, cx| {
                            if this.shells == shell {
                                this.send(bytes, cx);
                            }
                        });
                    }
                })
                .detach();
            }
        }
    }

    pub(super) fn send(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        match self.running() {
            None => self.keep(Early::Paste(bytes)),
            Some(screen) if !screen.paste(bytes) && screen.ended().is_none() => {
                tell_error(own(cx).paste_refused, cx);
            }
            Some(_) => {}
        }
        self.has_typed(cx);
    }

    fn cursor_corner(&self) -> Point<Pixels> {
        let cursor = self.with_snapshot(|snapshot| snapshot.cursor).flatten();
        let (row, column) = cursor.map_or((0, 0), |cursor| (cursor.row + 1, cursor.column));
        self.place.map_or(Point::default(), |place| place.corner(row, column))
    }

    fn open_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let can_copy = self.running().is_some_and(|screen| screen.copy().is_some());
        type Pick = fn(&mut ScreenView, &mut Window, &mut Context<ScreenView>);
        let item = |label: &'static str, pick: Pick, cx: &mut Context<Self>| {
            let this = cx.weak_entity();
            MenuItem::new(cx.t(label), move |window, cx| {
                let _ = this.update(cx, |this, cx| pick(this, window, cx));
            })
        };
        let copy = item("edit.copy", |this, _, cx| _ = this.copy(cx), cx).disabled(!can_copy);
        let paste = item("edit.paste", Self::paste, cx).disabled(self.is_over);
        let all = item("edit.selectAll", |this, _, cx| this.select_all(cx), cx).separated();
        let menu = Menu::new(at, vec![copy, paste, all]);
        window.defer(cx, move |window, cx| _ = overlay::open_menu(menu, window, cx));
    }

    // ---- the mouse ----

    /// What the element hears of the mouse until the next frame.
    pub(super) fn listen(view: &Entity<Self>, hitbox: &Hitbox, window: &mut Window) {
        let (this, over) = (view.downgrade(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && over.is_hovered(window) {
                let _ = this.update(cx, |this, cx| this.on_press(event, window, cx));
            }
        });
        let (this, over) = (view.downgrade(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                let is_over = over.is_hovered(window);
                let _ = this.update(cx, |this, cx| this.on_move(event, is_over, window, cx));
            }
        });
        let this = view.downgrade();
        // First, because whatever is there must not keep it from the terminal.
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                let _ = this.update(cx, |this, cx| this.on_release(event, window, cx));
            }
        });
        let (this, over) = (view.downgrade(), hitbox.clone());
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && over.should_handle_scroll(window) {
                let _ = this.update(cx, |this, cx| this.on_wheel(event, cx));
                cx.stop_propagation();
            }
        });
    }

    fn mouse(&self, action: Action, at: Point<Pixels>, held: gpui::Modifiers) -> Option<Mouse> {
        let (at, spot) = self.on_text(at)?;
        let (x, y) = self.place?.pixel(at);
        let row = u16::try_from(spot.row).ok()?;
        Some(Mouse { action, column: spot.column, row, x, y, modifiers: modifiers(held) })
    }

    /// The closest place a program knows.
    fn on_text(&self, at: Point<Pixels>) -> Option<(Point<Pixels>, Spot)> {
        let place = self.place?;
        let (columns, rows) = self.with_snapshot(|snapshot| (snapshot.columns, snapshot.rows.len()))?;
        let at = place.within(at, columns, rows);
        Some((at, place.spot(at)))
    }

    /// Whether the program took it.
    fn tell_mouse(&self, action: Action, at: Point<Pixels>, held: gpui::Modifiers) -> bool {
        let uses = self.with_snapshot(|snapshot| snapshot.modes.mouse).unwrap_or_default();
        let screen = self.running().filter(|_| uses);
        screen.zip(self.mouse(action, at, held)).is_some_and(|(screen, mouse)| screen.mouse(mouse))
    }

    /// All buttons are up now.
    fn release_told(&mut self, at: Point<Pixels>, held: gpui::Modifiers) {
        for button in std::mem::take(&mut self.told) {
            self.tell_mouse(Action::Release(button), at, held);
        }
    }

    fn bar(&self) -> Option<(Bar, usize)> {
        let place = self.place?;
        let (rows, history, offset) =
            self.with_snapshot(|snapshot| (snapshot.rows.len(), snapshot.history, snapshot.offset))?;
        Some((Bar::new(&place, rows, history)?, offset))
    }

    fn is_on_bar(&self, at: Point<Pixels>) -> bool {
        self.bar().is_some_and(|(bar, _)| bar.has(at))
    }

    fn link_at(&self, at: Point<Pixels>) -> Option<Link> {
        let spot = self.place?.spot(at);
        let row = usize::try_from(spot.row).ok()?;
        self.with_snapshot(|snapshot| {
            let cell = snapshot.rows.get(row)?.cells.get(usize::from(spot.column))?;
            cell.more.as_ref()?.link.clone()
        })?
    }

    fn on_press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(button) = button(event.button) else { return };
        self.focus.focus(window, cx);
        self.mouse = event.position;
        let (at, held) = (event.position, event.modifiers);
        if button == Button::Left {
            if let Some((bar, offset)) = self.bar().filter(|(bar, _)| bar.has(at)) {
                self.pressed = Some(Pressed::Bar(bar.grab(at, offset)));
                return self.drag_bar(cx);
            }
        }
        if self.tell_mouse(Action::Press(button), at, held) {
            if !self.told.contains(&button) {
                self.told.push(button);
            }
            return;
        }
        match button {
            Button::Left => self.start_selecting(event, cx),
            Button::Right => self.open_menu(at, window, cx),
            Button::Middle => {}
        }
    }

    fn start_selecting(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some((screen, place)) = self.running().zip(self.place) else { return };
        let (at, held) = (place.spot(event.position), event.modifiers);
        let uses_mouse = self.with_snapshot(|snapshot| snapshot.modes.mouse).unwrap_or_default();
        screen.select(if held.shift && !uses_mouse {
            Select::Extend { at }
        } else {
            let clicks = ((event.click_count.max(1) - 1) % 3 + 1) as u8;
            Select::Press { at, clicks, block: held.alt }
        });
        self.pressed = Some(Pressed::Select {
            since: Instant::now(),
            alt: held.alt,
            link: self.link_at(event.position).filter(|_| event.click_count == 1),
            scroll: None,
        });
        cx.notify();
    }

    fn on_move(
        &mut self,
        event: &MouseMoveEvent,
        is_over: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (before, at) = (std::mem::replace(&mut self.mouse, event.position), event.position);
        // The buttons went up where nobody saw it.
        if event.pressed_button.is_none() {
            self.release_told(at, event.modifiers);
            self.release(at, window, cx);
        }
        // Of several buttons a program hears of the first in this order.
        let first = self.told.iter().copied().min_by_key(|button| *button as u8);
        let is_free = self.pressed.is_none() && self.told.is_empty();
        match self.pressed {
            Some(Pressed::Select { .. }) => self.drag_selection(cx),
            Some(Pressed::Bar(_)) => self.drag_bar(cx),
            None => {}
        }
        if first.is_some() || is_free && is_over {
            self.tell_mouse(Action::Move(first), at, event.modifiers);
        }
        let link = self.link_at(at).filter(|_| is_over && is_free);
        let is_new = link.as_ref().map(Link::id) != self.link.as_ref().map(Link::id);
        let was_on_bar = self.is_hovered && self.is_on_bar(before);
        let is_on_bar = is_over && self.is_on_bar(at);
        if is_new || is_over != self.is_hovered || was_on_bar != is_on_bar {
            cx.notify();
        }
        (self.link, self.is_hovered) = (link, is_over);
    }

    fn drag_bar(&mut self, cx: &mut Context<Self>) {
        let Some(Pressed::Bar(grab)) = self.pressed else { return };
        let (Some((bar, _)), Some(screen)) = (self.bar(), self.running()) else { return };
        screen.scroll(Scroll::To(bar.offset(self.mouse.y - grab)));
        cx.notify();
    }

    fn drag_selection(&mut self, cx: &mut Context<Self>) {
        let Some((screen, place)) = self.running().zip(self.place) else { return };
        screen.select(Select::Drag { at: place.spot(self.mouse) });
        let outside = place.outside(self.mouse);
        if let Some(Pressed::Select { scroll, .. }) = &mut self.pressed {
            if outside == 0. {
                *scroll = None;
            } else if scroll.is_none() {
                *scroll = Some(cx.spawn(async move |this, cx| loop {
                    cx.background_executor().timer(DRAG_STEP).await;
                    if this.update(cx, Self::scroll_selection).is_err() {
                        return;
                    }
                }));
            }
        }
        cx.notify();
    }

    fn scroll_selection(&mut self, cx: &mut Context<Self>) {
        let Some((screen, place)) = self.running().zip(self.place) else { return };
        screen.scroll(Scroll::Lines(drag_scroll(place.outside(self.mouse))));
        screen.select(Select::Drag { at: place.spot(self.mouse) });
        cx.notify();
    }

    fn on_release(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(button) = button(event.button) else { return };
        if let Some(at) = self.told.iter().position(|told| *told == button) {
            self.told.remove(at);
            self.tell_mouse(Action::Release(button), event.position, event.modifiers);
        } else if button == Button::Left {
            self.release(event.position, window, cx);
        }
    }

    /// The left button is up now.
    fn release(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        match self.pressed.take() {
            Some(Pressed::Select { since, alt, link, .. }) => {
                let Some((screen, place)) = self.running().zip(self.place) else { return };
                if alt && since.elapsed() < CLICK {
                    screen.select(Select::MoveCursor { at: place.spot(at) });
                }
                let same = link.filter(|link| self.link_at(at).is_some_and(|now| now.id() == link.id()));
                if let Some(link) = same.filter(|_| screen.copy().is_none()) {
                    ask_to_open(link, window, cx);
                }
                cx.notify();
            }
            Some(Pressed::Bar(_)) => cx.notify(),
            None => {}
        }
    }

    fn on_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some((screen, place)) = self.running().zip(self.place) else { return };
        let Some((at, spot)) = self.on_text(event.position) else { return };
        let lines = match event.delta {
            ScrollDelta::Lines(lines) => lines.y,
            ScrollDelta::Pixels(pixels) => pixels.y / place.cell.height,
        };
        let (x, y) = place.pixel(at);
        let (column, row) = (spot.column, u16::try_from(spot.row).unwrap_or_default());
        screen.scroll(Scroll::Wheel { lines, column, row, x, y, modifiers: modifiers(event.modifiers) });
        cx.notify();
    }
}

pub(super) fn how_it_ended(ended: Ended, cx: &App) -> SharedString {
    if ended.crashed {
        own(cx).crashed.into()
    } else {
        cx.t("terminal.exited")
    }
}

/// GPUI gives up without saying so, therefore this looks whether it is there.
fn put_on_clipboard(text: &str, cx: &mut App) -> bool {
    // GPUI writes the line ends of Windows and reads them like this.
    let text = text.replace("\r\n", "\n");
    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
    cx.read_from_clipboard().and_then(|item| item.text()) == Some(text)
}

fn button(button: MouseButton) -> Option<Button> {
    match button {
        MouseButton::Left => Some(Button::Left),
        MouseButton::Middle => Some(Button::Middle),
        MouseButton::Right => Some(Button::Right),
        MouseButton::Navigate(_) => None,
    }
}

fn modifiers(held: gpui::Modifiers) -> Modifiers {
    Modifiers { shift: held.shift, alt: held.alt, ctrl: held.control }
}

/// The text of a link can say something else than where it leads.
fn ask_to_open(link: Link, window: &mut Window, cx: &mut App) {
    window.defer(cx, move |window, cx| {
        let own = own(cx);
        let address = link.address().to_owned();
        let what = in_order(&address).into();
        let question = Question { title: own.link.into(), hint: None, what, confirm: own.link_open.into() };
        let answer = question.ask(window, cx);
        cx.spawn(async move |cx| {
            if answer.await {
                cx.update(|cx| actions::open_web(Some(address), cx));
            }
        })
        .detach();
    });
}

/// The text, with names for the characters that would change the order in which
/// the others are shown: it could be read as something else.
fn in_order(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for letter in text.chars() {
        match letter {
            '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {
                shown.push_str(&format!("<U+{:04X}>", u32::from(letter)));
            }
            _ => shown.push(letter),
        }
    }
    shown
}

/// What will run, made from what will be sent. Of very much text only the
/// beginning: nobody reads more, and all of it has to be laid out.
pub(super) fn preview(bytes: &[u8]) -> String {
    const LETTERS: usize = 5000;
    let text = String::from_utf8_lossy(bytes).replace('\r', "\n").replace('\t', "    ");
    let text = text.strip_suffix('\n').unwrap_or(&text);
    match text.char_indices().nth(LETTERS) {
        Some((end, _)) => in_order(text.get(..end).unwrap_or_default()) + "…",
        None => in_order(text),
    }
}

/// Text that is typed, also with dead keys, AltGr and input methods.
impl EntityInputHandler for ScreenView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        // Without one GPUI does not say where the candidates belong.
        Some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.composing.is_empty()).then(|| 0..self.composing.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composing.clear();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.composing.is_empty() {
            self.composing.clear();
            cx.notify();
        }
        if !text.is_empty() {
            self.write(text, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composing = text.to_owned();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let cursor = self.with_snapshot(|snapshot| snapshot.cursor)?;
        let (row, column) = cursor.map_or((0, 0), |cursor| (cursor.row, cursor.column));
        Some(self.place?.area(row, column..column + 1))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Focusable for ScreenView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ScreenView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.look(cx);
        let failure = self.failure.clone().map(|text| {
            let line = mono(div(), cx).absolute().inset_0().text_size(tokens(cx).text_lg);
            line.id("terminal-failure").test_support().role(Role::Alert).aria_label(text.clone()).child(text)
        });
        div()
            .id("terminal-grid")
            .test_support()
            .role(Role::Terminal)
            .aria_label(cx.t("terminal.label"))
            // A line for each row would be made for each frame otherwise.
            .when(window.is_a11y_active(), |this| this.aria_value(self.text()))
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_modifiers_changed(cx.listener(|this, _, _, cx| {
                if this.is_hovered {
                    cx.notify();
                }
            }))
            .size_full()
            .pt(px(4.))
            .pr(px(2.))
            .pb(px(2.))
            .pl(px(6.))
            .child(
                div()
                    .relative()
                    .size_full()
                    .child(Grid { view: cx.entity(), picture: self.picture.clone() })
                    .children(failure),
            )
    }
}
