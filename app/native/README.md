# The native interface

GitGud drawn with GPUI. It shows what `gud-app` knows and does what
`gud-ui-core` decides; nothing about Git is decided here. `cargo run -p
gitgud-native -- --interface native` starts it alone: without that it starts the
`gitgud.exe` beside it, which decides what opens. `-- --gallery` shows everything
views are made of.

End the program with `start::quit`, never `cx.quit()`: everything is saved first,
and it counts as no crash.

Each view has a folder of its own: `graph`, `changes`, `composer`, `code`,
`merge`, `terminal`, `sidebar`, `hosting` for pull requests, issues and tickets,
`settings`, `assist` for the AI. `shell` puts them into the window and knows only
`new(&Entity<RepoState>, window, cx)` and `init(cx)`, which binds keys. A panic in
`render` stays inside of the view. Anywhere else, `new` included, it ends the
program: GPUI cannot go on after one (see `shell/guard.rs`). A view that is ready
changes its folder, a test file and a file in `tools/native-shots` of its own, and
its own section of `docs/native-parity.md` and `docs/native-differences.md`.

**Data.** `repo.read(cx).data()` has what Git said (`status`, `graph`,
`branches`, …; `None` means not read yet), `view()` what the user looks at.
`history` has all commits, `graph` only the newest 500 and no lines: look for a
commit with `commit` and `has_commit`, not in there.
Views are cached: `cx.observe` everything that is read in `render` and call
`cx.notify()`, or the picture stays old. The observer runs only when something
changed. `RepoState` emits `RepoEvent` (Ctrl+F, Ctrl+Alt+F, scroll to a commit),
`AppModel` every `Event` of the core, such as the output of a terminal. Settings are in
`app::settings`; they are not yet the user's while `AppModel::has_settings` is
false. What is remembered is in `memory`, messages not yet committed in
`app::drafts`.

**Work.** What a menu offers is in `app::actions`: `perform(repo, action, …)`,
`fetch`, `push`. Something new is a `flow::start(repo, window, cx, async |flow| …)`:
`flow.run(operation, …)` shows that it runs, reads the repository again and
notes the output. When another profile is chosen, the steps after that do nothing
and say nothing. To only ask the core something, use
`repo.bridge().call(ticket, work, done, cx)` with `repo.ticket()`: the answer is
dropped when the tab is closed or the profile changes. For a newer question of
the same kind add an `Epoch` with `ticket.and(…)`. Never wait or read files in
`render`, and never update an entity while it is being updated: `cx.defer`.

**Errors.** `flow.say(ended, done)` tells how it ended, and offers what helps.
Otherwise `app::tell_error`; it also goes to the bell. What cannot be shown at all
is an `EmptyState` with a way to try again.

**Menus and dialogs.** `actions::open_menu(repo, entries, at, window, cx)`
with entries of `gud_ui_core::menus`; `overlay::ConfirmDialog`, `PromptDialog` and
`FormDialog` have `ask(window, cx).await`; anything else is `overlay::open_modal`.
They give the focus back.

**Look.** Colours and sizes come from `theme::tokens`, texts from `cx.t("…")`,
controls from `ui`; numbers are those of the CSS in `app/ui`. A flex child that
may shrink needs `min_w_0()`. Long lists draw only what is seen. Fields and the
terminal have the key context `Input` and `Terminal`, which keeps most shortcuts
of the window away, in a terminal also Ctrl+F; for the rest stop the key.

**Tests.** `tests/common` has a computer for one test (`Place`: settings,
repositories, a real core) and a user (`Ui`: `click`, `press`, `write`, `find`).
Elements are found by their name for screen readers, so everything needs one.
`tests/shell.rs` begins with a whole window to copy. For the look build both
programs and run `tools/native-shots.ps1 -Views graph`: it puts pictures of both
side by side. Your states are in `tools/native-shots/graph.ps1`, one for each
screen, as in `shell.ps1`. Look at them.

**A preview.** Web is the default; users choose this interface in the settings. What
it does is in `docs/native-parity.md`, where it differs on purpose and what does not
work well yet in `docs/native-differences.md`, and how one program hands over to the
other in `docs/design.md`.
