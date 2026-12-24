# Where the native interface differs on purpose

One line each, compared with the web interface in `app/ui`. Anything else that
differs is a mistake.

- **Choices** open as a menu of GitGud, inside the window, instead of the browser's list.
- **With the mouse on an item that opens a second menu**, the keyboard stays in the first menu until Right is pressed.
- **Folders in a tree of files** can be reached with Tab and opened and closed with Enter or Space.
- **Fields with several lines** have no corner to drag; they have the size their place gives them.
- **The menu of a field** has GitGud's texts and look, in the language of the settings, instead of the browser's.
- **Tooltips** look like GitGud's menus instead of the system's. A tooltip can cover a message.
- **The smallest texts** (10 pixels) have lines of 13 pixels instead of 14: GPUI rounds each line.
- **Colours change at once** under the mouse, without a fade of 120 ms.
- **Scrollbars** have no arrows and do not change under the mouse.
