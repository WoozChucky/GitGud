# What the native interface has in common with the web interface

Everything the web interface in `app/ui` does gets an id here once the native one
in `app/native` does it too, with the test that shows it. What only eyes can
judge says **look**: start a debug build with `--gallery` (or `--gallery=form` to
begin at a page) and compare it with the web interface. **pair** is a state in
`tools/native-shots`; `tools/native-shots.ps1` takes the same picture of both.

What is different on purpose is in [native-differences.md](native-differences.md).

A file without a folder is in `app/native/tests`; `src/` is that of `app/native`, and
`core/` stands for `crates/gud-ui-core/tests/it`.

## Look

| Id | Behaviour | Checked by |
|---|---|---|
| `theme.tokens` | Colours, sizes, corners and shadows are those of `tokens.css`, except for the editor for conflicts, which the web interface does not have | `src/theme.rs`: `every_value_is_that_of_the_web_interface` |
| `theme.lanes` | The lanes of the graph have their colours, and start again after the last | `src/theme.rs`: `lanes_start_again_after_the_last` |
| `icons.glyphs` | The icons are those of `Icon.tsx` | `src/ui/icon.rs`: `the_glyphs_are_those_of_the_web_interface` |
| `controls.look` | Buttons, segments, toggles, boxes and badges: normal, under the mouse, pressed, with the keyboard, disabled | look: `controls` |
| `field.look` | Fields, also those of a dialog, a password and several lines | look: `fields` |
| `markdown.look` | Descriptions, comments and answers of the AI | look: `markdown` |
| `host.look` | States, labels, people and cards of issues and pull requests | look: `hosts` |
| `settings.look` | Rows of settings, the button for the AI, comments | look: `settings` |
| `overlay.look` | Menus, dialogs, forms and messages | look: `menus`, `confirm`, `prompt`, `form`, `toasts` |

## Controls

| Id | Behaviour | Checked by |
|---|---|---|
| `control.press` | Mouse, Enter and Space press a button; a disabled one does nothing and Tab passes it | `components.rs`: `buttons_are_pressed_with_both_and_not_while_disabled` |
| `control.name` | Everything has a role and a name for screen readers | `gallery.rs`: `everything_has_a_role_and_a_name`; Narrator still by hand |
| `control.ring` | A ring shows where the keyboard is, in all views by the rule of `:focus-visible`: after any key, until a button of the mouse is pressed. Moving the mouse does not end it, and Escape in a menu is a key | `graph.rs`: `the_ring_is_for_the_keyboard`; the rule itself was read from the web page in WebView2; look: `controls`, with Tab |
| `control.tooltip` | A tooltip shows after half a second. What was pressed has none until the mouse has left it, and nothing has one that lies on a menu, a dialog or the list of the bell | `tooltips.rs`; `shell.rs`: `no_tooltip_lies_on_what_a_press_has_opened`, `the_list_of_the_bell_has_tooltips_and_what_is_beside_it_has_none` |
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
| `select.fill` | A choice can get other options, and can have none chosen until somebody chooses | `components.rs`: `a_choice_can_get_other_options_and_have_none_chosen` |
| `checkbox.toggle` | A press on box or text, or Space, ticks it | `components.rs`: `a_box_is_ticked` |
| `splitter.drag` | Panes follow the mouse within their limits; the size is saved once, at the end | `components.rs`: `a_pane_is_made_wider`, `a_pane_on_the_right_grows_to_the_left` |
| `splitter.keys` | Arrows change it by 8 pixels or 2 percent, with Shift four times that; a double click resets it | `components.rs`: `a_pane_is_made_wider`, `a_share_is_changed_in_percent` |
| `tree.order` | Folders before files, both in the order of `localeCompare`; a folder counts all its files | `src/ui/order.rs`: `names_are_in_the_order_of_the_web_interface`; `src/ui/file_tree.rs` |
| `tree.collapse` | A press or Enter on a folder closes and opens it | `components.rs`: `a_tree_makes_only_the_lines_in_view` |
| `hovercard.show` | Details come 300 ms after the mouse, beside the row, and go when it leaves, presses or scrolls | `components.rs`: `details_come_after_a_moment_and_go_at_once` |

## What servers and the AI write

| Id | Behaviour | Checked by |
|---|---|---|
| `markdown.shows` | Headings, lists, tables, quotes and code of a text are shown as on the web page | `components.rs`: `markdown_shows_headings_lists_tables_and_code`; `src/ui/markdown/lines.rs`; what is read: `crates/gud-markdown/tests/samples.rs` |
| `markdown.link` | A link opens in the browser, only when it is pressed and only an address of the web; it says where it leads, to the mouse and to the keyboard | `components.rs`: `a_link_opens_with_mouse_and_keyboard_and_only_web_addresses`, `an_address_cannot_look_like_another_one`, `not_every_link_of_very_many_can_be_pressed` |
| `markdown.copy` | Text can be selected and copied, over several paragraphs too | `components.rs`: `text_of_a_description_can_be_selected_and_copied` |
| `markdown.large` | A text of any length or form does not hold up the window | `components.rs`: `a_megabyte_of_markdown_does_not_hold_up_the_window`, `all_lines_in_view_come_in_the_end`; `speed.rs`, built with `--release` |
| `markdown.still` | What is read stays in its place when it turns out how high the text above it is | `components.rs`: `a_line_stays_where_it_is_read` |
| `card.fades` | A long description fades out at the end of its card | `components.rs`: `a_card_cuts_what_is_too_long`; look: `hosts` |
| `picture.host` | Users of a host have their picture there, and their first letter without one; the setting for authors has nothing to do with it. One that did not come is asked for again after a while | `components.rs`: `pictures_of_hosts_do_not_depend_on_the_setting_for_authors`, `a_picture_shows_as_soon_as_it_is_there`; `src/ui/pictures.rs` |
| `comment.kept` | A comment stays in its field until the server has it, also when sending it fails | `components.rs`: `a_comment_stays_until_it_was_sent` |
| `comment.once` | It is sent once, however often it is pressed | `components.rs`: `a_comment_is_sent_once`, `what_is_on_its_way_is_not_sent_again` |
| `comment.shows` | What was sent shows at once, also when the place was left meanwhile, and stays until a list has it, or none does a minute later; it never shows twice | `components.rs`: `what_was_sent_stays_until_a_later_list_is_there`, `what_was_sent_stays_until_a_list_has_it`, `what_has_no_number_is_told_apart`, `a_comment_shows_once_in_every_order`, `what_was_sent_shows_without_a_number`, `what_was_sent_shows_in_the_next_view`; `gud-integrations`: `list_comments_flattens_threads_oldest_first`, `list_comments_reverses_to_oldest_first` |
| `comment.place` | What is typed shows only at the thing it is about: not in another profile, at another server or site or in another repository, and not in a new profile that gets the id of a deleted one | `host.rs`: `what_is_typed_belongs_to_one_place`, `a_new_profile_does_not_see_what_another_one_typed` |
| `comment.more` | Of a long discussion the newest 500 comments are shown, with a sentence that there may be more; what was sent stays | `components.rs`: `a_long_discussion_says_that_there_is_more`; `gud-integrations`: `of_a_long_discussion_the_newest_comments_stay` |
| `comment.large` | Only the comments in view are drawn, and those the keyboard or a selection needs. Tab finds the links of the others | `components.rs`: `only_the_comments_in_view_are_drawn`, `tab_finds_the_links_of_comments_out_of_view`, `comments_with_long_names_do_not_cover_the_next_one` |
| `comment.pages` | All pages of a discussion are read, and of one with more than 500 comments the end. The end is where the pages end, whatever a host says about their number. A page that fails is an error | `gud-integrations`: `all_pages_of_a_discussion_are_read`, `the_end_of_a_discussion_is_found_without_a_good_last_page`, `the_end_of_a_discussion_is_found_without_a_good_total`, `a_short_page_is_not_the_end_of_a_discussion`, `of_a_very_long_discussion_the_end_is_read`, `a_page_that_fails_is_an_error`, `all_pages_of_a_discussion_are_read_and_of_a_very_long_one_the_end` |
| `comment.many` | A discussion of 500 comments does not slow down typing; what is read stays in its place, and Tab gets to the links of all | `components.rs`: `a_comment_stays_where_it_is_read`, `tab_finds_the_links_of_comments_out_of_view`, `a_comment_keeps_the_keyboard_and_what_is_selected`, `no_comment_in_view_stays_empty`; `speed.rs`, built with `--release` |
| `comment.account` | A comment goes out with the account it was written under, whatever profile is chosen meanwhile, or not at all; then it stays and that is told | `host.rs`: `a_comment_goes_out_with_the_account_that_was_seen`, `a_comment_never_takes_the_account_of_the_next_profile`, `a_comment_is_not_sent_while_another_profile_comes`, `a_comment_is_not_sent_with_a_token_that_was_replaced` |
| `account.guard` | Whatever is done with an account, reading and writing, is done for the profile that was seen, or refused | `gud-app`: `what_is_sent_goes_out_with_the_account_the_user_saw`, `nothing_is_sent_once_another_profile_is_active`, `nothing_is_sent_with_an_account_that_is_no_longer_the_one_shown`, `nothing_is_sent_for_a_profile_that_was_deleted`, `an_answer_is_all_of_one_profile`, `git_keeps_the_logins_of_the_profile_that_asked` |
| `setting.profile` | A setting changed while another profile comes is not saved in that one, and that is told | `host.rs`: `settings_are_not_changed_while_another_profile_comes` |
| `setting.saved` | A text in the settings is saved when it is left or with Enter, and only when it changed | `components.rs`: `a_setting_is_saved_when_it_changed` |

## Menus, dialogs and messages

Tests are in `overlay.rs`.

| Id | Behaviour | Checked by |
|---|---|---|
| `menu.keys` | Up and Down go round, past what is disabled; Right and Left open and leave the next menu; Enter picks, in the second menu Space too; Escape closes all | `a_menu_is_used_with_the_keyboard`, `space_picks_only_in_the_second_menu` |
| `menu.scroll` | A menu that is too high scrolls to the item the keyboard is on | `a_long_menu_scrolls_to_the_item_the_keyboard_is_on`; `src/ui/placed.rs` |
| `menu.many` | A menu with ten thousand items, such as the upstreams of a branch, opens and moves as fast as a short one and looks the same | `of_very_many_items_only_those_in_view_are_made`, `a_menu_with_very_many_items_looks_like_any_other`; `sidebar.rs`: `of_very_many_upstreams_only_those_in_view_are_made` |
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
| `answers.late` | An answer for a closed tab or another profile is dropped, and so is an older one after a newer | `bridge.rs`: `an_answer_only_arrives_while_it_is_for_something`, `nothing_of_the_last_profile_arrives_in_the_next`; `model.rs`: `nothing_is_read_into_a_closed_tab`, `what_opens_too_late_is_not_watched`, `more_commits_stay_when_an_older_answer_arrives` |
| `switch.start` | `gitgud.exe` opens the native interface when it was chosen, and web with the reason when that fails; what the start was to open comes along | `crates/gud-app/tests/handover.rs`: `what_a_start_was_to_open_goes_along`, `a_start_keeps_what_it_was_to_open_when_it_fails`; `tools/test-switch.ps1` |
| `switch.back` | It changes to the web interface: tabs and messages that were not committed are there, no folder that others ask for is lost, and it goes on when the other one fails | `crates/gud-app/tests/handover.rs`; `tools/test-switch.ps1 -States back` |
| `switch.waits` | It does not change while Git works or something is on its way to a server, nor when a text cannot be saved | `crates/gud-app/tests/handover.rs`; `accounts.rs`: `gitgud_stays_while_something_is_on_its_way`; `settings_that_never_come_keep_nobody_from_changing` |
| `switch.setting` | The choice of the interface asks first, says why it did not change, and shows what really runs | `interface.rs`: `the_row_asks_first_and_shows_what_really_runs`; `core/interfaces.rs` |
| `switch.offer` | The offer of the web interface behind the bell leads to that setting; a notice of a newer GitGud is left out | `interface.rs`: `the_bell_shows_the_note_of_the_web_interface`; `core/notices.rs`: `a_notice_nobody_here_knows_is_left_out` |
| `switch.keys` | During a change no key is lost or begins anything, and the tabs of the last moment go along | `interface.rs`: `a_change_takes_the_tabs_of_the_last_moment_along`; `crates/gud-app/tests/handover.rs`; `tools/test-switch.ps1`: `typing`, `back` |
| `end.unsaved` | What could not be saved at the end is told once at the next start | `interface.rs`: `what_the_last_run_could_not_save_is_told_once`; `crates/gud-app/tests/profiles.rs`: `what_could_not_be_saved_at_the_end_is_told_at_the_next_start`, `a_change_that_hangs_is_told_at_the_next_start` |
| `end.known` | A crash is told from a normal end, from signing out and from a computer that was shut down, and counts at the next start | `crates/gud-app/tests/runs.rs`; `lifecycle/interface_tests.rs`: `a_run_that_crashed_is_counted_at_the_next_start`; `program.rs`: `it_looks_for_updates_and_its_end_is_no_crash`; by hand: end it in the Task Manager |
| `settings.unread` | Settings that cannot be read are told about once and tried again; nothing is saved over them, and GitGud can be used | `model.rs`: `settings_that_cannot_be_read_are_not_replaced` |
| `settings.damaged` | A damaged file is told about, with the place of its copy, and stays unread behind the bell, also one that is damaged while GitGud runs | `model.rs`: `a_damaged_file_is_told_about`; `settings.rs`: `only_what_was_changed_is_written` |
| `panel.failed` | A part that cannot be drawn says so in its place and can be made again | `src/shell/guard.rs`: `a_part_that_fails_can_be_made_again` |
| `events.order` | What a shell prints arrives whole and in order | `bridge.rs`: `events_arrive_in_order_and_with_few_updates` |

