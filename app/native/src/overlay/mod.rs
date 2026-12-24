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
use gpui::{div, prelude::*, App, Entity, FocusHandle, Global, WeakEntity, Window};

pub use confirm::{ConfirmDialog, PromptDialog};
pub use form::{FormDialog, FormField, FormValues};
pub use menu::{Menu, MenuItem};
pub use modal::{Modal, ModalId};
pub use toast::Toast;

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
    pub const TOAST: usize = 1_000_000;
    pub const SPLASH: usize = 2_000_000;
}

/// Everything that floats in the window.
#[derive(Default)]
pub struct Overlay {
    menu: Option<OpenMenu>,
    modals: Vec<OpenModal>,
    toast: Option<toast::Shown>,
    /// Counts menus, dialogs and messages, so that what is late for one that
    /// is gone does not reach the next.
    count: u64,
}

/// There is one window.
struct Current(WeakEntity<Overlay>);

impl Global for Current {}

impl Overlay {
    pub fn new(cx: &mut App) -> Entity<Self> {
        let overlay = cx.new(|_| Self::default());
        cx.set_global(Current(overlay.downgrade()));
        overlay
    }

    /// Whether a menu or a dialog is open. Shortcuts of the whole program have
    /// to do nothing then.
    pub fn is_open(&self) -> bool {
        self.menu.is_some() || !self.modals.is_empty()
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

/// Shows a menu instead of the one that may be open. The number is for
/// [`update_menu`].
pub fn open_menu(menu: Menu, window: &mut Window, cx: &mut App) -> u64 {
    close_menu(window, cx);
    let Some(overlay) = current(cx) else { return 0 };
    overlay.update(cx, |overlay, cx| {
        let id = overlay.next();
        let layer = layer::MODAL * overlay.modals.len() + layer::MENU;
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

/// Has the focus while a menu or a dialog is open and none of its controls does.
pub(crate) fn focus(cx: &App) -> Option<FocusHandle> {
    let overlay = current(cx)?;
    let overlay = overlay.read(cx);
    let menu = overlay.menu.as_ref().map(|menu| &menu.focus);
    menu.or_else(|| overlay.modals.last().map(|modal| &modal.focus)).cloned()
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
    let Some(overlay) = current(cx) else { return ModalId::NONE };
    overlay.update(cx, |overlay, cx| {
        let id = ModalId(overlay.next());
        overlay.modals.push(OpenModal::new(id, modal, window, cx));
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
    if let Some(focus) = modal.and_then(|modal| modal.before) {
        focus.focus(window, cx);
    }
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
            .children(self.modals.iter().enumerate().map(|(at, modal)| modal.element(at, window, cx)))
            .children(self.menu.as_ref().map(OpenMenu::element))
            .children(self.toast.as_ref().map(|toast| toast.element(window, cx)))
    }
}
