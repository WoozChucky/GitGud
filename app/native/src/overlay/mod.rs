//! What is above everything else: menus, dialogs and messages.
//!
//! One [`Overlay`] belongs to the window and is drawn beside its content, not
//! in it. While a menu or a dialog is open the keyboard belongs to it, also when
//! the control that had the focus goes away or is disabled.
//!
//! The functions here may be called from any event handler. From inside an
//! update of the overlay itself, what the user picked is only ever run after
//! that update.

mod confirm;
mod form;
mod menu;
mod modal;
mod toast;

use std::future::Future;
use std::pin::Pin;
use std::task::{Context as TaskContext, Poll};

use futures::channel::oneshot;
use gpui::{div, prelude::*, App, Entity, FocusHandle, Global, Subscription, WeakEntity, Window};

pub use confirm::{ConfirmDialog, PromptDialog};
pub(crate) use form::error_box;
pub use form::{FormDialog, FormField, FormValues};
pub use menu::{Menu, MenuItem};
pub(crate) use modal::{actions, title};
pub use modal::{Modal, ModalId};
pub use toast::Toast;

use crate::ui::place_focus;
use menu::OpenMenu;
use modal::OpenModal;

/// Which of two things that float is above the other. Within a dialog what
/// belongs to it is above that dialog and below the next one.
pub mod layer {
    pub const HOVER_CARD: usize = 30;
    pub const POPUP: usize = 100;
    pub const MENU: usize = 200;
    /// The first dialog; the next ones are as much higher each.
    pub const MODAL: usize = 1000;
    /// Git waits for an answer: above every dialog.
    pub const PROMPT: usize = 900_000;
    pub const TOAST: usize = 1_000_000;
    pub const SPLASH: usize = 2_000_000;
}

/// Everything that floats in the window.
#[derive(Default)]
pub struct Overlay {
    menu: Option<OpenMenu>,
    modals: Vec<OpenModal>,
    /// Questions of Git, the most important one last. The keyboard is there,
    /// so that a password is never typed into something that is covered.
    prompts: Vec<(usize, OpenModal, Subscription)>,
    /// What gets the focus when the last of them is answered.
    before_prompts: Option<FocusHandle>,
    toast: Option<toast::Shown>,
    /// Counts menus, dialogs and messages, so that what is late for one that
    /// is gone does not reach the next.
    count: u64,
}

/// There is one window.
struct Current(WeakEntity<Overlay>);

impl Global for Current {}

impl Overlay {
    fn front(&self) -> usize {
        match self.prompts.len() {
            0 => layer::MODAL * self.modals.len(),
            prompts => layer::PROMPT + layer::MODAL * prompts,
        }
    }

    pub fn new(cx: &mut App) -> Entity<Self> {
        let overlay = cx.new(|_| Self::default());
        cx.set_global(Current(overlay.downgrade()));
        overlay
    }

    /// Whether a menu or a dialog is open. Shortcuts of the whole program have
    /// to do nothing then.
    pub fn is_open(&self) -> bool {
        self.menu.is_some() || !self.modals.is_empty() || !self.prompts.is_empty()
    }

    fn focus_prompt(&self, window: &mut Window, cx: &mut App) {
        if let Some((_, top, _)) = self.prompts.last() {
            if !top.focus.contains_focused(window, cx) {
                place_focus(top.first(), window, cx);
            }
        }
    }

    fn next(&mut self) -> u64 {
        self.count += 1;
        self.count
    }
}

fn current(cx: &App) -> Option<Entity<Overlay>> {
    cx.try_global::<Current>()?.0.upgrade()
}

/// See [`Overlay::is_open`].
pub fn is_open(cx: &App) -> bool {
    current(cx).is_some_and(|overlay| overlay.read(cx).is_open())
}

pub(crate) fn is_menu_open(cx: &App) -> bool {
    current(cx).is_some_and(|overlay| overlay.read(cx).menu.is_some())
}

/// What gets the keyboard when all dialogs are closed. None without a dialog.
pub(crate) fn before(cx: &App) -> Option<FocusHandle> {
    let overlay = current(cx)?.read(cx);
    match overlay.modals.first() {
        Some(modal) => modal.before.clone(),
        None => overlay.before_prompts.clone().filter(|_| !overlay.prompts.is_empty()),
    }
}