## Tabs, profiles and the start page

| Id | Behaviour | Checked by |
|---|---|---|
| `tabs.open` | A repository opens once, comes to the front, and the one asked for last wins | `bridge.rs`: `tabs_are_opened_once_and_closed`; `core/tabs.rs`: `only_the_last_one_asked_for_is_shown`, `a_repository_opens_once_and_submodules_follow_it` |
| `tabs.asked` | What starts of GitGud and `gud` ask for opens in that order, the last one in front, and also while the profile changes; one that does not answer holds up the next for 10 seconds | `model.rs`: `what_is_asked_for_from_outside_opens_in_order_and_in_the_next_profile`; the 10 seconds by hand |
| `tabs.close` | Button, middle button and menu close a tab; the neighbour comes to the front; submodules go along; what is still opening does not bring it back | `shell.rs`: `tabs_open_and_close`; `model.rs`: `a_tab_that_is_closed_while_it_opens_stays_closed`; `core/tabs.rs`: `closing_shows_the_neighbour`, `closing_the_others_keeps_what_belongs_together` |
| `tabs.move` | A tab is dragged elsewhere, by the mouse, by Ctrl+Shift+PageUp and PageDown or by its menu, with its submodules, which stay with their repository. A line shows where it lands, and none shows when nothing would change; at the edges the tabs scroll. Escape, letting go outside of the bar, another window, a tab that closes and another profile end it. Nothing is opened or read, and the order is remembered | `core/tabs.rs`: `moving_keeps_submodules_with_their_repository`, `a_step_passes_one_neighbour_with_its_submodules`, `the_half_of_a_tab_says_on_which_side_of_it`, `the_edges_pull_the_tabs_along`, with the cases of the web interface; `shell.rs`: `a_dragged_tab_lands_where_the_line_is`, `dragging_a_tab_can_be_given_up`, `a_tab_keeps_its_buttons_while_it_can_be_dragged`, `a_dragged_submodule_stays_with_its_repository`, `the_tabs_scroll_while_one_is_at_an_edge`, `the_keyboard_and_the_menu_move_a_tab`; by hand: Windows takes the mouse away |
| `tabs.name` | The name of the folder, or the one it was given | `core/tabs.rs`: `a_tab_has_the_name_of_its_folder_or_the_one_it_was_given` |
| `tabs.session` | Tabs and the one in front come back; every change is saved at once, and again when that failed; of two paths to one repository the second goes, and if it was in front the first one is | `model.rs`: `the_tabs_of_the_last_time_are_there_at_once`, `a_folder_inside_of_an_open_repository_shows_that_one`, `the_tabs_are_remembered`; `core/tabs.rs`: `tries_again_and_tells_only_once`, `saves_the_rest_before_the_end` |
| `tabs.wheel` | The wheel moves tabs that do not fit | `shell.rs`: `the_wheel_moves_tabs_that_do_not_fit` |
| `tabs.look` | Badge, close button, menu | pair: `changes`, `menu-tab` |
| `profile.switch` | Menu, new profile; another one brings its own tabs, and nothing of the last one is shown, asked or said | `bridge.rs`: `nothing_of_the_last_profile_arrives_in_the_next`; `model.rs`: `each_profile_keeps_its_own_tabs`, `a_flow_ends_with_its_profile`, `a_form_does_nothing_in_the_next_profile`; `core/tabs.rs`: `another_profile_starts_without_tabs`; pair: `menu-profile`, `form` |
| `profile.git` | While another profile comes, no command of Git begins, nothing is cloned, and no repository is opened or marked. Commands wait, and go on when the other one cannot come. What was not done is told | `changes.rs`: `nothing_is_fetched_while_another_profile_comes_and_that_is_told`, `nothing_is_opened_or_marked_while_another_profile_comes`, `nothing_begins_while_the_profile_is_being_switched` |
| `profile.name` | What was asked of Git before another profile was chosen is made under the name and with the logins of the first one, and changes only its lists | `gud-app/tests/accounts.rs`: `git_writes_under_the_name_of_the_profile_that_asked`, `git_writes_files_with_the_logins_of_the_profile_that_asked`, `git_talks_to_a_remote_with_the_logins_of_the_profile_that_asked`, `the_lists_of_the_next_profile_stay_as_they_are` |
| `home.find` | Favorites, recent and discovered, each once; every word has to be there; a path can be opened | `shell.rs`: `the_start_page_finds_a_repository`; `src/shell/home.rs`; pair: `home`, `home-search`, `home-nothing`, `find` |
| `home.dialog` | The dialog closes when a repository shows, whoever asked for it, and with its profile | `shell.rs`: `the_dialog_closes_when_a_repository_shows` |
| `page.places` | The settings and Focus lie over the repositories. Back and forward lead through them; no tab is marked meanwhile, and a repository that opens slowly does not take them away | `shell.rs`: `settings_and_focus_come_back_with_back_and_forward`, `no_tab_is_marked_on_a_page`, `a_repository_that_opens_slowly_does_not_take_a_page_away` |
| `page.keyboard` | A page has the keyboard and gives it back, also when it came or went behind a dialog; Escape closes the settings, and Ctrl+Tab does nothing there | `shell.rs`: `escape_closes_the_settings`, `only_escape_alone_closes_the_settings`, `the_keyboard_finds_the_page_that_came_behind_a_dialog`, `ctrl_tab_does_nothing_in_the_settings` |
| `page.profile` | Another profile brings its own settings and leaves Focus | `shell.rs`: `the_settings_of_the_next_profile_take_the_place_of_these` |
| `page.behind` | Behind a page a terminal goes on, and is there again as it was | `terminal.rs`: `the_terminal_keeps_running_behind_a_page` |
| `focus.offered` | Focus can be opened when there are repositories | `shell.rs`: `focus_is_not_offered_without_repositories` |
| `clone.url` | A clone takes the name from the address and opens when it is done; in another profile it only says so; a press beside the dialog does not lose what is typed for it | `shell.rs`: `a_clone_opens_when_it_is_done`, `how_a_clone_ended_is_told_in_the_next_profile_too`, `a_press_beside_the_dialog_only_loses_what_was_not_typed`; `src/shell/clone.rs`; pair: `clone`, `clone-typed` |
| `clone.from` | The place used last is there again; the button of a host leads to its repositories; an answer for another place or from before does not count, and what was picked does not go along; a clone that runs is left alone, and can be cancelled | `settings.rs`: `a_list_from_before_the_accounts_changed_does_not_count`, `what_was_picked_is_in_the_list`, `a_clone_that_runs_is_left_alone_and_can_be_cancelled`, `the_last_source_is_remembered`, `the_button_of_a_host_opens_its_repositories`, `an_answer_for_the_last_source_does_not_count` |
| `clone.account` | The repositories of an account by their owners, those that are private marked, 200 of them, and all of them by typing | `settings.rs`: `repositories_of_an_account_are_filtered`, `private_ones_are_marked`, `the_list_says_when_there_are_more_than_200`; pair: `clone-account` |
| `clone.azure` | A token of Azure DevOps from an old GitGud asks for its organization | `settings.rs`: `an_organization_is_sent_once`, `an_old_azure_token_asks_for_the_organization` |

## Settings

The tests are in `settings.rs` unless another file is named.

| Id | Behaviour | Checked by |
|---|---|---|
| `settings.open` | From the bar, the menu of the profiles, the bell and wherever something has to be set up first; six tabs, and what GitGud is | `the_page_leads_to_all_of_it`; `shell.rs`: `escape_closes_the_settings` |
| `settings.keep` | A change counts at once and is saved for the profile it was made in, also when another one is chosen right after; what cannot be saved goes back and says so, and a text stays with the reason below it; two quick changes are both kept, also when others change the file meanwhile; half typed text reaches no other profile; settings that cannot be read cannot be changed | `a_change_that_cannot_be_saved_goes_back_and_says_so`, `two_quick_changes_are_both_kept`, `a_change_shows_while_the_one_before_is_saved`, `only_what_was_changed_is_written`, `another_profile_shows_its_own_settings`, `a_late_answer_brings_nothing_of_another_profile`, `settings_that_cannot_be_read_can_not_be_changed` |
| `profile.edit` | Name, colour, and the name and address of commits; a name that is refused can be corrected | `two_quick_changes_are_both_kept`, `a_name_that_is_refused_can_be_corrected`; pair: `settings-profile` |
| `profile.delete` | After a question, with its settings, secrets and news; not the default one and not the active one | `the_default_and_the_active_profile_cannot_be_deleted`, `a_deleted_profile_leaves_no_news_and_logins` |
| `settings.general` | The language, which changes everywhere at once, also in fields that are open; how often GitGud looks for news, with a number that only the file has; dates of authors, and their pictures | `the_language_changes_at_once_everywhere`, `minutes_that_are_not_in_the_list_stay`, `four_questions_can_be_switched_off`; pair: `settings-general` |
| `settings.news` | What the bell tells about, and that it hears of nothing while GitGud does not look | `four_questions_can_be_switched_off`, `minutes_that_are_not_in_the_list_stay` |
| `settings.problems` | The folder of the problem log opens, or it says why not | `the_folder_of_the_log_opens` |
| `settings.edit` | The four questions | `four_questions_can_be_switched_off`; pair: `settings-edit` |
| `settings.tools` | Shells that exist, those that do not are marked, or one that is typed; the external editor, and whether VS Code is there without one; tools for merges and differences | `shells_that_exist_are_offered_and_an_own_one_can_be_typed`, `a_missing_editor_is_said`; pair: `settings-tools` |
| `settings.editors` | Named editors are added, ordered and removed; one without a name and a program is not kept | `editors_are_added_ordered_and_removed`, `an_empty_editor_is_not_saved` |
| `settings.ai` | Providers with a preset or without, the first one is used at once; the key is never shown again, stays when its field is empty, and has to be typed again for another server; names that Windows keeps one key for are refused, and two from before are marked; the form counts also when its page is gone; a model of its own for each task, also one the provider does not name; instructions with their lines | `a_preset_fills_the_form`, `the_first_provider_is_used`, `a_saved_key_is_never_shown_and_stays_when_the_field_is_empty`, `each_task_can_have_its_own_model`, `the_instructions_keep_their_lines`, `names_that_differ_only_in_capital_letters_are_refused`, `a_form_counts_also_when_its_page_is_gone`, `two_quick_choices_both_stay`, `the_ai_of_another_profile_is_not_offered`, `deleting_the_active_one_leaves_none`; pair: `settings-ai` |
| `settings.hosts` | Five hosts and two trackers with the fields each needs; the token is tried first, never shown and never in an error; the rest of the window knows at once; disconnecting asks; what was typed for one profile is never stored in another; forms are filled with what is known, and only one opens; what fails is said | `each_service_is_connected_with_its_own_fields`, `a_token_that_is_refused_stays_out_of_the_error`, `the_sidebar_knows_at_once`, `disconnecting_asks`, `what_is_typed_for_a_profile_is_not_stored_in_another`, `a_form_is_filled_with_what_is_known`, `a_form_that_is_late_does_not_open_over_another`, `a_disconnect_that_fails_is_said`, `accounts_that_cannot_be_loaded_say_why`, `only_the_last_answer_says_what_is_connected`, `what_is_cut_off_can_be_read`; pair: `settings-accounts` |
| `settings.server` | A server of one's own for GitHub and GitLab, whose change asks and deletes the token; both are changed or neither is; when another program changed it, nothing is sent and the new one shows; an address with a login in it is refused | `another_server_needs_its_own_token`, `a_server_that_another_program_changed_is_shown_first`, `a_server_that_cannot_be_saved_changes_nothing`, `an_address_with_a_password_is_refused`; `crates/gud-app/tests/accounts.rs` |
| `settings.remembered` | What Git was answered, without the secrets, and each can be forgotten | `a_remembered_login_is_forgotten` |
| `signin.wait` | Signing in with the browser shows the code and waits, can be tried again, and is over when its window closes, also right after it began | `sign_in_shows_the_code_and_waits`, `a_sign_in_that_fails_can_be_tried_again`, `closing_the_window_of_the_sign_in_cancels_it`, `the_buttons_after_a_sign_in_that_failed_stay_in_the_dialog` |
| `signin.profile` | One that ends after another profile was chosen does not count for that one, and its window closes | `another_profile_closes_the_window_of_the_sign_in`, `a_sign_in_that_ends_after_a_profile_switch_does_not_count` |
| `signin.client` | The app to sign in with is asked for once | `without_a_client_id_it_is_asked_for` |

