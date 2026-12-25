//! The shortcuts that work everywhere in the window. They come last: a field
//! or a terminal that wants a key stops it on its way here.

use gpui::{Context, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, NavigationDirection, Window};
use gud_ui_core::history::Step;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MapVirtualKeyW, MAPVK_VK_TO_CHAR, MAPVK_VSC_TO_VK};

use super::repo_dialog::{self, Tab};
use super::{bell, shortcuts, Shell};
use crate::app::{Page, RepoEvent};

/// What the key left of the 1 is called now. It opens the terminal whatever is
/// printed on it, as in the browser.
fn key_left_of_one() -> Option<String> {
    const SCAN_CODE: u32 = 0x29;
    // SAFETY: both only look something up in the layout of this thread.
    let letter = unsafe { MapVirtualKeyW(MapVirtualKeyW(SCAN_CODE, MAPVK_VSC_TO_VK), MAPVK_VK_TO_CHAR) };
    // The upper half says whether it is a dead key.
    char::from_u32(letter & 0xffff).filter(|letter| *letter != '\0').map(|c| c.to_ascii_lowercase().into())
}

/// Whether the focus is in something with this key context.
fn is_in(context: &str, window: &Window) -> bool {
    window.context_stack().iter().any(|around| around.contains(context))
}

/// Ctrl with the key that opens and closes the terminal. AltGr is Ctrl and Alt
/// together, and writes something.
pub(crate) fn opens_terminal(stroke: &Keystroke) -> bool {
    let held = stroke.modifiers;
    held.control && !held.alt && (stroke.key == "`" || key_left_of_one().as_deref() == Some(&stroke.key))
}

/// Ctrl+Alt+F leads to the filter of the sidebar from everywhere.
fn filters(stroke: &Keystroke) -> bool {
    stroke.key == "f" && stroke.modifiers.control && stroke.modifiers.alt
}

/// What the window does also while a terminal has the focus.
pub(crate) fn is_never_for_a_shell(stroke: &Keystroke) -> bool {
    opens_terminal(stroke) || filters(stroke)
}

/// Whether what has the focus is for writing.
fn is_writing(window: &Window) -> bool {
    is_in("Input", window) || is_in("Terminal", window)
}

/// What a view of the repository in front has to do, also when a field has the
/// focus. In a terminal Ctrl+F is for the shell, as in the browser, but
/// Ctrl+Alt+F is not. Where AltGr+F writes something, a field gets that.
fn looks_for(event: &KeyDownEvent, is_in_terminal: bool, is_writing: bool) -> Option<RepoEvent> {
    let held = event.keystroke.modifiers;
    if event.keystroke.key != "f" || !held.control {
        return None;
    }
    if filters(&event.keystroke) {
        return (!event.prefer_character_input || !is_writing).then_some(RepoEvent::Filter);
    }
    (!held.shift && !is_in_terminal).then_some(RepoEvent::Find)
}

impl Shell {
    pub(super) fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if bell::covers(&self.bell, cx) {
            return;
        }
        let key = event.keystroke.key.as_str();
        let held = event.keystroke.modifiers;
        let (ctrl, alt, shift) = (held.control, held.alt, held.shift);
        let digit = key.parse::<usize>().ok().filter(|digit| (1..=9).contains(digit));
        let model = self.model.clone();
        let page = model.read(cx).page();
        let in_settings = matches!(page, Page::Settings(_));
        let go = |step, cx: &mut Context<Self>| model.update(cx, |model, cx| model.go(step, cx));
        if opens_terminal(&event.keystroke) {
            if model.read(cx).front().is_none() {
                return;
            }
            model.update(cx, |model, cx| model.show_terminal(!model.is_terminal_open(), cx));
        } else if ctrl && !alt && !shift && key == "o" {
            repo_dialog::open(Tab::Find, window, cx);
        } else if ctrl && !alt && key == "tab" && !in_settings {
            model.update(cx, |model, cx| model.show_neighbour(shift, cx));
        } else if ctrl && shift && !alt && matches!(key, "pageup" | "pagedown") && !is_in("Terminal", window)
        {
            let back = key == "pageup";
            self.top_bar.update(cx, |bar, cx| bar.step(back, window, cx));
        } else if key == "back" {
            go(Step::Back, cx); // the key that some keyboards have for the browser
        } else if key == "forward" {
            go(Step::Forward, cx);
        } else if let Some(event) = looks_for(event, is_in("Terminal", window), is_writing(window)) {
            let Some(repo) = model.read(cx).front().cloned() else { return };
            repo.update(cx, |_, cx| cx.emit(event));
        } else if key == "escape" && !held.modified() && in_settings {
            model.update(cx, |model, cx| model.close_settings(cx));
        } else if is_writing(window) {
            return;
        } else if alt && !ctrl && !shift && key == "left" {
            go(Step::Back, cx);
        } else if alt && !ctrl && !shift && key == "right" {
            go(Step::Forward, cx);
        } else if in_settings {
            return;
        } else if let Some(digit) = digit.filter(|_| alt && !ctrl) {
            let Some(path) = model.read(cx).library().favorites.get(digit - 1).cloned() else { return };
            model.update(cx, |model, cx| model.open(&path, cx));
        } else if !ctrl && !alt && (key == "?" || event.keystroke.key_char.as_deref() == Some("?")) {
            shortcuts::open(window, cx);
        } else {
            return;
        }
        cx.stop_propagation();
        window.prevent_default();
    }

    /// The side buttons, wherever the mouse is. Pressed beside an open menu
    /// they only close it.
    pub(super) fn on_mouse(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let step = match event.button {
            MouseButton::Navigate(NavigationDirection::Back) => Step::Back,
            MouseButton::Navigate(NavigationDirection::Forward) => Step::Forward,
            _ => return,
        };
        if !bell::covers(&self.bell, cx) {
            self.model.update(cx, |model, cx| model.go(step, cx));
            cx.stop_propagation();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_looked_for_depends_on_where_the_focus_is() {
        let find = Some(RepoEvent::Find);
        let filter = Some(RepoEvent::Filter);
        // Outside of anything to write in, in a field, in a terminal.
        for (key, writes, expected) in [
            ("ctrl-f", false, [&find, &find, &None]),
            ("ctrl-alt-f", false, [&filter, &filter, &filter]),
            ("ctrl-alt-f", true, [&filter, &None, &None]),
            ("ctrl-shift-f", false, [&None, &None, &None]),
            ("alt-f", false, [&None, &None, &None]),
            ("f", false, [&None, &None, &None]),
        ] {
            let keystroke = Keystroke::parse(key).unwrap();
            let event = KeyDownEvent { keystroke, is_held: false, prefer_character_input: writes };
            let places = [(false, false), (false, true), (true, true)];
            let found = places.map(|(terminal, writing)| looks_for(&event, terminal, writing));
            assert_eq!(found.each_ref(), expected, "{key}, writes: {writes}");
        }
    }
}
