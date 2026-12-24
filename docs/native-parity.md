# What the native interface has in common with the web interface

Everything the web interface in `app/ui` does gets an id here once the native one
in `app/native` does it too, with the test that shows it. What only eyes can
judge says **look**: start a debug build with `--gallery` (or `--gallery=form` to
begin at a page) and compare it with the web interface.

What is different on purpose is in [native-differences.md](native-differences.md).

Tests without a file name are in `app/native/tests`.

## Look

| Id | Behaviour | Checked by |
|---|---|---|
| `theme.tokens` | Colours, sizes, corners and shadows are those of `tokens.css` | `src/theme.rs`: `every_value_is_that_of_the_web_interface` |
| `theme.lanes` | The lanes of the graph have their colours, and start again after the last | `src/theme.rs`: `lanes_start_again_after_the_last` |
| `icons.glyphs` | The icons are those of `Icon.tsx` | `src/ui/icon.rs`: `the_glyphs_are_those_of_the_web_interface` |
| `controls.look` | Buttons, segments, toggles, boxes and badges: normal, under the mouse, pressed, with the keyboard, disabled | look: `controls` |
| `field.look` | Fields, also those of a dialog, a password and several lines | look: `fields` |
| `overlay.look` | Menus, dialogs, forms and messages | look: `menus`, `confirm`, `prompt`, `form`, `toasts` |

## Controls

| Id | Behaviour | Checked by |
|---|---|---|
| `control.press` | Mouse, Enter and Space press a button; a disabled one does nothing and Tab passes it | `components.rs`: `buttons_are_pressed_with_both_and_not_while_disabled` |
| `control.name` | Everything has a role and a name for screen readers | `gallery.rs`: `everything_has_a_role_and_a_name`; Narrator still by hand |
| `control.ring` | A ring shows where the keyboard is, and not after a press with the mouse | look: `controls`, with Tab |
| `field.type` | Typing, undo with Ctrl+Z, redo with Ctrl+Y and Ctrl+Shift+Z, Enter sends | `components.rs`: `a_field_is_typed_in` |
| `field.focus.tab` | Tab selects the whole text, a press puts the caret where it is | `components.rs`: `the_keyboard_selects_all_of_a_field_and_the_mouse_does_not` |
| `field.transform` | What is typed can be changed, such as a space to a dash, and the caret stays | `components.rs`: `what_is_typed_is_changed_behind_the_caret` |
| `field.compose` | Half a character sends and changes nothing | `components.rs`: `nothing_is_changed_or_sent_while_something_is_composed`; Chinese and Japanese still by hand |
| `field.portuguese` | `~` then `a` is `ã`; AltGr+2 is `@`; AltGr+E is `€` | by hand, in `--gallery=fields` with a Portuguese keyboard |
| `field.password` | A password is dots, cannot be copied and is not told to screen readers | `components.rs`: `a_password_is_not_told` |
| `field.menu` | Right button, menu key and Shift+F10 open cut, copy and paste | `components.rs`: `a_field_has_a_menu` |
| `field.area.tab` | Tab leaves a field with several lines, Enter is a new line, Ctrl+Enter sends | `components.rs`: `tab_leaves_a_text_area_and_does_not_write` |
| `select.choose` | Arrows, Home and End choose; Space opens the options | `components.rs`: `a_select_is_used_with_both` |
| `select.type` | Letters go to the option that begins with them, the same letter again to the next | `components.rs`: `a_choice_is_found_by_its_first_letters` |
| `select.open` | A long list opens at what is chosen | `components.rs`: `a_long_choice_opens_at_what_is_chosen` |
| `checkbox.toggle` | A press on box or text, or Space, ticks it | `components.rs`: `a_box_is_ticked` |
| `splitter.drag` | Panes follow the mouse within their limits; the size is saved once, at the end | `components.rs`: `a_pane_is_made_wider`, `a_pane_on_the_right_grows_to_the_left` |
| `splitter.keys` | Arrows change it by 8 pixels or 2 percent, with Shift four times that; a double click resets it | `components.rs`: `a_pane_is_made_wider`, `a_share_is_changed_in_percent` |
| `tree.order` | Folders before files, both in the order of `localeCompare`; a folder counts all its files | `src/ui/order.rs`: `names_are_in_the_order_of_the_web_interface`; `src/ui/file_tree.rs` |
| `tree.collapse` | A press or Enter on a folder closes and opens it | `components.rs`: `a_tree_makes_only_the_lines_in_view` |
| `hovercard.show` | Details come 300 ms after the mouse, beside the row, and go when it leaves, presses or scrolls | `components.rs`: `details_come_after_a_moment_and_go_at_once` |