## A repository

| Id | Behaviour | Checked by |
|---|---|---|
| `repo.states` | No commits, detached, a folder that is gone or goes while it is open: each has a screen and recovers | `model.rs`: `every_state_of_a_repository_can_be_read`; `shell.rs`: `every_kind_of_repository_has_a_screen`; pair: `empty`, `stopped` |
| `repo.refresh` | A change in the folder is seen; one refresh at a time and one more for all who asked meanwhile; the same answer draws nothing | `model.rs`: `a_change_of_files_is_seen_and_repeats_draw_nothing`; `core/repo.rs`: `one_at_a_time_and_one_more_for_all_that_asked_meanwhile` |
| `repo.refresh.once` | What a refresh has seen is not read again when the watcher tells of it, as after a command of its own; what came later is; nor does the first focus of the window read anything twice | `model.rs`: `what_was_read_already_is_not_read_again`; `shell.rs`: `the_first_focus_does_not_read_again_what_is_being_read`; `core/repo.rs`: `what_a_refresh_has_seen_is_not_read_again`, `of_all_that_was_asked_meanwhile_the_latest_change_counts`; `bridge.rs`: `two_changes_that_wait_are_one_with_all_that_either_says` |
| `repo.refresh.again` | What could not be read is read again with the next news, also a history that breaks off or fails while more is loaded; with saved files only once more, because it may never be there | `core/repo.rs`: `what_is_missing_is_tried_once_more_and_then_not_before_long`, `what_turns_out_to_be_missing_is_one_miss`; `model.rs`: `what_could_not_be_read_is_read_again`, `a_history_that_fails_while_more_is_loaded_is_read_again` |
| `repo.refresh.files` | When only files have changed, or what is staged, only those are read, and everything when that was last done five minutes ago | `core/repo.rs`: `now_and_then_everything_is_read_again`; `gud-app/watching.rs`: `saved_files_are_told_as_files`, `staged_files_are_told_as_files`, `commits_and_branches_are_more_than_files`, `tags_remotes_and_stashes_are_more_than_files`, `worktrees_and_shared_settings_are_more_than_files`, `what_a_submodule_has_is_more_than_files` |
| `repo.behind` | Of a repository that is not in front only the changed files are read | `model.rs`: `a_change_of_files_is_seen_and_repeats_draw_nothing` |
| `repo.toolbar` | Fetch, pull and push with their counts, branch, stash, pop, terminal, more; what is not possible is disabled; it folds at 680 and 480 pixels | `shell.rs`: `the_toolbar_offers_what_is_possible`; pair: `changes`, `menu-more`, `small`, `small-menu` |
| `repo.operation` | It runs to its end, also when the tab is closed, and is shown while it runs | `model.rs`: `an_operation_ends_although_nobody_looks_any_more`; `core/repo.rs`: `are_told_apart` |
| `repo.failure` | The words of Git, or better ones, and a way on: stash first, combine after a diverged pull, force; after a no nothing more is said | `model.rs`: `a_checkout_in_the_way_of_changes_offers_to_stash_them`, `a_refusal_of_git_is_asked_about_and_a_no_is_enough`, `a_merge_that_stops_says_where_to_go_on`; `core/repo.rs`: `a_diverged_pull_offers_to_combine_or_says_why_it_stopped`; `core/menus.rs`: `a_refusal_of_git_leads_to_a_second_question` |
| `repo.stash` | Pop, apply and delete take the stash that was meant, also when others came or went meanwhile | `model.rs`: `a_stash_is_the_one_that_was_meant` |
| `repo.push` | Publishes a branch the first time, then goes where it follows | `core/repo.rs`: `publishes_a_branch_the_first_time`, `goes_where_the_branch_follows` |
| `repo.stopped` | A merge, revert, cherry-pick or rebase that waits is named in the head of the changes, with its branches. Its buttons are below the commit box: one that makes the commit or goes on, never two that do the same, one that leaves out what became empty, and one that aborts after a question that names what goes with it; ended elsewhere, all of it goes by itself | `stopped.rs`; `changes.rs`: `several_picks_are_committed_one_by_one` |
| `repo.kept` | Work that an abort or a skip took is brought back into a folder that is asked for, from the message about it and from the bell | `what_an_abort_took_is_brought_back`, in both interfaces |
| `repo.prepared` | The message that Git has prepared is in the box, never over an own one, and goes with its operation | `the_message_of_the_merge_is_there_but_never_over_an_own_one`, `gud-ui-core`: `drafts.rs` |
| `repo.forms` | Branch, tag, remote, worktree, stash, patch; an error stays in the form | `model.rs`: `a_form_makes_a_branch_and_shows_why_it_cannot`; pair: `branch`; the others by hand |
| `repo.panes` | The widths are the same for all repositories, and remembered | `shell.rs`: `the_width_of_a_pane_is_remembered` |
| `repo.terminal` | Only the repository in front gets a terminal, the first time it is seen with the panel open | `shell.rs`: `only_what_is_in_front_gets_a_terminal` |
| `history.steps` | Back and forward lead through commits, files, repositories and the start page | `model.rs`: `back_and_forward_lead_through_places`; `core/history.rs` |
| `drafts.repo` | A message stays with its repository, outlives the program, and both interfaces read it | `model.rs`: `drafts_stay_with_their_repository`; `core/drafts.rs` |
| `sync.fetch` | Fetches in the background once per interval, less often after failures, never beside a command. The status bar says when, also after a change of the profile | `core/sync.rs`; `changes.rs`: `a_fetch_that_ends_in_the_next_profile_counts_there` |

## Git asks, and GitGud tells