/// Another page came behind the dialogs, and gets the keyboard after them.
pub(crate) fn return_to(focus: &FocusHandle, cx: &mut App) {
    let Some(overlay) = current(cx) else { return };
    overlay.update(cx, |overlay, _| {
        if let Some(modal) = overlay.modals.first_mut() {
            modal.before = Some(focus.clone());
        } else if !overlay.prompts.is_empty() {
            overlay.before_prompts = Some(focus.clone());
        }
    });
}

/// The layer of the dialog in front, or that of the window. What belongs to
/// something with the keyboard is that much higher.
pub(crate) fn front(cx: &App) -> usize {
    current(cx).map_or(0, |overlay| overlay.read(cx).front())
}

/// Shows a menu instead of the one that may be open. The number is for
/// [`update_menu`].
pub fn open_menu(menu: Menu, window: &mut Window, cx: &mut App) -> u64 {
    close_menu(window, cx);
    let Some(overlay) = current(cx) else { return 0 };
    overlay.update(cx, |overlay, cx| {
        let id = overlay.next();
        let layer = overlay.front() + layer::MENU;
        overlay.menu = Some(OpenMenu::new(id, layer, menu, window, cx));
        cx.notify();
        id
    })
}

/// Other items for a menu, if it is still open.
pub fn update_menu(id: u64, items: Vec<MenuItem>, cx: &mut App) {
    let Some(overlay) = current(cx) else { return };
    let menu = overlay.read(cx).menu.as_ref().filter(|menu| menu.id == id).map(|menu| menu.view.clone());
    if let Some(menu) = menu {
        menu.update(cx, |menu, cx| menu.set_items(items, cx));
    }
}

pub fn close_menu(window: &mut Window, cx: &mut App) {
    let Some(overlay) = current(cx) else { return };
    let menu = overlay.update(cx, |overlay, cx| {
        cx.notify();
        overlay.menu.take()
    });
    if let Some(menu) = menu {
        menu.closed(window, cx);
    }
}

/// The same from inside of an update, for a button whose menu is open.
pub fn close_menu_later(window: &mut Window, cx: &mut App) {
    window.defer(cx, close_menu);
}

/// Has the focus while a menu or a dialog is open and none of its controls does.
pub(crate) fn focus(cx: &App) -> Option<FocusHandle> {
    let overlay = current(cx)?;
    let overlay = overlay.read(cx);
    let menu = overlay.menu.as_ref().map(|menu| &menu.focus);
    let prompt = overlay.prompts.last().map(|(_, prompt, _)| &prompt.focus);
    menu.or(prompt).or_else(|| overlay.modals.last().map(|modal| &modal.focus)).cloned()
}

/// The focus of the menu that is open.
pub fn menu_focus(cx: &App) -> Option<FocusHandle> {
    let overlay = current(cx)?;
    let menu = overlay.read(cx).menu.as_ref()?;
    Some(menu.focus.clone())
}

/// Shows a dialog above what is open.
pub fn open_modal(modal: Modal, window: &mut Window, cx: &mut App) -> ModalId {
    // Before the focus is looked at: what the menu was opened from gets it.
    close_menu(window, cx);
    crate::ui::hush(cx);
    let Some(overlay) = current(cx) else { return ModalId::NONE };
    overlay.update(cx, |overlay, cx| {
        let id = ModalId(overlay.next());
        let first = modal.first();
        let before = if overlay.prompts.is_empty() {
            let before = window.focused(cx);
            place_focus(&first, window, cx);
            before
        } else {
            // It opens below: the keyboard comes to it once Git has its answer.
            overlay.before_prompts.replace(first)
        };
        overlay.modals.push(OpenModal::new(id, modal, before, cx));
        cx.notify();
        id
    })
}

/// Closes a dialog, whether or not others are above it. Whoever has it closed
/// already is not wrong.
pub fn close_modal(id: ModalId, window: &mut Window, cx: &mut App) {
    let Some(overlay) = current(cx) else { return };
    let was_open = overlay.read(cx).modals.iter().any(|modal| modal.id == id);
    if !was_open {
        return;
    }
    close_menu(window, cx); // it can only belong to the dialog on top
    let modal = overlay.update(cx, |overlay, cx| {
        let at = overlay.modals.iter().position(|modal| modal.id == id)?;
        let modal = overlay.modals.remove(at);
        cx.notify();
        match overlay.modals.get_mut(at) {
            // The next one was opened from this one and cannot return to it.
            Some(above) => {
                above.before = modal.before.clone();
                None
            }
            None => Some(modal),
        }
    });
    let Some(modal) = modal else { return };
    if !overlay.read(cx).prompts.is_empty() {
        overlay.update(cx, |overlay, _| overlay.before_prompts = modal.before);
    } else if let Some(focus) = modal.before {
        focus.focus(window, cx);
    }
}