## Menus, dialogs and messages

Tests are in `overlay.rs`.

| Id | Behaviour | Checked by |
|---|---|---|
| `menu.keys` | Up and Down go round, past what is disabled; Right and Left open and leave the next menu; Enter picks, in the second menu Space too; Escape closes all | `a_menu_is_used_with_the_keyboard`, `space_picks_only_in_the_second_menu` |
| `menu.scroll` | A menu that is too high scrolls to the item the keyboard is on | `a_long_menu_scrolls_to_the_item_the_keyboard_is_on`; `src/ui/placed.rs` |
| `menu.mouse` | The next menu opens under the mouse; a press elsewhere closes and still counts there | `a_menu_is_used_with_the_mouse` |
| `menu.place` | It stays in the window and turns to the other side at its edge | `a_menu_stays_in_the_window` |
| `menu.focus` | The focus goes back to where it was | `the_focus_returns_when_a_menu_closes` |
| `overlay.shortcuts` | Shortcuts of the window do nothing under a menu or a dialog | `shortcuts_do_nothing_under_a_menu_or_a_dialog`, `shortcuts_do_not_depend_on_the_focus_alone` |
| `overlay.focus` | When the control with the focus goes or is disabled, the keyboard stays in the dialog, or without one in the window | `a_form_that_is_sent_keeps_the_keyboard`, `closing_a_message_leaves_the_keyboard_in_the_dialog`, `a_form_without_fields_has_the_keyboard`, `shortcuts_go_on_when_what_had_the_focus_is_gone` |
| `dialog.answer` | Enter or the button is a yes; Escape, Cancel or a press beside it is a no | `a_question_is_answered` |
| `dialog.focus` | Tab stays in the dialog, and the focus goes back afterwards | `a_dialog_keeps_the_focus_and_gives_it_back`, `a_dialog_that_closes_below_another_leaves_the_focus_right` |
| `dialog.escape` | Escape closes the menu first, then one dialog after the other | `escape_closes_one_thing_at_a_time` |
| `prompt.answer` | The text is selected; an empty answer is not the same as none | `a_line_of_text_is_asked_for` |
| `form.size` | Fields are as high as on the web, and a choice as wide as its longest option | `the_fields_of_a_dialog_are_as_high_as_on_the_web_page` |
| `form.send` | It can be sent once all that is required is there; Enter sends from a line | `a_form_is_filled_and_sent` |
| `form.error` | It stays open and says what went wrong; a press beside it does nothing | `a_form_stays_open_with_what_went_wrong` |
| `form.busy` | It is sent only once while it waits | `a_form_is_sent_once_while_it_waits` |
| `form.error.told`, `toast.told` | Screen readers tell an error at once, and a success when they are done | `src/overlay/form.rs`: `an_error_is_told_to_screen_readers`; `src/overlay/toast.rs`: `a_message_is_told_to_screen_readers` |
| `toast.time` | A message goes after 3.5 seconds, an error after 8; a new one takes its place | `a_message_goes_by_itself` |

## The program

| Id | Behaviour | Checked by |
|---|---|---|
| `window.place` | Size, position and maximized come back, from the `window.json` both interfaces share | `crates/gud-app/src/placement.rs`; by hand: close it and start it again |
| `window.first` | It appears dark and complete, with a dark title bar | by hand |
| `window.close` | It goes at once; settings are still saved, and the port file is removed, also when Windows ends | by hand |
| `answers.late` | An answer for a closed tab or another profile is dropped | `bridge.rs`: `an_answer_only_arrives_while_it_is_for_something`, `nothing_of_the_last_profile_arrives_in_the_next` |
| `events.order` | What a shell prints arrives whole and in order | `bridge.rs`: `events_arrive_in_order_and_with_few_updates` |