| Id | Behaviour | Checked by |
|---|---|---|
| `ask.credentials` | Name, password and passphrase, above everything else, one after the other; secrets are dots; one press answers one question; it can be remembered only when it belongs to something | `shell.rs`: `a_name_and_a_password_are_asked_for_one_after_the_other` |
| `ask.gone` | A question nobody waits for closes with a message; what was written for a commit can still be copied | `shell.rs`: `a_question_goes_when_git_does_not_wait_any_more`; the copying by hand |
| `ask.message` | The message of a merge or an amended commit goes to Git, or is cancelled | `shell.rs`: `a_message_goes_to_git_or_is_cancelled`, `git_is_answered_above_everything_else` |
| `ask.rebase` | The steps of a rebase in another order, with another action | `shell.rs`: `the_steps_of_a_rebase_can_be_put_in_another_order`, down to the file of Git |
| `bell.keeps` | What went wrong and what is new stays, at most a hundred, by profile, read and deleted | `shell.rs`: `the_bell_keeps_what_went_wrong`; `core/notices.rs`; pair: `bell` |
| `text.copied` | The text of an error behind the bell, and the version in "About GitGud", can be selected and copied | `shell.rs`: `an_error_behind_the_bell_can_be_copied`, `the_version_can_be_copied` |
| `tell.copied` | Copying says that it worked, or after a few tries that another program keeps the clipboard; what was copied elsewhere between two of them stays; one way for all views | `src/clipboard.rs`: `it_is_tried_a_few_times_and_then_told`, `what_was_copied_elsewhere_meanwhile_stays`, `what_is_there_is_told_from_what_is_not`; `src/terminal/tests.rs`: `a_copy_that_does_not_work_is_told` |
| `update.looks` | It looks for a new version soon after the start and every four hours, sooner after a look without an answer; nobody hears of a look that failed unless they asked | `update.rs`: `it_looks_by_itself`, `who_asks_gets_an_answer`; `program.rs`: `it_looks_for_updates_and_its_end_is_no_crash`; `core/updates.rs` |
| `update.told` | A version is told once behind the bell, and an older one there counts as read | `update.rs`: `a_version_is_told_once`, `an_older_one_told_before_is_settled` |
| `update.installs` | The button in the status bar and the notice download first, with the percentage, and ask then; it is not downloaded twice, and can be tried again after a failure | `update.rs`: `it_is_downloaded_first_and_asked_then`, `a_second_press_does_not_start_a_second_download`, `an_older_download_is_not_installed_when_there_is_a_newer_version`, `a_download_that_fails_can_be_tried_again` |
| `update.waits` | No installer starts while Git works or somebody signs in, nor when a text cannot be saved; another profile that does not come only delays it; a message that was not committed is there after the update | `update.rs`: `it_waits_for_git`, `it_waits_for_a_commit_that_still_asks`, `another_profile_that_does_not_come_refuses_no_update`, `a_disk_that_never_answers_only_delays_the_update`, `a_message_that_was_not_committed_is_there_after_the_update`; `crates/gud-app/tests/updating.rs` |
| `update.page` | A copy without an installer opens the page of the version | `update.rs`: `without_an_installer_the_page_opens` |
| `update.notes` | The settings say which version this is, look for a new one, install or download it with the percentage, and open the page that says what is new | `settings.rs`: `updates_show_what_they_do`; pair: `settings-general` |
| `news.ask` | New pull requests and issues of all open repositories are told once, oldest first; the first look only learns; more than five are one notice | `model.rs`: `the_first_look_only_learns`, `new_ones_are_told_once_oldest_first`, `more_than_five_are_one_notice`; `core/news.rs` |
| `news.quiet` | Nothing is asked while nobody wants to know or the window cannot be seen, and nothing is told in another profile; nor when it is switched off or the repository closed while the host answers | `model.rs`: `nothing_is_asked_when_nobody_wants_to_know`, `a_profile_that_was_left_is_not_told`, `model.rs`: `what_comes_too_late_is_not_told` |
| `news.origin` | Another repository as `origin` is only learned at the first look, an earlier one is known again, and what is open in two folders is told once | `model.rs`: `another_origin_is_no_news`; `core/news.rs` |
| `news.follow` | A notice opens its repository, also one that was closed, and there its pull request | `model.rs`: `a_notice_opens_its_pull_request`, `a_repository_that_was_closed_opens_again`, `pulled_commits_are_no_news_any_more` |
| `status.line` | Path, last fetch, last command with its output, shortcuts, version | pair: `fetched`, `output`, `shortcuts`, `about` |
| `keys.after` | The history has the keyboard when the file above it or the commit beside it closes and had it, also after going to the commit of a line. After every command the keyboard is where it was | `together.rs`: `files_commits_and_blame_with_the_keyboard`, `branches_stashes_and_a_merge` |
| `keys.tabs` | A file that is open and a message that is half written stay with their tab, also when it is read again meanwhile | `together.rs`: `tabs_keep_what_is_half_done` |
| `keys.front` | After every change of tabs, by the keyboard, by the mouse or from outside, something that shows has the keyboard, and the shortcuts work. A search that was asked for before the change, or before the user went on elsewhere, does not open any more | `together.rs`: `the_keyboard_works_after_every_change_of_tabs`, `a_search_that_comes_late_takes_no_keyboard` |
| `draw.own` | A letter in the message draws no other view | `together.rs`: `a_letter_in_the_message_draws_no_other_view` |
| `keys.window` | Ctrl+O, Ctrl+Tab, Ctrl+Shift+PageUp and PageDown (not in a terminal), Alt+Left and Right, Alt+1 to 9, Ctrl+F, Ctrl+Alt+F, Ctrl+`, ?, the browser keys; Alt+Left, Alt+digit and ? not where something is written; AltGr is not Ctrl+Alt; in a terminal Ctrl+F is for the shell and Ctrl+Alt+F is not; a file that covers the graph is searched itself, also when it is still being read | `shell.rs`: `shortcuts_work_where_nothing_else_wants_them`; `together.rs`: `a_search_is_for_what_is_in_front`, `the_keys_that_move_a_tab_work_everywhere_but_in_a_terminal`; `src/shell/keys.rs`: `what_is_looked_for_depends_on_where_the_focus_is`; Ctrl and the key left of the 1 on a Portuguese keyboard by hand |

## What views decide

Rules that are there already, for the views that will use them.

| Id | Behaviour | Checked by |
|---|---|---|
| `menus.items` | Menus have the entries, questions and texts of the web interface in the same situations | `core/menus.rs`: `are_those_of_the_web_interface`, with `app/ui/app/menu-cases.json` |
| `changes.lists` | Each file is on the sides where it changed; folders first | `core/changes.rs` |
| `composer.button` | What the button says and when a commit is ready | `core/composer.rs` |
| `links.hosts` | Addresses of commits, branches and pull requests for each host, without credentials | `core/links.rs` |

## Graph

Tests are in `graph.rs`; `graph/` stands for `crates/gud-graph/src`.

| Id | Behaviour | Checked by |
|---|---|---|
| `graph.read` | The history is read in the background and only when labels, HEAD or what is hidden have changed; it ends when nobody waits for it, and goes on at the end of a very long one | `the_history_is_only_read_again_when_it_has_changed`, `a_tab_that_is_closed_reads_no_further`, `a_very_long_history_goes_on_at_its_end`, `more_is_on_its_way_until_it_is_there`; `crates/gud-git/tests/graph_stream.rs`; `crates/gud-app/tests/repos.rs` |
| `graph.quiet` | What the graph does not show does not draw it again | `nothing_is_drawn_again_for_what_is_not_shown` |
| `graph.rows` | Labels, lanes, subject, author and time of the visible rows, and of no others; a row for uncommitted changes | `all_that_is_visible_is_shown_and_nothing_else`, `changes_are_a_row_of_their_own` |
| `graph.band` | Lines, dots, the ring of HEAD and the dashes to the changes are those of the web interface, also a million rows down | `graph/paint.rs`; `graph/geometry.rs`; looked at next to the web interface at 100, 125 and 150 percent |
| `graph.text` | Text stands on the pixel where the browser has it, and is cut with three dots | `src/graph/list.rs`: `text_stands_on_the_pixel_of_the_browser`; `src/graph/rows.rs` |
| `graph.time` | Relative or whole times, as the settings say | `times_are_those_of_the_settings_and_of_now` |
| `graph.states` | No commit, only changes, a detached HEAD, a folder that goes and comes back, and a history that cannot be read | `no_commit_and_no_branch_can_be_shown`, `a_repository_that_vanishes_does_no_harm`, `a_history_that_cannot_be_read_says_why` |
| `graph.scroll` | Wheel, touchpad, scrollbar, and Space for a page; exact to the pixel with a million rows | `src/graph/scroll.rs`; `all_that_is_visible_is_shown_and_nothing_else`, `the_space_bar_scrolls_by_a_page`; a touchpad by hand |
| `graph.scroll.place` | What is read stays in place when commits come, however many, and each repository stays where it was | `what_is_read_stays_in_place_when_commits_come`, `what_is_read_stays_in_place_when_very_many_commits_come`, `a_view_is_filled_before_it_is_shown_again`, `every_repository_stays_where_it_was` |
| `graph.pan` | Shift with the wheel or two fingers move lanes that do not fit | `lanes_without_room_are_moved_sideways` |
| `graph.select.click` | A press selects a commit or the changes | `a_click_and_the_arrows_select`, `changes_are_a_row_of_their_own` |
| `graph.select.keys` | Up, Down, Page Up, Page Down, Home and End select and keep the row in view | `a_click_and_the_arrows_select` |
| `graph.select.far` | A commit far down can be selected and stays so when the history is read again, until it is certain that it is gone | `a_commit_far_down_can_be_selected_and_stays_so`, `nothing_is_given_up_before_all_is_read`, `a_commit_that_is_gone_is_not_there` |
| `graph.reveal` | A commit asked for elsewhere, such as in the sidebar or in blame, comes to the middle, unless it is in view. While the history is being read it is waited for, unless the user looks at something else. Then it is said that it is not in the graph, or further back than what was read | `a_commit_somebody_asks_for_comes_into_view`, `a_commit_that_is_still_to_come_can_be_shown`, `a_commit_is_waited_for_while_the_history_is_read_for_the_first_time` |
| `graph.columns` | The edges are moved with the mouse, by 8 pixels with the arrows and by 32 with Shift; a double click resets; both interfaces remember the same widths | `columns_are_made_wider_and_remembered`; `src/graph/header.rs` |
| `graph.find` | Message, author, label or the beginning of an id; Enter and Shift+Enter go round; Escape closes; not while a file covers the graph | `commits_are_found`, `a_file_above_the_graph_is_searched_itself`; `changes.rs`: `ctrl_f_only_opens_the_search_of_the_history`; `src/graph/find.rs` |
| `graph.labels` | One label and a number; all of them under the mouse, above the graph | `all_that_is_visible_is_shown_and_nothing_else`, `all_labels_unfold_under_the_mouse` |
| `graph.labels.narrow` | In a narrow column the label beside HEAD ends with dots | `labels_beside_head_are_cut_with_dots`; pair: `conflicts-small` |
| `graph.labels.checkout` | A double click checks a label out, unless it is already | `a_double_click_on_a_label_checks_it_out` |
| `graph.menus` | A commit, a branch, a remote branch and a tag have their menus | `rows_and_labels_have_their_menus`, `a_remote_branch_has_its_menu` |
| `graph.drop` | A branch dropped on another or on a commit offers what can be done; five pixels make a drag; tags and a detached HEAD stay; Escape ends it, and nothing else then. Only a commit where something can be done is marked. The same between the graph and the sidebar, both ways | `a_label_is_dropped_on_another`; `src/graph/drag.rs`; `together.rs`: `a_branch_goes_from_the_sidebar_into_the_graph_and_back`, `escape_ends_dragging_and_nothing_else`, `a_branch_is_not_dropped_into_another_repository` |
| `graph.pictures` | Authors have their pictures, each asked for once, and never when the settings do not want them, are not read yet, or change while some still wait | `authors_have_their_pictures`, `only_a_few_pictures_are_asked_for_at_once`, `nobody_is_asked_for_pictures_that_are_not_wanted`, `nobody_is_asked_any_more_when_pictures_are_switched_off`, `nobody_is_asked_before_the_settings_are_read`; `crates/gud-integrations/src/pictures.rs`; `src/graph/avatars.rs` |
| `graph.tooltip` | Text that is cut is shown whole under the mouse | `only_text_that_is_cut_has_a_tooltip`; the tooltip itself by hand |
| `graph.told` | Screen readers know the visible commits with labels, HEAD, author and time, where they are on the screen, and the selected one wherever it is; they can select a commit and bring it into view | `screen_readers_are_told_the_rows`; `src/graph/told.rs`: `the_list_says_which_row_is_selected`; looked at in a release build through UI Automation; Narrator still by hand |

Measured with 100,000 commits in 9 lanes, three times, with everything above in
place but without pictures: a release build, a window of 1600 by 1000 at 125
percent, Intel UHD Graphics at 60 Hz, while the processor was a quarter to three
quarters busy with other builds. The animations of Windows were off, so the wheel
moved the list at once; the lines with "smoothly" are from three later runs with
them on. 100 lanes cost the same as 9 when only rows, lanes, text and
scrolling were there, and were not measured again; nor was what has a star.

| What | Measured | Limit |
|---|---|---|
| Work for a frame, slow wheel | half below 0.7 ms, 99 % below 1.2 to 1.5 ms | 8 ms |
| Work for a frame, every row new | half below 1.4 to 1.9 ms, 99 % below 2.4 to 3.1 ms, at most 3.9 ms | 8 ms in 99 %; the aim was 4 ms |
| Work for a frame, slow wheel, smoothly | half below 0.55 to 0.71 ms, 99 % below 0.93 to 1.15 ms | 8 ms |
| Work for a frame, fast wheel, smoothly | 99 % below 1.97 to 2.27 ms | 8 ms in 99 % |
| Between two frames, smoothly | 99 % below 17.9 to 18.1 ms with the slow wheel, 17.8 to 18.2 ms with the fast one | 18.7 ms in 99 % |
| Between two frames | half at 16.7 ms, 99 % below 17.9 to 18.4 ms, at most 20.1 ms; up to 39 ms in 99 % while the computer was busier | 18.7 ms in 99 % |
| Giving a new history to the window * | at most 0.04 ms | 1 ms |
| Memory for a commit * | about 130 bytes | 250 bytes |
| Memory of the whole program | 90 to 91 MB, 97 to 98 MB while the history is read; 78 MB with 60 commits * | |
| Finding in all of it (the search alone, 200 times each) * | half below 4 to 19 ms, at most 80 ms | 100 ms |
| Standing still | no frames | none |

## Changes and composer

Tests are in `changes.rs`.

| Id | Behaviour | Checked by |
|---|---|---|
| `changes.look` | Both lists, their letters, headings and actions, as paths and in folders; a long folder gives way before the name | by eye, next to the web interface |
| `changes.keys` | Up and Down go through both lists as one and show the file; Enter shows it, Space stages or unstages it | `files_are_shown_and_staged_with_the_keyboard`; `src/changes/files.rs`: `the_keyboard_goes_through_both_lists` |
| `changes.hold` | A held key moves at once and shows the file where it is released, or where the keyboard goes elsewhere | `a_key_that_is_held_shows_the_file_where_it_stops` |
| `changes.mouse` | A press shows the file, its buttons stage, unstage and discard it, discarding asks | `the_mouse_opens_stages_and_asks` |
| `changes.menu` | The right button and Shift+F10, or the menu key, open the menu of a file | `the_mouse_opens_stages_and_asks` |
| `changes.tree` | Folders before files, closed and opened with both; closed ones stay closed in both lists | `files_can_be_in_folders`; `src/changes/files.rs`: `closing_a_folder_leaves_its_line` |
| `changes.follow` | After every change the keyboard stays at its file, or goes to the neighbour of one that is gone | `src/changes/files.rs`: `what_is_gone_makes_room_for_its_neighbour` |
| `changes.many` | With 50,000 files only the lines in view are made | `fifty_thousand_files_are_walked_through`; `measure_fifty_thousand_files` tells the time |
| `changes.newest` | Many files are put into folders in the background; what is ready late does not replace a newer list | `an_old_list_does_not_replace_a_newer_one` |
| `changes.share` | How the lists share their room is remembered, for every repository | `the_share_of_the_lists_is_remembered` |
| `changes.turns` | Commands that change the index run one after the other, in the order they were given | `commands_that_change_the_index_take_turns` |
| `changes.again` | A file that was staged and unstaged can be staged again | `a_file_is_staged_again_after_it_was_unstaged` |
| `changes.conflicted` | A file in conflict is in no other list: neither Space nor "Stage all" stages it | `conflicts_are_not_staged_by_mistake` |
| `changes.renamed` | A renamed file is staged, unstaged and discarded under both of its names, for one file, all of them, from the menu, the keyboard, the open file and its hunk; what a copy was made from is left alone | `a_renamed_file_goes_with_both_of_its_names`; `core/changes.rs` |
| `changes.discard` | Discarding never waits: while something else changes the index or waits to, it is refused, before the question and after it, and what runs is named; it is refused too when a file is another kind of change by the time of the answer. It is seen from its beginning, also while it looks at the files again. What comes after it waits for it | `nothing_is_discarded_while_a_commit_runs`, `a_file_that_could_not_be_staged_is_not_discarded`, `a_commit_waits_for_what_is_being_discarded`, `nothing_is_discarded_while_a_commit_asks`, `a_discard_is_seen_from_its_beginning` |
| `conflicts.meanwhile` | A side of a conflict, or deleting the file, does not wait either: it is refused while something else changes the index. It asks first when the file is not the one that was seen, or was solved, and never goes into the next conflict of the same file | `a_side_does_not_replace_what_was_written_meanwhile`, `a_side_is_not_taken_in_the_next_conflict` |
| `changes.waits` | While a command waits for its turn, such as behind a hook that does not end, the status line and the tab say what it waits for, also in a tab that was closed and opened again | `what_is_waited_for_can_be_seen` |
| `changes.reopened` | A tab that is opened again, also by the path of a folder in it, waits for what runs there and counts what has failed. A closed one is forgotten once nothing runs in it | `a_tab_that_is_opened_again_waits_for_its_turn`, `a_failure_counts_in_a_tab_that_is_opened_again`, `what_runs_is_seen_in_a_tab_with_another_path`, `a_closed_tab_is_forgotten_once_nothing_runs_in_it` |
| `composer.look` | The box empty, with text, with too long a first line and while amending | by eye, next to the web interface |
| `composer.commit` | What is staged is committed, or everything when nothing is, as the button says; Ctrl+Enter in both fields | `a_commit_is_written_and_made` |
| `composer.settle` | A commit waits for files that are still being staged or unstaged. Staging everything and the commit are one command, and nothing comes in between. It never stages a file that the button did not count, and says so when nothing is left to commit | `a_commit_waits_for_what_is_being_staged`, `a_question_does_not_make_old_lists_count`, `a_no_stages_nothing`, `nothing_comes_between_staging_everything_and_the_commit` |
| `composer.failed` | When something a commit waits for fails, such as staging a file, nothing is staged or committed, the message stays and the reason is told, also when it fails while a question is open; a fetch does not count | `nothing_is_committed_when_staging_before_it_fails`, `a_failure_during_a_question_counts`, `a_commit_does_not_wait_for_a_fetch` |
| `composer.once` | One commit is under way in a repository at a time, whatever is looked at meanwhile, also when its tab was closed and opened again | `a_second_press_makes_no_second_commit` |
| `composer.every` | Every command it waited for has to have worked, not only the last | `a_failure_counts_although_the_next_file_was_staged` |
| `composer.profile` | A commit is made only in the name of the profile it was asked for in; when another one was chosen before Git began, nothing is committed, the message stays, and that is told at once with the name of the repository. A switch that fails stops nothing | `a_commit_is_not_made_in_the_name_of_another_profile`, `a_commit_waits_until_the_profile_is_known`, `a_commit_that_waits_is_dropped_at_once_with_its_profile`, `nothing_begins_while_the_profile_is_being_switched`; `gud-app`: `a_commit_has_the_name_of_the_profile_that_asked` |
| `composer.branch` | Nothing is committed when another branch is checked out by the time Git is asked than the one that was shown; without a branch, when another commit is. That is told | `a_commit_goes_only_to_the_branch_that_was_shown`, `a_commit_without_a_branch_goes_only_on_the_commit_that_was_shown` |
| `composer.compose` | Ctrl+Enter does nothing while half a character is typed, in both fields | `nothing_is_committed_while_something_is_composed` |
| `composer.grow` | The description grows with its text up to 10 lines, and shrinks again | `the_description_grows_with_its_text` |
| `composer.head` | In a narrow pane the label breaks and the button stays at the right | `the_button_of_the_commit_box_keeps_its_place` |
| `composer.read` | While the repository is read again the message, the focus and the cursor stay, and nobody waits for a long history, neither to write nor to commit | `a_message_can_be_written_while_the_repository_is_read_again`, `nobody_waits_for_a_long_history` |
| `composer.signoff` | "Sign off" adds the line and stays ticked | `a_commit_is_written_and_made` |
| `composer.draft` | Each repository keeps its message, whatever is typed, undone or answers late | `a_message_stays_with_its_repository` |
| `composer.amend` | Amending brings the message of the last commit into an empty box; when another commit came meanwhile it is off again, and the message is gone unless it was changed | `the_last_commit_is_amended`; `core/drafts.rs` |
| `composer.replaced` | Amending never replaces a commit that was made elsewhere and not noticed yet, and nothing when it is not known which one was meant | `amending_does_not_replace_another_commit`, `nothing_is_amended_without_knowing_what` |
| `composer.spelling` | Words that Windows does not know have a red line in the description of a commit, not in its first line, and in that of a new pull request. The menu has up to five others and adds the word to the dictionary of Windows. Names from code, addresses, code in backticks and texts over 20 KB are left alone | `a_wrong_word_is_underlined_and_replaced`; `src/spelling.rs`, also with the dictionaries of a real Windows; look |
| `composer.ask` | The questions before a commit; a no leaves everything as it was | `a_no_stages_nothing` |
| `composer.refused` | When a hook refuses, the message stays | `a_hook_that_refuses_keeps_the_message` |
| `composer.outlives` | A commit is finished while its tab closes or the profile changes, and its message is gone then | `a_commit_is_made_while_its_tab_closes_or_the_profile_changes` |
| `commit.selected` | The right pane shows the commit that is selected in the history, or the changes. After a commit nothing is selected; a commit that is looked at stays so when others come, until it is gone | `the_history_and_the_right_pane_show_the_same` |
| `commit.look` | Message, author, parents and files of a commit | by eye, next to the web interface |
| `commit.picture` | The author has the picture that the history has too, or the first letter; nobody is asked when the settings do not want pictures | `the_author_of_a_commit_has_a_picture` |
| `commit.files` | The files of a commit as paths or in folders, with the mouse and the keyboard; a parent leads to its commit | `a_commit_shows_its_message_and_files`, `the_files_of_a_large_commit_change_at_once` |
| `commit.parents` | A merge has all of its parents | `a_merge_leads_to_both_of_its_parents` |
| `commit.copy` | The message can be selected and copied | `the_message_of_a_commit_can_be_copied` |
| `conflicts.list` | Files in conflict, those that were until a moment ago and all others are one list with headings, so none is squeezed; it is one stop for Tab, and a click or Enter opens the editor | `many_conflicts_leave_the_rest_within_reach`, `the_keyboard_solves_conflicts` |
| `conflicts.solved` | What is solved stays in sight, also when a terminal did it, and goes back into conflict with its text kept | `what_a_terminal_has_solved_is_seen`, `a_solved_file_is_shown_and_goes_back_into_conflict`; `crates/gud-git/tests/solved.rs` |
| `conflicts.all` | All that are ready are marked at once, and it says which are not and why | `all_that_are_ready_are_marked_at_once`; `crates/gud-git/tests/solved.rs` |
| `conflicts.ready` | "Mark resolved" is off, and says why, while there are markers in the file, in UTF-16 too, and for a picture that nobody has touched | `what_is_no_text_is_not_marked_by_mistake` |
| `conflicts.history` | The row above the first commit says how many files are in conflict and opens the first one | `the_history_leads_to_the_first_conflict` |
| `conflicts.room` | The buttons of a line, and those below the commit box, stay in the pane at every width | `the_buttons_of_a_conflict_stay_within_reach` |
| `conflicts.side` | Ours, theirs, resolved and deleted are in the menu of the line, each only where it is possible | `only_a_side_that_is_there_can_be_chosen`, `all_that_are_ready_are_marked_at_once` |
| `conflicts.rebase` | The menu names the sides by their branches, and the title explains them: a rebase swaps them, theirs is then the own commit. In a revert, theirs is what was before that commit | `a_rebase_says_that_theirs_is_the_own_commit`, `a_revert_says_that_theirs_is_what_was_before`; `merge.rs`: `a_revert_says_that_theirs_is_from_before` |
| `conflicts.colours` | Each side and the result have a colour of their own, on which text can be read; the bars in the result say whose lines are there | `src/merge/colours.rs`: `text_can_be_read_on_every_wash`, `the_three_differ_also_without_red_and_green`; `src/merge/solving.rs`: `the_bars_say_whose_the_lines_are`; look |
| `conflicts.busy` | A row waits while its conflict is being solved, and can be used again when Git refused | `a_conflict_waits_while_it_is_being_solved`, `a_conflict_can_be_solved_after_git_refused` |
| `conflicts.tool` | A message says that the merge tool was started | `a_merge_tool_is_started` |
| `conflicts.edit` | A conflict is solved in GitGud, with the keyboard too; half of it can be saved, and the text stays when that fails | `merge.rs`: `a_conflict_is_solved_block_by_block`, `single_lines_of_both_sides_are_taken`, `half_done_work_is_saved_and_goes_on_later`, `the_text_stays_when_saving_fails`, `the_keyboard_reaches_everything` |
| `conflicts.replace` | Saving asks before it replaces a file that was changed or solved elsewhere; a no keeps the text and the file | `merge.rs`: `solved_elsewhere_meanwhile_is_asked_and_keeps_the_text` |
| `conflicts.next` | Work that is in no file yet stays when the file changes meanwhile, and never goes into the next conflict of the same file | `merge.rs`: `a_change_from_outside_does_not_replace_what_is_done_meanwhile`, `work_on_a_conflict_that_is_over_stays_out_of_the_next_one`, `the_next_conflict_of_a_file_is_shown`; `crates/gud-git/tests/to_merge.rs`: `a_conflict_is_known_by_its_versions` |
| `conflicts.unsaved` | What is in no file yet stays when its tab closes or another profile comes; before GitGud closes, updates or changes its interface it asks | `merge.rs`: `closing_with_unsaved_work_asks`, `another_profile_keeps_unsaved_work`, `changing_the_interface_with_unsaved_work_asks`; `update.rs`: `unsaved_work_on_a_conflict_is_asked_about` |
| `conflicts.ai` | The AI suggests a text for the conflicts that are open, once somebody asks for it: only these and what is around them are sent, what was decided stays, a suggestion is marked with its reason and undone with the others, what does not fit leaves its conflict open, nothing is saved, and "Save and mark resolved" asks while nobody has looked, as does "Mark resolved" in the list once they were saved; "Mark all resolved" leaves such files out | `suggest.rs`: `suggestions_are_looked_at_before_they_are_saved`, `the_panel_asks_about_suggestions_too`, `a_decision_is_never_changed`, `whoever_types_stays_in_place`, `an_answer_that_does_not_fit_leaves_it_open`, `line_ends_are_those_of_the_file`, `without_a_provider_the_settings_open`; `crates/gud-app/tests/solving.rs`; `crates/gud-ai/tests/conflicts.rs`; `crates/gud-merge/tests/choose.rs` |
| `conflicts.ai-ends` | Cancel, closing the file, starting again, another profile and a file without open conflicts end the request; an answer about another file, conflict or repository goes nowhere | `suggest.rs`: `nobody_waits_for_an_answer_that_nobody_needs`, `an_answer_about_another_conflict_goes_nowhere`, `another_file_gets_nothing_of_the_answer`, `another_repository_gets_nothing_of_the_answer`; `solving.rs`: `an_answer_about_another_conflict_is_dropped` |
| `conflicts.form` | Line ends and the byte order mark of the file stay | `merge.rs`: `line_ends_and_mark_stay` |

## Code

| Id | Behaviour | Checked by |
|---|---|---|
| `code.open` | Opening a file leaves the focus in the list; the one chosen last is shown, and work for the others ends, Git included | `code.rs`: `opening_a_file_leaves_the_focus_in_the_list`, `the_file_chosen_last_is_shown`, `work_for_a_file_ends_when_another_is_chosen`; `gud-git`: `a_read_ends_when_nobody_waits_for_it_and_all_else_goes_on` |
| `code.header` | Back, path, where the change is, and one button for the whole file; in a commit the layout and the three views, of which only Blame is explained. The path has a menu to copy it | look; `code.rs`: `messages_and_the_path_can_be_copied`, `only_blame_is_explained` |
| `code.hunks` | Each hunk has its head, both numbers, signs and the colours of its language | look; `src/code/sheet.rs`: `hunks_have_the_numbers_of_their_heads`, `src/code/colours.rs`: `hunks_are_coloured_as_part_of_their_file` |
| `code.hunks.stage` | A hunk is staged and taken back alone, with the line ends of the file. Its button cannot be pressed again until the hunks were read again, also when Git refused it | `code.rs`: `one_hunk_of_a_file_with_windows_line_ends_is_staged`, `each_staged_hunk_goes_although_the_state_of_the_file_stays_the_same`, `a_refused_hunk_is_read_again`, `a_hunk_that_git_could_not_stage_can_be_pressed_again`; `src/code/pane.rs`: `nothing_is_drawn_again_when_no_hunk_was_staged` |
| `code.hunks.keys` | Tab goes to every hunk, also those out of sight, and brings it into view; after Enter the next hunk has the focus | `code.rs`: `the_keyboard_reaches_every_hunk`, `staging_with_the_keyboard_goes_on_with_the_next_hunk` |
| `code.hunks.follow` | Changes on the disk and a refresh are shown at the same place, also those that come while the hunks are being read; what is selected stays when the hunks are the same | `code.rs`: `changes_on_the_disk_are_followed`, `what_changes_while_the_hunks_are_read_is_shown_too`, `a_refresh_reads_the_hunks_and_keeps_the_place` |
| `code.hunks.none` | New files, folders, files that are not text and those without changes say so | `code.rs`: `files_without_hunks_say_why` |
| `code.messages` | Every error can be selected and copied | `code.rs`: `messages_and_the_path_can_be_copied` |
| `code.notes` | A line above the code says when only the line ends differ, and when a comparison is less exact | `code.rs`: `what_is_not_seen_in_the_lines_is_said_above_them` |
| `code.characters` | Characters that nobody sees or that look like others are marked, by the lists of Monaco | `src/code/unicode.rs`, `src/code/line.rs`: `what_nobody_sees_has_its_number`; look |
| `code.letters` | With the mouse on a marked character it says which one it is and which of ASCII it looks like; a screen reader hears it after the line | `src/code/pane.rs`: `a_look_alike_letter_says_which_it_is`, `src/code/unicode.rs` |
| `code.links` | Ctrl+click opens a web address, also one that goes on in the next row | `src/code/pane.rs`: `ctrl_and_a_click_open_a_web_address`, `src/code/surface.rs`: `web_addresses_end_where_they_end`; the browser itself was not opened |
| `code.diff.colours` | Changed lines and the changed parts in them, signs, guides, brackets | look; `src/code/sheet.rs`: `a_change_is_marked_where_it_is`, `src/code/colours.rs`: `brackets_are_coloured_by_how_deep_they_are` |
| `code.brackets` | The bracket at the caret and its partner have a frame; Ctrl+Shift+\\ goes there | `src/code/caret.rs`, `src/code/pane.rs`: `the_matching_bracket_has_a_frame`; look |
| `code.guides` | The guide of the block with the caret is brighter | `src/code/pane.rs`: `the_block_of_the_caret_is_brighter`; look |
| `code.fold` | In a whole file blocks are folded with the mouse beside the text (with Shift all in them), from the menu and with the keys of Monaco: Ctrl+Shift+[ and ], and after Ctrl+K also Ctrl+L, [, ], 0, J and 1 to 7. The line that stays says how many lines and matches are behind it; searching and going to a line open them | `src/code/pane.rs`: `a_block_is_folded_and_what_is_found_unfolds_it`, `blocks_are_folded_with_the_keys_of_monaco`, `the_mouse_folds_beside_the_text`, `what_is_folded_is_copied_too`, `folding_in_a_long_file_is_quick_and_moves_nothing`; look |
| `code.sticky` | In a whole file up to five lines of the surrounding blocks stay at the top, never more than a quarter of the height; a press goes there | `src/code/pane.rs`: `up_to_five_lines_of_the_surrounding_blocks_stay`; look |
| `code.columns` | A column is selected with Alt or the middle button and the mouse, or with Ctrl+Shift+Alt and the arrows or pages | `src/code/pane.rs`: `a_column_is_selected_with_alt_and_copied`, `a_column_has_the_hidden_lines_too` |
| `code.names` | A bar names the functions and classes that begin in its lines and go on after them; a press goes there | `src/code/pane.rs`: `a_bar_names_the_function_that_starts_in_it`, `src/code/names.rs`; look |
| `code.diff.wrap` | Long lines go on below, where Monaco breaks them | `src/code/line.rs`: `a_line_continues_where_monaco_continues_it` |
| `code.diff.bars` | Equal lines are behind bars. The button or a double click shows them, an edge 20 more or as many as it is pulled; they can be hidden again. With the keyboard Up and Down show 20 more | `code.rs`: `a_diff_hides_what_is_equal_and_copies_what_is_selected`, `the_mouse_selects_and_pulls`, `the_keyboard_and_screen_readers_have_the_edges_of_a_bar`; `src/code/pane.rs`: `an_edge_follows_the_mouse_however_slow_it_is` |
| `code.diff.split` | Two sides next to each other, with stripes where one has nothing; the choice is remembered, less than 600 pixels show one side, and the line between them can be moved | `code.rs`: `two_sides_stand_next_to_each_other`, `the_choice_of_two_sides_is_remembered_and_needs_room`, `the_line_between_the_sides_is_moved`; look |
| `code.select` | Mouse (characters, words, lines, numbers) and keys select, and the text comes to a mouse held outside | `code.rs`: `the_mouse_selects_and_pulls`, `clicks_select_words_and_lines_and_the_text_comes_to_the_mouse`; `src/code/motion.rs` |
| `code.wheel` | A notch is 50 pixels, with Alt five times as much, with Shift sideways | `code.rs`: `the_wheel_scrolls_as_on_the_web` |
| `code.copy` | Hidden lines are copied, removed ones only when nothing else is selected; without a selection the line. When another program keeps the clipboard, that is said | `code.rs`: `a_diff_hides_what_is_equal_and_copies_what_is_selected`, `src/code/sheet.rs`: `removed_lines_are_copied_only_alone`, `src/clipboard.rs`: `it_is_tried_a_few_times_and_then_told` |
| `code.find` | Ctrl+F, F3, Enter, Escape, and Alt with C, W, R and L; what is hidden is found and shown. Escape closes the box from the text too. With another layout or width the matches are those of what is shown, and the selected one stays; in little room the field gets shorter, then the count goes | `code.rs`: `text_is_found_also_where_it_is_hidden`, `keys_in_the_text_go_to_matches_and_changes`, `boxes_above_the_text_close`, `the_search_goes_on_when_the_layout_changes`; `src/code/pane.rs`: `the_search_follows_the_number_of_sides`, `the_search_is_right_when_the_room_changes`, `the_search_is_right_in_another_kind_of_file`, `each_side_is_searched_on_its_own`, `a_search_in_a_part_ends_with_its_box`, `what_is_typed_is_found_in_newer_hunks_too`, `the_box_for_searching_fits`, `everything_fits_together_in_any_order`; the keys Alt with C, R and L not checked |
| `code.goto` | Ctrl+G goes to a line, F7 to the next change, Shift+F7 to the one before; with two sides on the one that was pressed last | `code.rs`: `text_is_found_also_where_it_is_hidden`, `a_diff_hides_what_is_equal_and_copies_what_is_selected`, `keys_in_the_text_go_to_matches_and_changes`; `src/code/pane.rs`: `keys_go_to_changes_and_lines_of_one_side` |
| `code.file` | The whole file of a commit | `code.rs`: `a_file_is_shown_whole_and_with_its_commits`; look |
| `code.blame` | The commit of each line; pressing it goes there, or says that it is not read | `code.rs`: `a_file_is_shown_whole_and_with_its_commits`, `a_commit_that_is_not_read_is_said`; look |
| `code.ruler` | The strip over the scrollbar has the changes of a diff, what was found and the caret, also those in hidden lines, at the height of their bar. A press goes to the nearest of them, beside the marks it is one on the scrollbar. Worked out when the rows, the search or the height change, never while scrolling | `src/code/ruler.rs`; `src/code/pane.rs`: `a_click_goes_there`, `scrolling_computes_nothing`, `the_strip_follows_what_is_shown_and_found`; look |
| `code.speed` | A file of 50,000 lines is there within 0.3 s and scrolls at the speed of the screen; one with nothing in common after about a second | measured in a release build on 24 December 2026: shown 67 to 93 ms after Git answered; at most 5 ms of work for a frame while scrolling, 11 ms when every line changed |

## Terminal

What `gud-screen` keeps and sends is compared with xterm.js by its own tests
(`crates/gud-screen/tests/reference`).

| Id | Behaviour | Checked by |
|---|---|---|
| `terminal.shell` | Each repository has a shell of its own, in its folder, started when the panel is first opened; it has the focus then and when the tab comes back, but takes it from no dialog. A setting of only blanks means the usual shell | `terminal.rs`: `a_shell_runs_what_is_typed`, `every_repository_has_a_shell_of_its_own`; `src/terminal/tests.rs`: `the_keyboard_stays_in_an_open_dialog`; `crates/gud-terminal/tests/pty.rs`: `a_blank_shell_means_the_default_one` |
| `terminal.size` | Programs are told how many columns and rows there are, also after the panel was made higher and when that happened while the shell was starting | `terminal.rs`: `programs_are_told_the_size`; `src/terminal/tests.rs`: `a_new_shell_has_the_size_of_the_panel` |
| `terminal.tab` | Closing the tab ends its shell | `terminal.rs`: `closing_the_tab_ends_its_shell` |
| `terminal.focus` | Programs that ask hear whether the terminal has the focus; the cursor blinks only then, and is an outline otherwise | `terminal.rs`: `a_program_hears_whether_it_has_the_focus`; `src/terminal/tests.rs`: `the_cursor_blinks_only_where_one_types`, `the_cursor_shows_at_once_that_the_focus_is_back` |
| `terminal.quiet` | A hidden terminal goes on without waking the interface | `src/terminal/tests.rs`: `a_hidden_terminal_wakes_nobody` |
| `terminal.hide` | Hiding keeps the shell, the cross ends it, also one that is still starting, and forgets what it printed | `terminal.rs`: `hiding_keeps_the_shell_and_closing_ends_it`; `src/terminal/tests.rs`: `a_shell_closed_while_it_starts_does_not_come_back` |
| `terminal.end` | A shell that ended says so, and one that GitGud had to end says that; the next one begins when the panel is opened again, below what is there | `terminal.rs`: `a_shell_that_ended_says_so_and_is_followed_by_another`; `src/terminal/tests.rs`: `keys_are_kept_until_the_next_shell`, `a_crash_is_not_told_like_any_other_end` |
| `terminal.fail` | A shell that cannot start says why | `terminal.rs`: `a_shell_that_cannot_start_says_why`; `src/terminal/tests.rs`: `an_error_cannot_command_the_terminal` |
| `terminal.keys` | Every key reaches the shell as xterm.js sends it, also Tab, Ctrl+O and Ctrl+Tab | `src/terminal/tests.rs`: `every_key_reaches_the_shell`, with the keys of the whole program |
| `terminal.toggle` | Ctrl+` opens and closes the panel, also from inside | `terminal.rs`: `hiding_keeps_the_shell_and_closing_ends_it` |
| `terminal.text` | Text of dead keys, AltGr and input methods; what is composed stands at the cursor, with the choices of the input method, and is sent once | `src/terminal/tests.rs`: `text_reaches_the_shell_as_it_is`, `a_key_that_types_with_altgr_is_no_shortcut`, `what_an_input_method_composes_is_sent_once`, `what_an_input_method_composes_is_drawn`, `an_input_method_shows_its_choices_at_the_cursor`; `src/terminal/paint.rs`: `what_is_composed_stands_at_the_cursor`; dead keys, AltGr on a real keyboard and a real input method by hand |
| `terminal.number` | Alt and digits of the numeric pad write a character by its number, and only that arrives; the signs of the pad send nothing with Alt either; with the digits and signs beside the letters Alt sends ESC and what is on the key | `src/terminal/tests.rs`: `a_character_is_typed_by_its_number`, `every_key_reaches_the_shell` |
| `terminal.select` | One, two and three clicks, Shift, Alt for a block; beyond the edge it scrolls; a click with Alt moves the cursor of the shell | `terminal.rs`: `what_is_selected_is_copied`, `selecting_beyond_the_edge_scrolls`, `alt_selects_a_block_and_moves_the_cursor` |
| `terminal.copy` | Copying ends the selection, so that the next Ctrl+C interrupts. When only blanks are selected Ctrl+C interrupts; when another program keeps the clipboard GitGud says so and the text stays selected | `terminal.rs`: `what_is_selected_is_copied`; `src/terminal/tests.rs`: `a_copy_that_does_not_work_is_told` |
| `terminal.menu` | Right button and menu key open Copy, Paste and Select all, the key below the cursor | `terminal.rs`: `what_is_selected_is_copied`; `src/terminal/tests.rs`: `the_menu_key_opens_the_menu_below_the_cursor` |
| `terminal.paste` | Several lines are shown and pasted only when wanted, and only into the shell they were meant for; long text scrolls with the keyboard. A program that can tell pasted text from typed text gets it without a question. Files are not pasted, and what the terminal cannot take is told | `terminal.rs`: `several_lines_are_pasted_only_when_wanted`, `a_program_that_knows_pasted_text_gets_it_without_a_question`; `src/terminal/tests.rs`: `a_question_shows_what_will_run`, `an_answer_to_a_paste_is_only_for_its_shell`, `long_text_in_a_question_scrolls`, `files_are_not_pasted`, `a_paste_that_is_refused_is_told` |
| `terminal.scroll` | Wheel, scrollbar and Shift+PageUp; typing leads back to the end; the scrollbar shows for a moment when something scrolled | `terminal.rs`: `the_wheel_and_the_scrollbar_show_what_was_before`; `src/terminal/tests.rs`: `the_scrollbar_shows_for_a_moment_that_something_scrolled` |
| `terminal.mouse` | A program that asks for the mouse gets it, except with Shift; it hears of each button that goes up, also beside the text, outside of the window and when the panel is hidden, and where the wheel turned | `terminal.rs`: `a_program_can_use_the_mouse`, `a_program_hears_of_a_button_that_goes_up_beside_the_text`, `a_program_hears_of_a_button_nobody_saw_going_up`, `a_program_hears_of_two_buttons`, `a_program_hears_where_the_wheel_turned` |
| `terminal.links` | A link shows itself under the mouse, and a click asks with the address before it opens | `terminal.rs`: `a_link_is_opened_only_when_wanted`, `a_link_that_is_selected_is_not_opened`; `src/terminal/tests.rs`: `the_mouse_finds_a_link`; `src/terminal/paint.rs`: `a_link_shows_itself_under_the_mouse` |
| `terminal.height` | The height is changed with mouse and keyboard, limited, remembered and the same in every tab; a smaller window limits it at once and a larger one brings it back, also when the strip was only pressed meanwhile; with the mouse the keyboard stays with the shell | `terminal.rs`: `the_height_is_remembered`, `the_height_is_the_same_in_every_tab`, `a_smaller_window_limits_the_height_and_a_larger_one_brings_it_back`, `changing_the_height_leaves_the_keyboard_with_the_shell` |
| `terminal.look` | Font, lines, colours, underlines, box characters, selection, cursor, scrollbar | what is drawn where: `src/terminal/paint.rs`, `src/terminal/tests.rs`: `what_is_on_the_screen_is_painted`; how it looks: by hand, next to the web interface at 125 percent |