/// Closes the dialog that is above the others.
pub fn close_top_modal(window: &mut Window, cx: &mut App) {
    let top = current(cx).and_then(|overlay| overlay.read(cx).modals.last().map(|modal| modal.id));
    if let Some(top) = top {
        close_modal(top, window, cx);
    }
}

/// Shows a question of Git above everything but messages. The one with the
/// highest `rank` is on top and has the keyboard, whatever opens or closes
/// below it.
pub(crate) fn show_prompt(rank: usize, prompt: Modal, window: &mut Window, cx: &mut App) -> ModalId {
    close_menu(window, cx);
    crate::ui::hush(cx);
    let Some(overlay) = current(cx) else { return ModalId::NONE };
    overlay.update(cx, |overlay, cx| {
        let id = ModalId(overlay.next());
        let prompt = OpenModal::new(id, prompt, None, cx);
        if overlay.prompts.is_empty() {
            overlay.before_prompts = window.focused(cx);
        }
        let hold = cx.on_focus_out(&prompt.focus, window, move |overlay, event, window, cx| {
            let Some((_, top, _)) = overlay.prompts.last().filter(|_| overlay.menu.is_none()) else { return };
            if top.id == id && !top.focus.contains_focused(window, cx) {
                event.blurred.upgrade().unwrap_or_else(|| top.first().clone()).focus(window, cx);
            }
        });
        let at =
            overlay.prompts.iter().position(|(other, ..)| *other > rank).unwrap_or(overlay.prompts.len());
        overlay.prompts.insert(at, (rank, prompt, hold));
        overlay.focus_prompt(window, cx);
        cx.notify();
        id
    })
}

pub(crate) fn close_prompt(id: ModalId, window: &mut Window, cx: &mut App) {
    close_menu(window, cx);
    let Some(overlay) = current(cx) else { return };
    overlay.update(cx, |overlay, cx| {
        let before = overlay.prompts.len();
        overlay.prompts.retain(|(_, prompt, _)| prompt.id != id);
        if overlay.prompts.len() == before {
            return;
        }
        if !overlay.prompts.is_empty() {
            overlay.focus_prompt(window, cx);
        } else if let Some(focus) = overlay.before_prompts.take() {
            focus.focus(window, cx);
        }
        cx.notify();
    });
}

/// Shows a message for a while, instead of the one that may be there.
pub fn show_toast(toast: Toast, cx: &mut App) {
    if let Some(overlay) = current(cx) {
        overlay.update(cx, |overlay, cx| overlay.show_toast(toast, cx));
    }
}

/// What the user will have answered. A dialog that is closed in any other way
/// than with its buttons answers too: with `false` or `None`.
pub struct Answer<T>(oneshot::Receiver<T>);

impl<T: Default> Answer<T> {
    fn new() -> (oneshot::Sender<T>, Self) {
        let (sender, answer) = oneshot::channel();
        (sender, Self(answer))
    }
}

impl<T: Default> Future for Answer<T> {
    type Output = T;

    fn poll(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<T> {
        Pin::new(&mut self.0).poll(cx).map(Result::unwrap_or_default)
    }
}

impl Render for Overlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // As large as the window, but nothing the mouse could meet.
        div()
            .absolute()
            .inset_0()
            .children(
                self.modals
                    .iter()
                    .enumerate()
                    .map(|(at, modal)| modal.element(layer::MODAL * (at + 1), window, cx).into_any_element()),
            )
            .children(self.prompts.iter().enumerate().map(|(at, (_, prompt, _))| {
                prompt.element(layer::PROMPT + layer::MODAL * at, window, cx).into_any_element()
            }))
            .children(self.menu.as_ref().map(OpenMenu::element))
            .children(self.toast.as_ref().map(|toast| toast.element(cx)))
    }
}
