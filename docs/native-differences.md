# Where the native interface differs on purpose

One line each, compared with the web interface in `app/ui`. Anything else that
differs is a mistake.

## Controls, menus and dialogs

- **Choices** open as a menu of GitGud, inside the window, instead of the browser's list.
- **With the mouse on an item that opens a second menu**, the keyboard stays in the first menu until Right is pressed.
- **Folders in a tree of files** can be reached with Tab and opened and closed with Enter or Space.
- **Fields with several lines** have no corner to drag; they have the size their place gives them.
- **The menu of a field** has GitGud's texts and look, in the language of the settings, instead of the browser's.
- **Tooltips** look like GitGud's menus instead of the system's. A tooltip can cover a message.
- **The smallest texts** (10 pixels) have lines of 13 pixels instead of 14: GPUI rounds each line.
- **Colours change at once** under the mouse, without a fade of 120 ms.
- **Scrollbars** have no arrows and do not change under the mouse.
- **At 125 and 150 percent** a control can be a pixel wider or narrower: GPUI rounds each length, the browser only where something begins.

## The window

- **A tab whose folder is gone** stays, grey, and can be tried again, instead of being dropped at the start.
- **A tab is shown as soon as it is pressed**, also while its repository is still being opened.
- **Tabs that were not in front yet** show how many files changed at once, not only after the first visit.
- **Ctrl+Shift+Tab on the start page** goes to the last tab.
- **Pressing the profile button or "More actions" again** closes its menu.
- **A stash is found by its commit**, so that the wrong one is not deleted when their numbers change.
- **The output of a failed command** leaves out "git exited with Some(1)".
- **The status line** keeps to one line in a small window.
- **There is no splash screen**: the first picture has the settings and the tabs.
- **Ctrl+F and Ctrl+Alt+F** do nothing while a menu is open, like every other shortcut. Where AltGr+F writes something, a field gets that.
- **A clone that fails after its dialog was closed** says so.

Not there yet, so disabled or left out: the focus feed, the settings, the reflog,
updates, repositories of an account when cloning, and everything of the AI.

## Graph

## Changes and composer

- **A renamed file** is unstaged under both of its names.

## Code

## Terminal

## Sidebar