Speed, in a release build at 125 percent and 60 Hz, with GitGud's own setting for
windows without the focus, while up to 15 other compilers ran. 300 x 60 characters
in eight colours a line, all of them new in each frame, from a program that prints
without end, 12 seconds a run. The terminal was alone in its window in 7 runs, and
in GitGud's whole window in 9, where the graph, the changes and the sidebar were
still empty. 10 of the 16 were made before the last changes to the view, which do not
touch what a run draws; the 6 after the first of these agree with them:

| | Budget | Measured |
|---|---|---|
| Work for a frame, 99 of 100 | 8 ms | 3.7 to 5.9 ms, 6.2 ms at most; median 2.4 to 4.6 ms |
| Between two frames, 99 of 100 | 18.7 ms | 18.0 to 20.2 ms, 30.1 ms at most: **missed in 9 of 16 runs**, by 1.5 ms at most |
| Frames a second | | 60 in every run |
| Load | | 49 to 69 % of one core |

Why some frames come later is not known. From a key to the frame with the letter
`cmd.exe` sent back, 146 keys a run: 9 to 11 ms (median) and 16 to 17 ms in 90 of
100; in 99 of 100 17 to 18 ms in five runs and 62 ms in one, where the slowest took
139 ms. The time the screen itself needs is not in these. Idle in the whole window,
15 seconds a run, with a cursor that blinks: 0.8 and 1.2 % of one core, and 0.3 and
1.0 % without the terminal; the budget is 1 %.

Not measured here: a window without the focus, the whole window with its other views
filled, and the web interface. [native-gate.md](native-gate.md) has all three.

## Sidebar

| Id | Behaviour | Checked by |
|---|---|---|
| `side.list` | Branches and remotes in folders, stashes, tags, worktrees and submodules, each with its number and its badges; submodules only when there are some | `sidebar.rs`: `everything_in_a_repository_is_listed`; `src/sidebar/rows.rs`, `src/sidebar/line.rs` |
| `side.look` | Headings, lines, badges, paler lines for hidden branches and stale worktrees | pair: `side-menu`, `side-filter`, `side-hidden`; `src/sidebar/line.rs` |
| `side.marked` | The line under the mouse and the one that was clicked are marked and have their buttons | `sidebar.rs`: `the_mouse_brings_the_buttons_of_every_line`, `the_line_that_was_clicked_can_be_told`, `a_line_below_the_heading_that_stays_is_not_under_the_mouse`; pair: `side-click` |
| `side.still` | What is looked at does not move when branches come or go above it, however often that happens at once | `sidebar.rs`: `two_changes_before_a_picture_move_nothing`, `a_change_leaves_a_heading_half_out_of_view` |
| `side.heading` | The heading of a section stays at the top while its lines pass | `sidebar.rs`: `of_very_many_branches_only_those_in_view_are_made`; `src/sidebar/column.rs` |
| `side.folds` | What is open and closed is remembered for each repository, with the keys of the web interface; folders with the same name on two remotes are two | `sidebar.rs`: `everything_in_a_repository_is_listed`, `a_new_repository_starts_with_what_was_open_before`, `folders_close_with_every_click` |
| `side.filter` | One text, in all sections; sections without a match go, the rest is open; Ctrl+Alt+F, and Escape ends it | `sidebar.rs`: `a_filter_finds_in_all_sections`, `the_shortcut_of_the_filter_is_heard_once`; `src/sidebar/rows.rs`: `a_filter_shows_what_it_finds_and_nothing_else` |
| `side.select` | A click on a branch or a tag shows its commit in the graph, or says that it is not there | `sidebar.rs`: `a_click_shows_where_it_is`, `a_commit_that_is_not_in_the_graph_is_told` |
| `side.activate` | Two clicks or Enter check out a branch or a tag, make a branch for one of a remote, open a worktree or a submodule in a tab | `sidebar.rs`: `two_clicks_check_out`, `another_worktree_opens_in_a_tab`, `a_submodule_opens_in_a_tab`, `two_clicks_on_two_lines_are_not_a_double_click`; `src/sidebar/mod.rs` |
| `side.meant` | What the mouse does is for the line it saw, also when the lists have just changed; a line that is gone does nothing | `sidebar.rs`: `the_mouse_means_the_line_it_saw` |
| `side.menus` | Right button, menu key and the button with three dots open the menu of a line | `sidebar.rs`: `the_menus_work`, `the_keyboard_goes_through_all_lines`, `the_menu_key_brings_its_line_into_view`, `a_menu_opens_at_the_line_whose_button_was_pressed`, `a_menu_that_closes_leaves_the_mark_of_the_next_one` |
| `side.keys` | The keyboard stays with the lines when the button that had it is scrolled away or goes with its line | `sidebar.rs`: `a_button_that_goes_leaves_the_keyboard_to_the_lines`, `a_button_that_takes_its_line_away_leaves_the_keyboard_to_the_others` |
| `side.hide` | A branch or a folder of branches is left out of the graph and shown again; while filtered, a folder is still all of it | `sidebar.rs`: `the_menus_work`, `a_hidden_branch_can_be_shown_again` |
| `side.buttons` | The buttons of the headings and lines, such as taking out a stash | `sidebar.rs`: `a_stash_is_taken_out_with_its_button`, `the_buttons_of_headings_offer_what_is_possible`, `a_pull_request_starts_with_a_push` |
| `side.servers` | Sections for pull requests, for issues where the host of the origin has them, and for Jira and Trello when they are connected. One is made when it is first opened, keeps what it knows, and asks again when the address of the repository is another | `sidebar.rs`: `sections_for_servers_depend_on_where_the_repository_is`, `an_answer_that_was_overtaken_does_not_count`; `core/hosting.rs`: `a_change_is_not_undone_by_an_older_answer`; `host.rs`: `what_was_changed_here_does_not_come_back`, `a_list_forgets_the_account_that_changed`, `a_section_asks_only_when_it_is_open`, `the_window_reads_from_the_test_host`; `sidebar.rs`: `a_section_of_a_server_is_made_when_it_is_first_opened`; `src/sidebar/mod.rs`: `each_server_has_a_section`; `src/sidebar/column.rs`: `a_panel_changes_its_height_and_nothing_else_moves` |

## Issues, tickets, the reflog and the AI

| Id | Behaviour | Checked by |
|---|---|---|
| `issue.list` | Open or closed issues, for Azure DevOps the work items; found by everything that is shown; says when there are more than are listed, when there are none and when none fits | `issues.rs`: `issues_are_found_by_all_that_is_shown`, `the_list_says_when_there_are_more_than_100`, `azure_has_work_items`, `bitbucket_has_no_issues`; pair: `issues-list` |
| `issue.dialog` | Its facts, its text and its comments, kept up to date; closes when the repository or the account is another | `issues.rs`: `news_reach_the_dialog_and_leave_what_is_written`; pair: `issues-dialog`, `the_dialog_closes_when_origin_is_another_repository`, `late_comments_do_not_get_into_another_issue` |
| `issue.closed` | An open issue that somebody else closes says so | `issues.rs`: `an_issue_that_somebody_closes_says_so` |
| `issue.keys` | It scrolls with the arrows, the page keys, Space, Home and End | `issues.rs`: `an_issue_scrolls_by_keyboard` |
| `issue.comment` | A comment that was not sent is there again, for the issue it is about, and goes to the account the issue was seen with | `issues.rs`: `a_comment_that_was_not_sent_is_there_again`, `sending_and_switching_the_account_does_not_send_to_the_other`, `switching_the_account_and_sending_does_not_send_to_the_other`, `a_comment_on_its_way_survives_another_profile` |
| `issue.branch` | An issue suggests the name of a branch | `issues.rs`: `an_issue_becomes_a_branch`; pair: `issues-branch` |
| `tracker.filter` | Whose tickets and in which state, by a press; project and text with Enter; only the answer to the last question counts | `trackers.rs`: `enter_applies_project_and_text`, `a_slow_answer_for_an_earlier_filter_is_dropped`; `core/trackers.rs`; pair: `jira-list` |
| `tracker.board` | The board of Trello is remembered; one that is gone gives way to the first | `trackers.rs`: `the_board_is_remembered`, `a_board_that_is_gone_gives_way_to_the_first`, `without_a_board_it_says_so` |
| `tracker.ticket` | A ticket opens and closes with its line; its text is no Markdown; it stays when it cannot be read again, and says when it was closed | `trackers.rs`: `descriptions_are_plain_text`, `a_ticket_that_comes_late_does_not_replace_another`; pair: `jira-ticket`, `a_ticket_stays_when_it_cannot_be_read_again`, `late_comments_do_not_get_into_another_ticket`, `a_ticket_does_not_come_into_the_next_profile` |
| `tracker.move` | A ticket is moved once; when that fails it stays where it was; what was chosen stays, and when it is not possible any more nothing else is chosen in its place | `trackers.rs`: `a_task_is_moved`, `a_move_that_fails_leaves_it_where_it_was`, `a_choice_stays_when_the_ticket_is_read_again`, `a_choice_that_is_gone_is_not_replaced` |
| `tracker.comment` | As for issues | `trackers.rs`: `a_comment_that_was_not_sent_is_there_again`, `a_comment_goes_to_the_account_it_was_written_with`, `a_comment_after_the_profile_changed_goes_to_the_account_it_was_written_with` |
| `tracker.asks` | A tracker is asked only when its section is opened or the user wants it; without a login a button leads to the settings | `trackers.rs`: `nothing_is_asked_by_itself`, `connect_a_tracker_opens_the_integrations`, `an_error_can_be_tried_again` |
| `reflog.times` | An entry has the time of the move, not that of its commit | `crates/gud-git/tests/reflog.rs`: `an_entry_has_the_time_of_the_move` |
| `reflog.lists` | Where HEAD or a branch was, with the change of each entry; the arrows load the change where they stop, and what happens meanwhile is added | `reflog.rs`: `the_reflog_of_head_and_of_a_branch`, `an_entry_shows_its_change`, `the_choice_follows_the_branches`; pair: `reflog`, `the_arrows_load_the_change_where_they_stop`, `a_late_change_does_not_replace_another`, `a_late_list_does_not_replace_another`, `what_happens_meanwhile_is_added`, `a_branch_at_the_same_commit_is_an_entry_too`, `it_closes_with_its_profile` |
| `reflog.empty` | No entries, and an entry whose commit is gone, are told | `reflog.rs`: `a_repository_without_a_reflog_says_so`, `an_entry_whose_commit_is_gone_says_so` |
| `ai.explains` | A commit, a branch or changes are explained, one at a time; closing ends the request; the text can be copied; it is said when it comes, and scrolls with the keyboard | `assist.rs`: `one_explanation_at_a_time`, `closing_it_ends_the_request`, `an_explanation_can_be_copied`; pair: `ai-explains`, `an_explanation_is_said_and_scrolls_by_keyboard` |
| `ai.writes` | A message is written for what will be committed, arrives in its repository and takes nothing away that was typed; it waits for files that are being staged, an empty one replaces nothing, and an endless one is refused | `assist.rs`: `a_message_is_written_for_what_will_be_committed`, `typing_while_it_is_written_is_not_replaced`, `a_message_arrives_in_its_repository_also_from_another_tab`, `another_profile_ends_what_was_asked`; pair: `ai-writes`, `a_message_waits_for_the_files_that_are_staged`, `nothing_is_sent_after_the_profile_changed`, `an_empty_message_replaces_nothing`; `gud-ai`: `an_answer_without_end_is_refused`, `a_server_that_never_stops_is_left`, `it_is_told_how_long_was_waited` |
| `ai.rewords` | Another wording for a commit opens the form for its message | `assist.rs`: `another_wording_opens_the_amend_form` |
| `ai.asks` | Without a provider the settings open, and nothing is sent unless a button is pressed | `assist.rs`: `without_a_provider_the_settings_open` |

## Pull requests

| Id | Behaviour | Checked by |
|---|---|---|
| `pulls.list` | Open, merged and closed ones, at most 50, each with its number, its state and a card after 300 ms; they are found by number, title and author; without a list it says why, and what to do | `pulls.rs`: `pull_requests_are_listed_by_state`, `they_are_found_by_number_title_and_author`, `each_state_without_a_list_says_what_to_do`, `the_card_comes_after_300_ms_and_goes_with_the_list`; pair: `pulls-list` |
| `pulls.states` | An answer for a state that is not shown any more does not count | `pulls.rs`: `an_answer_of_the_last_state_does_not_count` |
| `pulls.keys` | Tab reaches every one, and it is in view then | `pulls.rs`: `what_the_keyboard_reaches_is_in_view` |
| `pulls.jump` | One from Focus or the bell opens once, also when it is not in the list, and in the repository it is of | `pulls.rs`: `a_jump_opens_the_pull_request_once_also_when_it_is_not_in_the_list`; `model.rs`: `a_notice_opens_its_pull_request` |
| `pulls.origin` | When `origin` is another repository, the open one is closed, and its number is not taken for one there | `pulls.rs`: `a_jump_shows_what_was_meant_or_nothing`; `pulls.test.tsx` |
| `pulls.stays` | Who reads one finds it where it was when others come above it | `pulls.rs`: `a_quiet_look_moves_nothing_away_from_who_reads`, `a_jump_stays_in_view_when_the_list_comes_later` |
| `pulls.detail` | Text, branches, reviews and comments under its line. A part that does not load leaves the others | `pulls.rs`: `a_part_that_does_not_load_leaves_the_others`; pair: `pulls-detail`, `pulls-whole` |
| `pulls.host` | Only what the host can do is offered: rebasing, reviews and stacks are not everywhere | `pulls.rs`: `only_what_the_host_can_do_is_offered` |
| `pulls.review` | Approve, ask for changes, which needs a text, or comment. It is sent once and its text is kept until the host has it | `pulls.rs`: `a_review_that_asks_for_changes_needs_a_text`, `leaving_the_tab_while_a_review_is_sent_sends_it_once_and_loses_nothing`, `another_profile_never_sees_the_draft` |
| `pulls.merge` | Asks, merges once in the way that was chosen, and reads the list and the repository again. It goes to the account and the repository that were shown | `pulls.rs`: `merging_asks_and_reloads_list_and_repository`, `the_keyboard_goes_on_after_a_merge`, `a_merge_that_fails_keeps_the_card_open_and_says_why`, `a_merge_goes_to_the_account_and_repository_that_were_shown`; pair: `pulls-merge` |
| `pulls.queued` | A merge that the host has only taken into its queue is said to wait; the pull request stays open and is read again | `pulls.rs`: `a_merge_that_waits_is_said_to_be_queued` |
| `pulls.seen` | Only the commits that were seen are merged, and a review is about them. When there are others, or nobody can say which there are, nothing is merged, and both interfaces say so. A review of older commits is taken, and that is said too. Bitbucket cannot be told which ones: GitGud looks right before, and what is pushed in that moment is merged too | `pulls.rs`: `commits_nobody_has_seen_are_not_merged`, `nothing_is_merged_whose_commits_are_not_known`, `a_review_of_older_commits_says_so`; `gud-integrations`: `only_the_commits_that_were_seen_are_merged` for each host; `pulls.test.tsx` |
| `pulls.meanwhile` | One that somebody else has closed or merged says so, and cannot be merged or reviewed any more: after a refusal, and when a new list is without it | `pulls.rs`: `who_is_refused_sees_how_it_is_now`, `an_open_one_that_leaves_the_list_is_looked_at`; `pulls.test.tsx` |
| `pulls.fetched` | After a merge the repository is fetched, if GitGud may do that by itself, and read again | `pulls.rs`: `after_a_merge_the_repository_is_fetched_and_read`, `a_merge_is_fetched_also_when_a_fetch_is_running`, `a_merge_is_not_fetched_for_the_next_profile` |
| `pulls.account` | A merge, a review, a comment and a new pull request go out with the account that was seen, or not at all; the text stays, that is told, and after a refresh they go to the new login | `pulls.rs`: `nothing_goes_out_with_an_account_that_was_not_seen`; `create_pull.rs`: `nothing_goes_out_with_another_account` |
| `pulls.stack` | What it is based on and what is based on it, each a press away | `pulls.rs`: `a_stack_leads_to_the_others` |
| `pulls.create` | From a branch, into a branch, with title, text and draft; one commit fills in title and text; without an account the website opens; afterwards it is shown, or opened | `create_pull.rs`: `without_targets_the_website_opens`, `what_cannot_be_loaded_can_be_tried_again`, `one_commit_fills_title_and_text`, `an_error_stays_in_the_form`, `afterwards_it_is_shown_or_opened`, `it_goes_to_the_account_that_has_seen_the_branches`; `core/create_pull.rs`; pair: `pulls-create` |
| `pulls.draft` | What was typed is kept for its branch until it is sent, with the keys of the web interface. The form does not close while it is sent | `create_pull.rs`: `what_was_typed_stays_until_it_is_sent`, `escape_does_not_close_while_it_is_sent`, `what_is_created_is_told_also_in_another_profile` |
| `pulls.fork` | In a fork, the repository it comes from is chosen first | `create_pull.rs`: `the_parent_of_a_fork_is_chosen_first` |
| `pulls.write` | The AI writes title and text; it can be stopped, and undone. Without a provider its settings are offered, as soon as there are any | `create_pull.rs`: `written_text_can_be_stopped_and_undone`, `an_empty_text_replaces_nothing`, `without_a_provider_the_settings_are_offered` |
| `focus.feed` | Those of all open repositories, newest first; what could not be read is said above; a click opens the repository and the pull request | `focus.rs`: `all_open_repositories_are_asked`, `what_could_not_be_read_is_said_above_the_list`, `a_click_opens_the_repository_and_the_pull_request`, `what_another_account_had_is_not_shown`, `a_repository_whose_folder_is_gone_is_not_asked`; pair: `focus` |
| `focus.names` | Repositories whose folders have the same name are told apart | `focus.rs`: `folders_with_the_same_name_are_told_apart`; `gud-app` |
| `focus.large` | Only the rows in view are drawn | `focus.rs`: `only_the_rows_in_view_are_drawn` |
